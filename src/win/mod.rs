//! The browser window: toolbar, address bar, page, scrolling, links and history.

mod archive;
mod bench;
mod brain;
pub mod drive;
mod ffi;
mod frames;
pub mod grab;
mod inspect;
mod load;
mod map;
mod net;
mod panel;
pub mod private;
mod shelf;
mod speech;
mod text;
mod wire;
mod work;

use crate::color::Rgba;
use crate::css::Viewport;
use crate::layout::{self, Font, Item, Page, Paint, Rect};
use crate::raster::{self, Bitmap, Canvas, Px};
use crate::style::{self, Styles};
use crate::{memory, reader, talk, url};
use ffi::*;
use load::Loaded;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use text::Gdi;

const BAR: f32 = 48.0;
const MSG_READY: u32 = 0x8001;
const MSG_INSPECT: u32 = 0x8004;
const MSG_ASK: u32 = 0x8005;
const MSG_PANEL: u32 = 0x8006;
const MSG_MAP: u32 = 0x8007;
const MSG_MENU: u32 = 0x8008;
const MSG_VIDEO: u32 = 0x8009;
const TIMER_SAID: usize = 4;
const TIMER_READING: usize = 5;
/// Seconds with a page in front of someone before it is remembered.
const READ: u64 = 30;
const TIMER_RELAYOUT: usize = 1;
const TIMER_SNAP: usize = 2;
/// Room for layout to walk very deep pages.
const STACK: usize = 256 << 20;

enum News {
    Page(u64, Box<Loaded>),
    Picture(u64, String, Option<Bitmap>),
    /// Something to tell the person, at the bottom of the window.
    Said(String),
    /// The archive wants its passphrase before it will save this (address, title).
    AskKey(String, String),
    /// Claude's answer, and the page it was asked about.
    Heard(String, Result<String, String>),
    Go(String),
    /// The relief dock's news: words, and the depth map once there is one.
    Relief(String, Option<Bitmap>),
}

struct Entry {
    url: String,
    scroll: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Hot {
    None,
    Back,
    Forward,
    Reload,
    Home,
    Save,
    Video,
    Map,
    Claude,
    Inspect,
    Thumb,
}

struct Browser {
    hwnd: H,
    edit: H,
    old_edit: isize,
    edit_font: H,
    edit_brush: H,
    dpi: f32,
    zoom: f32,
    size: (i32, i32),
    /// Off-screen picture of the window: (dc, bitmap, pixels).
    back: Option<(H, H, *mut u32, i32, i32)>,
    tx: Sender<News>,
    rx: Receiver<News>,
    ticket: u64,
    loading: bool,
    left: usize,
    page: Option<Box<Loaded>>,
    styles: Option<(u32, Styles)>,
    view: Option<Page>,
    pictures: HashMap<String, Arc<Bitmap>>,
    scaled: HashMap<(String, usize, usize), Arc<Bitmap>>,
    gdi: Option<Gdi>,
    history: Vec<Entry>,
    at: usize,
    scroll: (f32, f32),
    goto: Option<String>,
    hot: Hot,
    link: Option<String>,
    press: Option<String>,
    drag: Option<(i32, f32)>,
    snap: Option<String>,
    /// A snapshot run that first does something by hand: `drag`, `mock` or `map`.
    act: String,
    said: String,
    /// The side panel's conversation: (from the owner, words).
    chat: Vec<(bool, String)>,
    thinking: bool,
    /// Seconds this page has been in front, and those already written down.
    reading: (u64, u64),
    /// Claude mode: `pwb drive` commands are obeyed only while this is on. Off at every start.
    driven: bool,
    dock_open: bool,
    relief: (String, Option<Arc<Bitmap>>),
    /// A picture pressed on, where, and whether it's being carried.
    lift: Option<(String, i32, i32, bool)>,
    /// What was under a right-click: a picture, a link.
    menu: (Option<String>, Option<String>),
    /// Inspect has opened by itself once this run.
    inspected: bool,
}

thread_local!(static B: RefCell<Option<Browser>> = const { RefCell::new(None) });

/// Run `f` on the browser, unless it is already busy (a message sent from inside a handler).
fn with<R>(f: impl FnOnce(&mut Browser) -> R) -> Option<R> {
    B.with(|b| b.try_borrow_mut().ok().and_then(|mut b| b.as_mut().map(f)))
}

/// Open the browser and stay until its window closes. With `snap`, save a picture of the loaded page there and close.
pub fn run(address: Option<&str>, snap: Option<&str>) {
    unsafe {
        // `lesson:3` with a snapshot walks the Inspect lesson to that step and pictures it.
        let lesson = address.and_then(|a| a.strip_prefix("lesson:")).and_then(|n| n.parse::<usize>().ok()).filter(|_| snap.is_some());
        wire::load_sites();
        // `drag:`, `mock:` or `map:` before an address does that to the page before the picture is taken.
        let (act, address) = match address.and_then(|a| a.split_once(':')).filter(|a| snap.is_some() && ["drag", "mock", "map"].contains(&a.0)) {
            Some((a, rest)) => (a.to_string(), Some(rest)),
            None => (String::new(), address),
        };
        SetProcessDpiAwarenessContext(-4);
        CoInitializeEx(null(), 2);
        let inst = GetModuleHandleW(null());
        let class = wide("pwb-window");
        let icon = icon();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 3,
            lpfnWndProc: window,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: icon,
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: icon,
        });
        let k = GetDpiForSystem() as f32 / 96.0;
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("pwb").as_ptr(), 0x02CF_0000, i32::MIN, i32::MIN, (1200.0 * k) as i32, (820.0 * k) as i32, null_mut(), null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        // Child, tab stop, keep the end of long text in view.
        let edit = CreateWindowExW(0, wide("EDIT").as_ptr(), null(), 0x5001_0080, 0, 0, 10, 10, hwnd, null_mut(), inst, null());
        let old_edit = SetWindowLongPtrW(edit, -4, edit_box as *const () as isize);
        let (tx, rx) = channel();
        B.with(|b| {
            *b.borrow_mut() = Some(Browser {
                hwnd,
                edit,
                old_edit,
                edit_font: null_mut(),
                edit_brush: CreateSolidBrush(0x0026_2A2E_u32.swap_bytes() >> 8),
                dpi: GetDpiForWindow(hwnd) as f32 / 96.0,
                zoom: 1.0,
                size: (0, 0),
                back: None,
                tx,
                rx,
                ticket: 0,
                loading: false,
                left: 0,
                page: None,
                styles: None,
                view: None,
                pictures: HashMap::new(),
                scaled: HashMap::new(),
                gdi: None,
                history: vec![],
                at: 0,
                scroll: (0.0, 0.0),
                goto: None,
                hot: Hot::None,
                link: None,
                press: None,
                drag: None,
                snap: snap.map(str::to_string),
                act: act.clone(),
                said: String::new(),
                chat: vec![],
                thinking: false,
                reading: (0, 0),
                driven: false,
                dock_open: true,
                relief: (String::new(), None),
                lift: None,
                menu: (None, None),
                inspected: snap.is_some(),
            })
        });
        with(|b| {
            b.resized();
            if lesson.is_some() {
                b.snap = None;
            }
            b.open(&url::from_typed(if lesson.is_some() { "about:home" } else { match address {
                Some("panel") | None => "about:home",
                Some(a) => a,
            } }));
        });
        if let (Some(n), Some(path)) = (lesson, snap) {
            inspect::rehearse(n, path);
            PostMessageW(hwnd, MSG_INSPECT, 0, 0);
        }
        if snap.is_none() && !wire::lesson_seen() {
            with(|b| b.inspected = true);
            PostMessageW(hwnd, MSG_INSPECT, 0, 0);
        }
        // A snapshot run shows its window without taking the keyboard from whatever is in use.
        if snap.is_none() {
            SetTimer(hwnd, TIMER_READING, 5000, null());
        } else {
            shelf::QUIET.store(true, SeqCst);
        }
        if snap.is_some() {
            match address {
                Some("panel") => PostMessageW(hwnd, MSG_PANEL, 0, 0),
                _ => 0,
            };
        }
        ShowWindow(hwnd, if snap.is_some() { 4 } else { 1 });
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if panel::takes(&m) {
                continue;
            }
            let boxes = [wire::WATCHER.load(SeqCst) as H, archive::ASKING.load(SeqCst) as H, map::OPEN.load(SeqCst) as H];
            if boxes.into_iter().any(|w| !w.is_null() && IsDialogMessageW(w, &mut m) != 0) {
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

const BG: Rgba = Rgba(28, 25, 21, 255);
const FIELD: Rgba = Rgba(46, 42, 38, 255);
const BRASS: Rgba = Rgba(217, 179, 106, 255);

impl Browser {
    fn px(&self, v: f32) -> i32 {
        (v * self.dpi).round() as i32
    }
    fn top(&self) -> i32 {
        self.px(BAR)
    }
    /// Screen pixels per CSS pixel on the page.
    fn scale(&self) -> f32 {
        self.dpi * self.zoom
    }
    fn viewport(&self) -> Viewport {
        let s = self.scale();
        Viewport { width: ((self.size.0 - self.px(12.0)) as f32 / s).max(50.0), height: ((self.size.1 - self.top()) as f32 / s).max(50.0) }
    }
    fn redraw(&self) {
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    fn is_mine(&self) -> bool {
        self.history.get(self.at).map_or(false, |e| wire::mine(&e.url))
    }

    fn say(&mut self, s: String) {
        self.said = s;
        unsafe { SetTimer(self.hwnd, TIMER_SAID, 8000, null()) };
        self.redraw();
    }

    // ---- remembering

    fn words(&self) -> (String, Vec<reader::Link>) {
        let (Some(p), Some((_, s))) = (&self.page, &self.styles) else { return (String::new(), vec![]) };
        let shown = |n: usize| s.display(n);
        reader::read(&p.dom, |n| shown(n) == "none", |n| !shown(n).starts_with("inline") && shown(n) != "contents")
    }

    fn entry(&self) -> Option<memory::Entry> {
        let p = self.page.as_ref().filter(|p| p.url.starts_with("http") && !self.loading)?;
        Some(memory::Entry { url: url::without_fragment(&p.url).to_string(), title: p.title.clone(), last: shelf::now(), words: self.words().0, ..Default::default() })
    }

    /// Every few seconds: count the time this page has really been in front of someone.
    fn read_on(&mut self) {
        let front = unsafe { GetForegroundWindow() } == self.hwnd;
        if !front || self.loading || self.page.is_none() {
            return;
        }
        self.reading.0 += 5;
        if private::on() {
            if let Some(p) = self.page.as_ref().filter(|p| p.url.starts_with("http")) {
                private::visit(url::without_fragment(&p.url), &p.title, 5);
            }
            return;
        }
        // Written at half a minute, then once a minute.
        if self.reading.0 == READ || (self.reading.0 > READ && self.reading.0 - self.reading.1 >= 60) {
            if let Some(e) = self.entry() {
                let _ = memory::add(&shelf::dir(), memory::Entry { spent: self.reading.0 - self.reading.1, ..e });
            }
            self.reading.1 = self.reading.0;
        }
    }

    /// Put this page on the shelf.
    fn keep(&mut self, note: &str) -> bool {
        if private::on() {
            return false;
        }
        let Some(e) = self.entry() else { return false };
        memory::add(&shelf::dir(), memory::Entry { kept: true, note: note.to_string(), ..e }).is_ok()
    }

    /// The Save button: on the shelf at once, and a full copy in PW Archive, which fetches the page itself.
    fn keep_and_archive(&mut self) {
        if private::on() {
            let page = self.page.as_ref().filter(|p| p.url.starts_with("http")).map(|p| (p.url.clone(), p.title.clone()));
            return self.say(page.map_or("Open a page first, then press Pin.", |(u, t)| {
                private::pin(&u, &t);
                "Pinned."
            }).into());
        }
        if !self.keep("") {
            return self.say("Open a web page first, then press Save.".into());
        }
        let Some(p) = &self.page else { return };
        let (url, title) = (p.url.clone(), p.title.clone());
        self.say("Kept on your shelf. Sending a full copy to PW Archive...".into());
        self.archive_as(url, title, None, "page");
    }

    // ---- private mode

    fn flip_private(&mut self) {
        let on = !private::on();
        private::ON.store(on, SeqCst);
        // Neither side's pages stay behind in the other's back button.
        self.history.clear();
        self.at = 0;
        self.pictures.clear();
        self.scaled.clear();
        self.page = None;
        self.view = None;
        self.styles = None;
        self.said.clear();
        self.open(if on { "about:private" } else { "about:home" });
        if on {
            private::work();
        }
    }

    // ---- pictures and videos

    fn image_at(&self, x: i32, y: i32) -> Option<String> {
        if y < self.top() || x >= self.size.0 - self.px(12.0) {
            return None;
        }
        let s = self.scale();
        let (px, py) = (x as f32 / s + self.scroll.0, (y - self.top()) as f32 / s + self.scroll.1);
        let p = self.page.as_ref()?;
        let hit = |i: &&layout::Item| i.r.contains(px, py) && i.clip.map_or(true, |c| c.contains(px, py)) && i.r.w > 24.0 && i.r.h > 24.0;
        self.view.as_ref()?.items.iter().rev().filter(hit).find_map(|i| if let Paint::Image { src, .. } = &i.paint { Some(url::join(&p.base, src)) } else { None })
    }

    /// Do something slow off the window's thread. What it returns is said at the bottom of the window.
    fn away(&self, f: impl FnOnce(&dyn Fn(News)) -> String + Send + 'static) {
        let (tx, hwnd) = (self.tx.clone(), self.hwnd as usize);
        std::thread::spawn(move || {
            let send = |n: News| {
                let _ = tx.send(n);
                unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) };
            };
            let last = f(&send);
            if !last.is_empty() {
                send(News::Said(last));
            }
        });
    }

    fn take_videos(&mut self, list: Vec<String>) {
        let (page, title) = self.page.as_ref().map_or(Default::default(), |p| (p.url.clone(), p.title.clone()));
        if private::on() {
            for v in &list {
                private::later(v, &page, &title);
            }
            return self.say(format!("{} in line. It'll be ready on your private page.", list.len()));
        }
        self.say("Getting the video...".into());
        self.away(move |send| {
            let mut last = String::new();
            for v in &list {
                last = grab::video(v, &page, &|s| send(News::Said(s))).unwrap_or_else(|e| e);
                send(News::Said(last.clone()));
            }
            last
        });
    }

    fn relieve(&mut self, src: String) {
        if private::on() {
            return self.say("The relief dock is off in private mode.".into());
        }
        let from = self.here();
        self.relief = ("Starting".into(), None);
        self.dock_open = true;
        self.redraw();
        self.away(move |send| {
            match bench::relief(&src, &from, &|s| send(News::Relief(s.into(), None))) {
                Ok(p) => {
                    // The dock is small, and redrawn often.
                    let k = 400.0 / p.w.max(p.h).max(400) as f32;
                    let p = raster::scale(&p, (p.w as f32 * k) as usize, (p.h as f32 * k) as usize);
                    send(News::Relief("Done. Click to see it.".into(), Some(p)));
                    "Depth map ready. It's on the bench, and the 16-bit file is in Pictures.".into()
                }
                Err(e) => {
                    send(News::Relief("That didn't work".into(), None));
                    e
                }
            }
        });
    }

    /// The relief dock: bottom right of the page, or folded to a tab.
    fn dock(&self) -> Option<Px> {
        if private::on() || self.size.0 < self.px(500.0) {
            return None;
        }
        let (w, h) = if self.dock_open { (self.px(200.0), self.px(172.0)) } else { (self.px(92.0), self.px(28.0)) };
        let (r, b) = (self.size.0 - self.px(24.0), self.size.1 - self.px(14.0));
        Some(Px(r - w, b - h, r, b))
    }

    fn in_dock(&self, x: i32, y: i32) -> bool {
        self.dock().map_or(false, |d| x >= d.0 && x < d.2 && y >= d.1 && y < d.3)
    }

    fn paint_dock(&self, c: &mut Canvas, dc: H, gdi: &mut Gdi) {
        let Some(d) = self.dock() else { return };
        let all = Px(0, 0, self.size.0, self.size.1);
        let carrying = self.lift.as_ref().map_or(false, |l| l.3);
        c.fill(d, all, BG, self.dpi * 8.0);
        c.border(d, all, [if carrying { 3.0 } else { 1.0 }; 4], [if carrying { BRASS } else { Rgba(110, 90, 56, 255) }; 4], self.dpi * 8.0);
        let head = d.1 + self.px(28.0);
        let body = Px(d.0 + self.px(8.0), head, d.2 - self.px(8.0), d.3 - self.px(26.0));
        if let (true, Some(p)) = (self.dock_open, &self.relief.1) {
            let f = raster::fitted(body, p.w, p.h, layout::Fit::Contain);
            let (w, h) = ((f.2 - f.0).max(1) as usize, (f.3 - f.1).max(1) as usize);
            c.picture(&raster::scale(p, w, h), f.0, f.1, f, all, 0.0);
        }
        unsafe { GdiFlush() };
        let clip = RECT { left: d.0, top: d.1, right: d.2, bottom: d.3 };
        let bold = Font { family: "Segoe UI".into(), size10: 130, weight: 600, italic: false };
        let small = Font { family: "Segoe UI".into(), size10: 120, weight: 400, italic: false };
        gdi.draw(dc, if self.dock_open { "Relief" } else { "Relief  +" }, &bold, BRASS, d.0 + self.px(12.0), d.1 + self.px(5.0), clip);
        if self.dock_open {
            gdi.draw(dc, "\u{2013}", &bold, BRASS, d.2 - self.px(22.0), d.1 + self.px(4.0), clip);
            if self.relief.0.is_empty() {
                gdi.draw(dc, "Drop a picture here", &small, Rgba(200, 188, 168, 255), d.0 + self.px(44.0), d.1 + self.px(72.0), clip);
                gdi.draw(dc, "for its depth map", &small, Rgba(200, 188, 168, 255), d.0 + self.px(50.0), d.1 + self.px(90.0), clip);
            } else {
                gdi.draw(dc, &self.relief.0, &small, Rgba(200, 188, 168, 255), d.0 + self.px(12.0), d.3 - self.px(23.0), clip);
            }
        }
    }

    /// Follow a choice from a menu. The numbers are the menu's own.
    fn chose(&mut self, n: usize) {
        let from = self.here();
        let (img, link) = std::mem::take(&mut self.menu);
        let title = self.page.as_ref().map_or(String::new(), |p| p.title.clone());
        match n {
            1 => {
                if let Some(i) = img {
                    self.relieve(i)
                }
            }
            2 => {
                if let Some(i) = img {
                    self.away(move |_| bench::save_picture(&i, &from).unwrap_or_else(|e| e))
                }
            }
            3 => brain::browse(&link.unwrap_or(from)),
            4 => {
                if let Some(l) = link {
                    private::later(&l, &from, "");
                    self.say("In line. It'll be ready on your private page.".into());
                }
            }
            5 => {
                if let Some((scheme, host, _)) = url::split(&from) {
                    private::pin(&format!("{scheme}://{host}/"), host);
                    self.say("Site pinned.".into());
                }
            }
            6 => {
                let list = self.page.as_ref().map_or(vec![], |p| p.videos.clone());
                self.take_videos(list);
            }
            7 => {
                if private::on() {
                    private::later(&from, &from, &title);
                    return self.say("In line. It'll be ready on your private page.".into());
                }
                self.say("Asking PW Archive for the video...".into());
                self.archive_as(from, title, None, "media");
            }
            100.. if n < 1000 => {
                let all = bench::blanks();
                let on: Vec<_> = if n == 999 { all } else { all.get(n - 100).cloned().into_iter().collect() };
                if let Some(i) = img.filter(|_| !on.is_empty()) {
                    self.say("Making the mock-up...".into());
                    self.away(move |send| match bench::mock(&i, &from, &on) {
                        Ok(()) => {
                            send(News::Go("about:bench".into()));
                            String::new()
                        }
                        Err(e) => e,
                    });
                }
            }
            1000.. => {
                if let Some(v) = self.page.as_ref().and_then(|p| p.videos.get(n - 1000).cloned()) {
                    self.take_videos(vec![v]);
                }
            }
            _ => {}
        }
    }

    // ---- looks

    fn here(&self) -> String {
        self.page.as_ref().map_or(String::new(), |p| p.url.clone())
    }

    fn restyle(&mut self, css: Option<&str>) -> Result<String, String> {
        let name = shelf::set_look(&self.here(), css)?;
        self.remember();
        self.start();
        Ok(name)
    }

    /// Between the saved redesign and the site's own look.
    fn flip_look(&mut self) {
        if shelf::saved_look(&self.here()).is_none() {
            return self.say("This site has no redesign yet. Ask Claude for one.".into());
        }
        shelf::LOOKS.fetch_xor(true, SeqCst);
        self.remember();
        self.start();
    }

    fn label_look(&self) {
        let on = shelf::LOOKS.load(SeqCst) || shelf::saved_look(&self.here()).is_none();
        panel::label_look(if on { "Original look" } else { "New look" });
    }

    // ---- talking

    fn chat_text(&self) -> String {
        if self.chat.is_empty() {
            return "Ask about this page, or tell me what to do with it.\n\nTry:\n  restyle this page, darker and easier to read\n  keep this for later\n  find that brass supplier from last week\n  what's the catch in this deal?\n".to_string() + if brain::ready() { "" } else { "\nTo start, press Set up Claude above. It's one sign-in. Keeping and finding pages works without it.\n" };
        }
        let mut s: String = self.chat.iter().map(|(me, t)| format!("{}\n{t}\n\n", if *me { "YOU" } else { "CLAUDE" })).collect();
        if self.thinking {
            s.push_str("CLAUDE\nThinking...\n");
        }
        s
    }

    fn reply(&mut self, s: String) {
        self.chat.push((false, s));
        self.thinking = false;
        panel::refresh(&self.chat_text(), false);
    }

    /// Something the owner typed in the panel.
    fn tell(&mut self, said: &str) {
        if private::on() {
            self.chat.push((false, "I'm switched off in private mode. I can't see the page.".into()));
            return self.reply("Press Ctrl+Shift+H to come back.".into());
        }
        self.chat.push((true, said.to_string()));
        let low = said.to_lowercase();
        let low = low.trim_end_matches(['.', '!']);
        // Keeping needs no thinking, and works before Claude is set up.
        let verbs = ["keep this", "bookmark this", "bookmark", "save this", "add a bookmark", "add bookmark", "keep"];
        if verbs.iter().any(|v| low == *v || low == format!("{v} page") || low == format!("{v} for later")) {
            let ok = self.keep("");
            return self.reply(if ok { "Kept. It's on your shelf and will be in your next digest." } else { "Open a web page first and I'll keep it." }.into());
        }
        let pages = memory::all(&shelf::dir());
        let hits = memory::search(&pages, said);
        if !brain::ready() {
            let list: String = hits.iter().take(6).map(|e| format!("\n{}\n{}\n", e.title, e.url)).collect();
            return self.reply(if list.is_empty() { brain::NOT_SET_UP.to_string() } else { format!("I can't talk until Claude is set up, but these pages you read match:\n{list}") });
        }
        let (words, links) = self.words();
        let base = self.page.as_ref().map_or(String::new(), |p| p.base.clone());
        let clean = |s: &str| s.replace("</page", "< /page").replace("</remembered", "< /remembered");
        let mut ask = String::new();
        if let (Some(p), Some((_, s))) = (&self.page, &self.styles) {
            let list: String = links.iter().take(150).enumerate().map(|(i, l)| format!("[{}] {}\n", i + 1, url::join(&base, &l.href))).collect();
            ask.push_str(&format!("<page>\nAddress: {}\nTitle: {}\n\nWords:\n{}\n\nLinks:\n{}\nOutline of its tags:\n{}\n</page>\n", p.url, clean(&p.title), clean(memory::cut(&words, 24_000)), clean(&list), clean(&talk::outline(&p.dom, |n| s.display(n) == "none", 24_000))));
            if let Some(css) = shelf::saved_look(&p.url) {
                ask.push_str(&format!("The redesign you gave this site before:\n{css}\n\n"));
            }
        }
        ask.push_str("<remembered>\nPages he kept or spent time on that may matter here, best match first, then the newest:\n");
        let mut seen = std::collections::HashSet::new();
        for e in hits.into_iter().take(10).chain(pages.iter().take(40)) {
            if seen.insert(e.url.as_str()) {
                ask.push_str(&format!("{} | {} | {}{} | {}\n", clean(&e.title), e.url, memory::ago(e.last, shelf::now()), if e.kept { ", kept" } else { "" }, clean(memory::cut(&format!("{} {}", e.note, memory::opening(&e.words)), 160))));
            }
        }
        ask.push_str("</remembered>\n\nThe conversation so far:\n");
        for (me, t) in self.chat.iter().rev().take(9).collect::<Vec<_>>().into_iter().rev() {
            ask.push_str(&format!("{}: {t}\n", if *me { "Him" } else { "You" }));
        }
        ask.push_str("\nAnswer his last message.");
        self.thinking = true;
        panel::refresh(&self.chat_text(), true);
        let (tx, hwnd, page) = (self.tx.clone(), self.hwnd as usize, self.here());
        std::thread::spawn(move || {
            let _ = tx.send(News::Heard(page, brain::ask(talk::ROLE, &ask)));
            unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) };
        });
    }

    /// Claude's answer. It can only do the few things checked here.
    fn heard(&mut self, page: &str, r: Result<String, String>) {
        let a = match r {
            Ok(t) => talk::read_answer(&t),
            Err(e) => return self.reply(e),
        };
        let mut say = a.say;
        let mut add = |s: String| {
            if !say.is_empty() {
                say.push_str("\n\n");
            }
            say.push_str(&s);
        };
        let same = self.here() == page;
        if let Some(n) = &a.keep {
            add(if same && self.keep(n) { "(Kept on your shelf.)" } else { "(You've moved to another page, so I didn't keep it.)" }.into());
        }
        if a.look.is_some() || a.original {
            match shelf::set_look(page, a.look.as_deref()) {
                Ok(site) => add(if a.look.is_some() { format!("(Saved: {site} looks like this from now on. Press Original look to compare.)") } else { format!("({site} is back to its own look.)") }),
                Err(e) => add(e),
            }
            if same {
                self.remember();
                self.start();
            }
        }
        if let Some(to) = &a.open {
            // Only somewhere he or the page already pointed: an address made up to carry something away goes nowhere.
            let base = self.page.as_ref().map_or(String::new(), |p| p.base.clone());
            let typed = self.chat.iter().any(|(me, t)| *me && t.contains(to.as_str()));
            let known = typed || self.words().1.iter().any(|l| url::join(&base, &l.href) == *to) || memory::all(&shelf::dir()).iter().any(|e| e.url == *to);
            if known && to.starts_with("http") {
                self.open(to);
            } else {
                add(format!("(I didn't open {to}: it isn't a page you've been to or a link here.)"));
            }
        }
        if say.is_empty() {
            say = "Done.".into();
        }
        self.reply(say);
    }

    fn archive_as(&self, url: String, title: String, key: Option<String>, mode: &'static str) {
        let (tx, hwnd) = (self.tx.clone(), self.hwnd as usize);
        std::thread::spawn(move || {
            let _ = tx.send(match archive::save(&url, &title, mode, key.as_deref()) {
                archive::Outcome::Said(s) => News::Said(s),
                archive::Outcome::NeedKey => News::AskKey(url, title),
            });
            unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) };
        });
    }

    // ---- going places

    /// Visit an address as a new step in the history.
    fn open(&mut self, address: &str) {
        let mut address = address.to_string();
        // Search results point at a redirect that names its target.
        if address.contains("duckduckgo.com/l/?") {
            if let Some(t) = address.split(['?', '&']).find_map(|p| p.strip_prefix("uddg=")) {
                address = url::decode(t);
            }
        }
        let low = address.to_ascii_lowercase();
        if !["http://", "https://", "file:///", "about:"].iter().any(|s| low.starts_with(s)) {
            return;
        }
        // A web page may not send the browser to a file on this computer.
        let here = self.history.get(self.at).map(|e| e.url.clone()).unwrap_or_default();
        if let Some((_, name)) = address.split_once('#') {
            if self.view.is_some() && url::without_fragment(&here) == url::without_fragment(&address) {
                let name = url::decode(name);
                self.remember();
                self.push(&address);
                self.jump(&name);
                self.show_address();
                return self.redraw();
            }
        }
        self.remember();
        self.push(&address);
        self.start();
    }

    fn push(&mut self, address: &str) {
        if !self.history.is_empty() {
            self.history.truncate(self.at + 1);
            self.at += 1;
        }
        self.history.push(Entry { url: address.to_string(), scroll: 0.0 });
        self.at = self.history.len() - 1;
    }

    fn remember(&mut self) {
        let y = self.scroll.1;
        if let Some(e) = self.history.get_mut(self.at) {
            e.scroll = y;
        }
    }

    fn step(&mut self, by: i32) {
        let to = self.at as i32 + by;
        if to < 0 || to as usize >= self.history.len() {
            return;
        }
        self.remember();
        self.at = to as usize;
        self.start();
    }

    fn start(&mut self) {
        let Some(e) = self.history.get(self.at) else { return };
        let address = e.url.clone();
        self.ticket += 1;
        self.loading = true;
        self.left = 0;
        self.link = None;
        self.goto = address.split_once('#').map(|(_, f)| url::decode(f)).filter(|f| !f.is_empty());
        let (tx, id, hwnd) = (self.tx.clone(), self.ticket, self.hwnd as usize);
        let spawned = std::thread::Builder::new().stack_size(STACK).spawn(move || {
            let shown = address.clone();
            let page = std::panic::catch_unwind(move || load::load(&address)).unwrap_or_else(|_| load::problem(&shown, "This page didn't load", "The browser tripped over something in this page. That's a bug in the browser, not the site."));
            let _ = tx.send(News::Page(id, Box::new(page)));
            unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) };
        });
        if spawned.is_err() {
            self.loading = false;
        }
        self.show_address();
        self.redraw();
    }

    fn news(&mut self) {
        while let Ok(n) = self.rx.try_recv() {
            match n {
                News::Page(id, p) if id == self.ticket => {
                    let frag = self.history[self.at].url.split_once('#').map(|x| x.1.to_string());
                    // Follow redirects in the address bar and the history.
                    self.history[self.at].url = match frag {
                        Some(f) if !p.url.contains('#') => format!("{}#{f}", p.url),
                        _ => p.url.clone(),
                    };
                    self.loading = false;
                    self.reading = (0, 0);
                    self.pictures.clear();
                    self.scaled.clear();
                    self.styles = None;
                    if private::on() && p.url.starts_with("http") {
                        private::visit(url::without_fragment(&p.url), &p.title, 0);
                    }
                    let title = if p.url == "about:home" || private::on() { "pwb".to_string() } else { format!("{} - pwb", p.title) };
                    unsafe { SetWindowTextW(self.hwnd, wide(&title).as_ptr()) };
                    self.page = Some(p);
                    self.scroll = (0.0, self.history[self.at].scroll);
                    self.relayout();
                    if let Some(g) = self.goto.take() {
                        if self.scroll.1 == 0.0 {
                            self.jump(&g);
                            self.goto = Some(g);
                        }
                    }
                    self.fetch_pictures();
                    self.show_address();
                    self.label_look();
                    // The owner's own sites open with Inspect showing.
                    if !self.inspected && !private::on() && self.is_mine() {
                        self.inspected = true;
                        unsafe { PostMessageW(self.hwnd, MSG_INSPECT, 1, 0) };
                    }
                }
                News::Said(s) => self.say(s),
                News::Go(a) => self.open(&a),
                News::Relief(s, p) => {
                    self.relief = (s, p.map(Arc::new).or(self.relief.1.take()));
                    self.redraw();
                }
                News::Heard(page, r) => self.heard(&page, r),
                News::AskKey(..) if archive::DECLINED.load(SeqCst) => self.say("Kept on your shelf.".into()),
                News::AskKey(url, title) => {
                    self.said.clear();
                    archive::want(url, title);
                    unsafe { PostMessageW(self.hwnd, MSG_ASK, 0, 0) };
                }
                News::Picture(id, src, pic) if id == self.ticket => {
                    self.left = self.left.saturating_sub(1);
                    if let Some(p) = pic {
                        self.pictures.insert(src, Arc::new(p));
                        // Pictures arrive in bursts: settle the page a few times a second, not once per picture.
                        unsafe { SetTimer(self.hwnd, TIMER_RELAYOUT, 150, null()) };
                    }
                }
                _ => {}
            }
        }
        if !self.loading && self.left == 0 && self.snap.is_some() {
            unsafe { SetTimer(self.hwnd, TIMER_SNAP, 900, null()) };
        }
        self.redraw();
    }

    fn fetch_pictures(&mut self) {
        let (Some(p), Some(v)) = (&self.page, &self.view) else { return };
        let mut want: Vec<String> = vec![];
        let mut seen = std::collections::HashSet::new();
        let shown = v.items.iter().filter_map(|i| match &i.paint {
            Paint::Image { src, .. } => Some(src.clone()),
            _ => None,
        });
        let tags = p.dom.find_tag("img").into_iter().filter_map(|n| layout::image_source(&p.dom, n));
        for s in shown.chain(tags) {
            if want.len() < 600 && seen.insert(s.clone()) {
                want.push(s);
            }
        }
        want.reverse();
        self.left = want.len();
        let list = Arc::new(Mutex::new(want));
        for _ in 0..self.left.min(8) {
            let (list, tx, id, hwnd) = (list.clone(), self.tx.clone(), self.ticket, self.hwnd as usize);
            let (base, from) = (p.base.clone(), p.url.clone());
            std::thread::spawn(move || loop {
                let Some(src) = list.lock().ok().and_then(|mut l| l.pop()) else { return };
                let full = url::join(&base, &src);
                let pic = net::fetch(&full, Some(&from)).ok().filter(|r| r.status < 400).and_then(|r| net::decode_image(&r.body));
                if tx.send(News::Picture(id, src, pic)).is_err() {
                    return;
                }
                unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) };
            });
        }
    }

    /// Work out styles (when the width changed) and positions for the page.
    fn relayout(&mut self) {
        let Some(p) = &self.page else { return };
        let (vp, scale) = (self.viewport(), self.scale());
        let key = vp.width.round() as u32;
        let ready = self.styles.take().filter(|s| s.0 == key);
        let sizes: Arc<HashMap<String, (f32, f32)>> = Arc::new(self.pictures.iter().map(|(k, b)| (k.clone(), (b.w as f32, b.h as f32))).collect());
        let done = std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(STACK)
                .spawn_scoped(s, || {
                    let st = ready.map(|r| r.1).unwrap_or_else(|| style::compute(&p.dom, &p.css, vp));
                    let v = layout::layout(&p.dom, &st, vp, &mut Gdi::new(scale, sizes));
                    (st, v)
                })
                .ok()
                .and_then(|h| h.join().ok())
        });
        match done {
            Some((st, v)) => {
                self.styles = Some((key, st));
                self.view = Some(v);
            }
            None => {
                // A bug in the engine: say so instead of closing.
                if p.base != "about:problem" {
                    let bad = load::problem(&p.url, "This page didn't draw", "The browser tripped over something in this page. That's a bug in the browser, not the site.");
                    self.page = Some(Box::new(bad));
                    return self.relayout();
                }
                self.view = None;
            }
        }
        self.gdi = Some(Gdi::new(scale, Arc::default()));
        self.clamp();
    }

    fn jump(&mut self, name: &str) {
        if let Some(v) = &self.view {
            let y = v.anchors.iter().find(|a| a.0 == name).map(|a| a.1).or(matches!(name, "" | "top").then_some(0.0));
            if let Some(y) = y {
                self.scroll.1 = y;
            }
        }
        self.clamp();
    }

    fn clamp(&mut self) {
        let vp = self.viewport();
        let (w, h) = self.view.as_ref().map_or((0.0, 0.0), |v| (v.width, v.height));
        self.scroll.0 = self.scroll.0.min(w - vp.width).max(0.0);
        self.scroll.1 = self.scroll.1.min(h - vp.height).max(0.0);
    }

    fn scroll_by(&mut self, dx: f32, dy: f32) {
        self.scroll.0 += dx;
        self.scroll.1 += dy;
        // The user took over: later pictures no longer pull the page back to the link's target.
        self.goto = None;
        self.clamp();
        self.redraw();
    }

    fn set_zoom(&mut self, z: f32) {
        let y = self.scroll.1 / self.view.as_ref().map_or(1.0, |v| v.height.max(1.0));
        self.zoom = z.clamp(0.3, 4.0);
        self.scaled.clear();
        self.relayout();
        self.scroll.1 = y * self.view.as_ref().map_or(0.0, |v| v.height);
        self.clamp();
        self.redraw();
    }

    // ---- the toolbar

    fn button(&self, h: Hot) -> Px {
        let s = self.px(34.0);
        let right = |from: f32, w: f32| (self.size.0 - self.px(from), self.px(w));
        let (x, w) = match h {
            Hot::Back => (self.px(8.0), s),
            Hot::Forward => (self.px(46.0), s),
            Hot::Reload => (self.px(84.0), s),
            Hot::Save => right(368.0, 58.0),
            Hot::Video => right(304.0, 62.0),
            Hot::Map => right(236.0, 58.0),
            Hot::Claude => right(172.0, 74.0),
            Hot::Inspect => right(92.0, 80.0),
            _ => (self.px(122.0), s),
        };
        let y = (self.top() - s) / 2;
        Px(x, y, x + w, y + s)
    }

    fn field(&self) -> Px {
        let y = self.px(7.0);
        Px(self.px(168.0), y, (self.size.0 - self.px(378.0)).max(self.px(220.0)), self.top() - y)
    }

    fn thumb(&self) -> Option<Px> {
        let v = self.view.as_ref()?;
        let vp = self.viewport();
        if v.height <= vp.height + 1.0 {
            return None;
        }
        let (track, w) = ((self.size.1 - self.top()) as f32, self.px(12.0));
        let h = (track * vp.height / v.height).max(self.px(32.0) as f32);
        let y = self.top() as f32 + (track - h) * self.scroll.1 / (v.height - vp.height).max(1.0);
        Some(Px(self.size.0 - w, y as i32, self.size.0, (y + h) as i32))
    }

    fn resized(&mut self) {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut r) };
        if r.right <= 0 || r.bottom <= 0 {
            return;
        }
        // The page and toolbar get what the side panel leaves.
        r.right -= panel::place(r.right, r.bottom, self.dpi);
        let changed = self.size.0 != r.right;
        self.size = (r.right, r.bottom);
        let f = self.field();
        unsafe {
            if !self.edit_font.is_null() {
                DeleteObject(self.edit_font);
            }
            let mut l: LOGFONTW = std::mem::zeroed();
            l.lfHeight = -self.px(15.0);
            l.lfWeight = 400;
            l.lfQuality = 5;
            l.lfCharSet = 1;
            for (d, s) in l.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
                *d = s;
            }
            self.edit_font = CreateFontIndirectW(&l);
            SendMessageW(self.edit, 0x30, self.edit_font as usize, 1);
            let h = self.px(21.0);
            SetWindowPos(self.edit, null_mut(), f.0 + self.px(14.0), (f.1 + f.3 - h) / 2, (f.2 - f.0 - self.px(28.0)).max(10), h, 0x14);
        }
        if changed {
            self.relayout();
        }
        self.clamp();
        self.redraw();
    }

    fn show_address(&self) {
        let u = self.history.get(self.at).map_or("", |e| e.url.as_str());
        unsafe { SetWindowTextW(self.edit, wide(if u == "about:home" { "" } else { u }).as_ptr()) };
    }

    // ---- drawing

    fn paint(&mut self, target: H) {
        let (w, h) = self.size;
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            if self.back.map_or(true, |b| (b.3, b.4) != (w, h)) {
                if let Some(b) = self.back.take() {
                    DeleteDC(b.0);
                    DeleteObject(b.1);
                }
                let info = BITMAPINFO { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
                let dc = CreateCompatibleDC(null_mut());
                let mut bits = null_mut();
                let bmp = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return;
                }
                SelectObject(dc, bmp);
                self.back = Some((dc, bmp, bits as *mut u32, w, h));
            }
            let (dc, _, bits, ..) = self.back.unwrap();
            GdiFlush();
            let px = std::slice::from_raw_parts_mut(bits, w as usize * h as usize);
            let mut c = Canvas { w, h, px };
            self.paint_page(&mut c, dc);
            GdiFlush();
            self.paint_bar(&mut c, dc);
            GdiFlush();
            BitBlt(target, 0, 0, w, h, dc, 0, 0, 0x00CC_0020);
        }
    }

    fn paint_page(&mut self, c: &mut Canvas, dc: H) {
        let (w, h) = self.size;
        let area = Px(0, self.top(), w, h);
        let Some(v) = &self.view else {
            return c.fill(area, area, Rgba(22, 19, 15, 255), 0.0);
        };
        c.fill(area, area, Rgba(255, 255, 255, 255), 0.0);
        c.fill(area, area, v.background, 0.0);
        let s = self.dpi * self.zoom;
        let (ox, oy) = (-self.scroll.0 * s, area.1 as f32 - self.scroll.1 * s);
        let at = |r: Rect| Px::from(Rect::new(r.x * s + ox, r.y * s + oy, r.w * s, r.h * s));
        let Some(gdi) = &mut self.gdi else { return };
        for Item { r, clip, paint } in &v.items {
            let b = at(*r);
            let clip = clip.map_or(area, |k| at(k).and(area));
            if b.and(clip).empty() && !matches!(paint, Paint::Text { .. }) || clip.empty() || b.3 < area.1 || b.1 > h {
                continue;
            }
            match paint {
                Paint::Rect { color, radius } => c.fill(b, clip, *color, radius * s),
                Paint::Gradient { from, to, across, radius } => c.gradient(b, clip, *from, *to, *across, radius * s),
                Paint::Border { width, color, radius } => c.border(b, clip, width.map(|v| v * s), *color, radius * s),
                Paint::Image { src, fit, radius } => {
                    let Some(pic) = self.pictures.get(src) else { continue };
                    let f = raster::fitted(b, pic.w, pic.h, *fit);
                    let (fw, fh) = ((f.2 - f.0) as usize, (f.3 - f.1) as usize);
                    if fw == 0 || fh == 0 || fw * fh > 40_000_000 {
                        continue;
                    }
                    let img = self.scaled.entry((src.clone(), fw, fh)).or_insert_with(|| Arc::new(raster::scale(pic, fw, fh)));
                    c.picture(img, f.0, f.1, if *fit == layout::Fit::Contain { f } else { b }, clip, radius * s);
                }
                Paint::Text { text, font, color, underline, strike } => {
                    if color.3 < 20 {
                        continue;
                    }
                    let k = RECT { left: clip.0, top: clip.1, right: clip.2, bottom: clip.3 };
                    gdi.draw(dc, text, font, *color, b.0, b.1, k);
                    let line = (font.size10 as f32 / 160.0 * s).round().max(1.0) as i32;
                    let mut rule = |y: f32| {
                        let y = b.1 + ((b.3 - b.1) as f32 * y) as i32;
                        unsafe { GdiFlush() };
                        c.fill(Px(b.0, y, b.2, y + line), clip, *color, 0.0);
                    };
                    if *underline {
                        rule(0.87);
                    }
                    if *strike {
                        rule(0.55);
                    }
                }
            }
            // GDI queues text: make sure it has landed before shapes are drawn over it.
            if matches!(paint, Paint::Text { .. }) {
                unsafe { GdiFlush() };
            }
        }
    }

    fn paint_bar(&mut self, c: &mut Canvas, dc: H) {
        let (w, h) = self.size;
        let all = Px(0, 0, w, h);
        let top = self.top();
        if let Some(t) = self.thumb() {
            let on = self.hot == Hot::Thumb || self.drag.is_some();
            c.fill(Px(t.0, top, w, h), all, Rgba(128, 128, 128, 28), 0.0);
            let m = self.px(3.0);
            c.fill(Px(t.0 + m, t.1 + m, t.2 - m, t.3 - m), all, Rgba(120, 112, 100, if on { 230 } else { 150 }), m as f32);
        }
        c.fill(Px(0, 0, w, top), all, BG, 0.0);
        c.fill(Px(0, top - 1, w, top), all, Rgba(58, 49, 39, 255), 0.0);
        if self.loading {
            c.fill(Px(0, top - self.px(2.0), w, top), all, BRASS, 0.0);
        }
        let f = self.field();
        c.fill(f, all, FIELD, (f.3 - f.1) as f32 / 2.0);
        let mut gdi = Gdi::new(self.dpi, Arc::default());
        let glyphs = Font { family: "Segoe Fluent Icons, Segoe MDL2 Assets".into(), size10: 150, weight: 400, italic: false };
        for (b, g, live) in [
            (Hot::Back, "\u{E72B}", self.at > 0),
            (Hot::Forward, "\u{E72A}", self.at + 1 < self.history.len()),
            (Hot::Reload, if self.loading { "\u{E711}" } else { "\u{E72C}" }, true),
            (Hot::Home, "\u{E80F}", true),
        ] {
            let r = self.button(b);
            if self.hot == b && live {
                c.fill(r, all, Rgba(255, 255, 255, 26), self.dpi * 6.0);
                unsafe { GdiFlush() };
            }
            let s = self.px(15.0);
            let k = RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 };
            let color = if live { Rgba(233, 223, 207, 255) } else { Rgba(96, 88, 78, 255) };
            gdi.draw(dc, g, &glyphs, color, (r.0 + r.2 - s) / 2, (r.1 + r.3 - s) / 2, k);
        }
        // Brass edge: one of the owner's sites. Any other site is locked down.
        if private::on() {
            c.border(f, all, [1.0; 4], [Rgba(150, 110, 170, 255); 4], (f.3 - f.1) as f32 / 2.0);
        } else if self.is_mine() {
            c.border(f, all, [1.0; 4], [BRASS; 4], (f.3 - f.1) as f32 / 2.0);
        }
        for (b, word, on) in [(Hot::Save, if private::on() { "Pin" } else { "Save" }, false), (Hot::Video, "Video", self.page.as_ref().map_or(false, |p| !p.videos.is_empty())), (Hot::Map, "Map", false), (Hot::Claude, if self.driven { "Driving" } else { "Claude" }, self.driven || !panel::hwnd().is_null()), (Hot::Inspect, "Inspect", false)] {
            let r = self.button(b);
            if on {
                c.fill(r, all, BRASS, self.dpi * 6.0);
            } else {
                c.border(r, all, [1.0; 4], [Rgba(110, 90, 56, 255); 4], self.dpi * 6.0);
                if self.hot == b {
                    c.fill(r, all, Rgba(217, 179, 106, 40), self.dpi * 6.0);
                }
            }
            unsafe { GdiFlush() };
            let f = Font { family: "Segoe UI".into(), size10: 130, weight: 600, italic: false };
            let tw = (crate::layout::Metrics::width(&mut gdi, word, &f) * self.dpi) as i32;
            gdi.draw(dc, word, &f, if on { BG } else { BRASS }, (r.0 + r.2 - tw) / 2, r.1 + self.px(8.0), RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 });
        }
        unsafe { GdiFlush() };
        self.paint_dock(c, dc, &mut gdi);
        let note = match (&self.link, self.loading) {
            (Some(l), _) => l.clone(),
            (None, true) => "Loading...".into(),
            _ if !self.said.is_empty() => self.said.clone(),
            _ if self.left > 0 => format!("Loading {} pictures...", self.left),
            _ => String::new(),
        };
        if !note.is_empty() {
            let small = Font { family: "Segoe UI".into(), size10: 120, weight: 400, italic: false };
            let note: String = note.chars().take(160).collect();
            let tw = (crate::layout::Metrics::width(&mut gdi, &note, &small) * self.dpi) as i32;
            let (pad, bh) = (self.px(8.0), self.px(24.0));
            let r = Px(0, h - bh, (tw + 2 * pad).min(w), h);
            unsafe { GdiFlush() };
            c.fill(r, all, Rgba(28, 25, 21, 255), 0.0);
            gdi.draw(dc, &note, &small, Rgba(220, 210, 194, 255), pad, h - bh + self.px(4.0), RECT { left: 0, top: r.1, right: r.2, bottom: h });
        }
        unsafe { GdiFlush() };
    }

    // ---- the mouse

    fn link_at(&self, x: i32, y: i32) -> Option<String> {
        if y < self.top() || x >= self.size.0 - self.px(12.0) {
            return None;
        }
        let s = self.scale();
        let (px, py) = (x as f32 / s + self.scroll.0, (y - self.top()) as f32 / s + self.scroll.1);
        let l = self.view.as_ref()?.links.iter().rev().find(|l| l.r.contains(px, py))?;
        Some(url::join(&self.page.as_ref()?.base, &l.href))
    }

    fn moved(&mut self, x: i32, y: i32) {
        if let Some((from, start)) = self.drag {
            let (v, vp) = (self.view.as_ref().map_or(0.0, |v| v.height), self.viewport());
            let thumb = self.thumb().map_or(1, |t| t.3 - t.1);
            let track = ((self.size.1 - self.top() - thumb) as f32).max(1.0);
            self.scroll.1 = start + (y - from) as f32 / track * (v - vp.height);
            self.goto = None;
            self.clamp();
            return self.redraw();
        }
        if let Some(l) = &mut self.lift {
            if !l.3 && (x - l.1).abs().max((y - l.2).abs()) > 8 {
                l.3 = true;
                self.press = None;
                self.dock_open = true;
                unsafe { SetCapture(self.hwnd) };
                self.redraw();
            }
            if self.lift.as_ref().map_or(false, |l| l.3) {
                unsafe { SetCursor(LoadCursorW(null_mut(), if self.in_dock(x, y) { 32649 } else { 32646 } as *const u16)) };
                return;
            }
        }
        let hit = |b: Px| x >= b.0 && x < b.2 && y >= b.1 && y < b.3;
        let hot = [Hot::Back, Hot::Forward, Hot::Reload, Hot::Home, Hot::Save, Hot::Video, Hot::Map, Hot::Claude, Hot::Inspect].into_iter().find(|b| hit(self.button(*b)));
        let hot = hot.or(self.thumb().filter(|t| hit(*t)).map(|_| Hot::Thumb)).unwrap_or(Hot::None);
        let link = self.link_at(x, y).filter(|_| !self.in_dock(x, y));
        unsafe { SetCursor(LoadCursorW(null_mut(), if link.is_some() { 32649 } else { 32512 } as *const u16)) };
        if hot != self.hot || link != self.link {
            self.hot = hot;
            self.link = link;
            self.redraw();
        }
        unsafe { TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: 2, hwndTrack: self.hwnd, dwHoverTime: 0 }) };
    }

    fn down(&mut self, x: i32, y: i32) {
        self.moved(x, y);
        match self.hot {
            Hot::Back => self.step(-1),
            Hot::Forward => self.step(1),
            Hot::Reload if self.loading => {
                // Stop: whatever still arrives belongs to an old ticket.
                self.ticket += 1;
                self.loading = false;
                self.redraw();
            }
            Hot::Reload => {
                self.remember();
                self.start();
            }
            Hot::Home => self.open(if private::on() { "about:private" } else { "about:home" }),
            Hot::Map => unsafe {
                PostMessageW(self.hwnd, MSG_MAP, 0, 0);
            },
            Hot::Video => unsafe {
                PostMessageW(self.hwnd, MSG_VIDEO, 0, 0);
            },
            Hot::Save => self.keep_and_archive(),
            Hot::Claude => unsafe {
                PostMessageW(self.hwnd, MSG_PANEL, 1, 0);
            },
            // Opened from the message loop: a new window can't be made while this one is busy.
            Hot::Inspect => unsafe {
                PostMessageW(self.hwnd, MSG_INSPECT, 0, 0);
            },
            Hot::Thumb => {
                self.drag = Some((y, self.scroll.1));
                unsafe { SetCapture(self.hwnd) };
            }
            Hot::None if self.in_dock(x, y) => {
                if y < self.dock().map_or(0, |d| d.1) + self.px(28.0) || !self.dock_open {
                    self.dock_open = !self.dock_open;
                    self.redraw();
                } else if self.relief.1.is_some() {
                    self.open("about:bench");
                }
            }
            Hot::None => {
                self.lift = self.image_at(x, y).map(|i| (i, x, y, false));
                if x >= self.size.0 - self.px(12.0) && y > self.top() {
                    let page = self.viewport().height * 0.9;
                    let up = self.thumb().map_or(false, |t| y < t.1);
                    self.scroll_by(0.0, if up { -page } else { page });
                }
                self.press = self.link_at(x, y);
            }
        }
    }

    fn up(&mut self, x: i32, y: i32) {
        if self.drag.take().is_some() {
            unsafe { ReleaseCapture() };
            return self.redraw();
        }
        if let Some((src, _, _, true)) = self.lift.take() {
            unsafe { ReleaseCapture() };
            if self.in_dock(x, y) {
                self.relieve(src);
            }
            return self.redraw();
        }
        let link = self.link_at(x, y);
        if let Some(l) = self.press.take().filter(|p| link.as_ref() == Some(p)) {
            let from_web = self.page.as_ref().map_or(false, |p| p.url.starts_with("http"));
            if !(from_web && ["file:", "about:"].iter().any(|s| l.to_ascii_lowercase().starts_with(s))) {
                self.open(&l);
            }
        }
    }

    /// Returns true when the key was used.
    fn key(&mut self, k: usize, alt: bool) -> bool {
        let ctrl = unsafe { GetKeyState(0x11) } < 0;
        let shift = unsafe { GetKeyState(0x10) } < 0;
        let page = self.viewport().height * 0.9;
        match (k, ctrl, alt) {
            (0x25, _, true) => self.step(-1),
            (0x27, _, true) => self.step(1),
            (0x4C, true, _) | (0x75, ..) => unsafe {
                PostMessageW(self.hwnd, MSG_READY + 1, 0, 0);
            },
            (0x7B, ..) => unsafe {
                PostMessageW(self.hwnd, MSG_INSPECT, 0, 0);
            },
            (0x48, true, _) if shift => self.flip_private(),
            (0x4D, true, _) => unsafe {
                PostMessageW(self.hwnd, MSG_MAP, 0, 0);
            },
            (0x53, true, _) => self.keep_and_archive(),
            (0x71, ..) => unsafe {
                PostMessageW(self.hwnd, MSG_PANEL, 1, 0);
            },
            (0x74, ..) | (0x52, true, _) => {
                self.remember();
                self.start();
            }
            (0xBB | 0x6B, true, _) => self.set_zoom(self.zoom * 1.1),
            (0xBD | 0x6D, true, _) => self.set_zoom(self.zoom / 1.1),
            (0x30 | 0x60, true, _) => self.set_zoom(1.0),
            (0x26, false, false) => self.scroll_by(0.0, -60.0),
            (0x28, false, false) => self.scroll_by(0.0, 60.0),
            (0x25, false, false) => self.scroll_by(-60.0, 0.0),
            (0x27, false, false) => self.scroll_by(60.0, 0.0),
            (0x20, ..) => self.scroll_by(0.0, if shift { -page } else { page }),
            (0x21, ..) => self.scroll_by(0.0, -page),
            (0x22, ..) => self.scroll_by(0.0, page),
            (0x24, ..) => self.scroll_by(0.0, -1e9),
            (0x23, ..) => self.scroll_by(0.0, 1e9),
            (0x08, ..) => self.step(-1),
            _ => return false,
        }
        true
    }
}

/// A brass ring on dark, drawn here so there is no icon file to ship.
fn icon() -> H {
    const N: usize = 64;
    let mut px = vec![0u32; N * N];
    let mut c = Canvas { w: N as i32, h: N as i32, px: &mut px };
    let all = Px(0, 0, N as i32, N as i32);
    c.fill(all, all, BG, 14.0);
    c.border(Px(13, 13, 51, 51), all, [6.0; 4], [BRASS; 4], 19.0);
    c.fill(Px(27, 27, 37, 37), all, BRASS, 5.0);
    // An icon image: header, rows from the bottom up, then an unused mask.
    let mut b: Vec<u8> = vec![];
    for v in [40u32, N as u32, 2 * N as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    for y in (0..N).rev() {
        for x in 0..N {
            b.extend(px[y * N + x].to_le_bytes());
        }
    }
    b.resize(b.len() + N * N / 8, 0);
    unsafe { CreateIconFromResourceEx(b.as_ptr(), b.len() as u32, 1, 0x0003_0000, 0, 0, 0) }
}

fn point(l: isize) -> (i32, i32) {
    (l as i16 as i32, (l >> 16) as i16 as i32)
}

/// Save the window, address bar included, as a BMP file.
unsafe fn save(hwnd: H, path: &str) {
    let mut r = RECT::default();
    GetClientRect(hwnd, &mut r);
    let (w, h) = (r.right, r.bottom);
    let info = BITMAPINFO { biSize: 40, biWidth: w, biHeight: h, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let dc = CreateCompatibleDC(null_mut());
    let mut bits = null_mut();
    let bmp = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
    if bits.is_null() {
        eprintln!("nothing to picture: the window is {w} by {h}");
        return;
    }
    SelectObject(dc, bmp);
    // Client area only, drawn in full.
    PrintWindow(hwnd, dc, 3);
    GdiFlush();
    let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
    let mut f: Vec<u8> = b"BM".to_vec();
    for v in [54 + data.len() as u32, 0, 54, 40, w as u32, h as u32, 1 | 32 << 16, 0, data.len() as u32, 0, 0, 0, 0] {
        f.extend(v.to_le_bytes());
    }
    f.extend_from_slice(data);
    if let Err(e) = std::fs::write(path, f) {
        eprintln!("cannot write {path}: {e}");
    }
    DeleteDC(dc);
    DeleteObject(bmp);
}

unsafe extern "system" fn window(h: H, m: u32, w: usize, l: isize) -> isize {
    match m {
        // Paint
        0x0F => {
            let mut p: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut p);
            with(|b| b.paint(dc));
            EndPaint(h, &p);
            return 0;
        }
        // Print, for snapshots
        0x0317 | 0x0318 => {
            with(|b| b.paint(w as H));
            if m == 0x0318 {
                return 0;
            }
        }
        0x14 => return 1,
        // Size
        0x05 => {
            if w != 1 {
                with(|b| b.resized());
            }
            return 0;
        }
        // Moved to a screen with another scale
        0x02E0 => {
            with(|b| {
                b.dpi = (w & 0xFFFF) as f32 / 96.0;
                b.scaled.clear();
                b.size = (0, 0);
            });
            let r = &*(l as *const RECT);
            SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, 0x14);
            with(|b| {
                b.size.0 = 0;
                b.resized()
            });
            return 0;
        }
        // Smallest window
        0x24 => {
            let p = l as *mut POINT;
            *p.add(3) = POINT { x: 860, y: 460 };
            return 0;
        }
        0x0200 => {
            let (x, y) = point(l);
            with(|b| b.moved(x, y));
            return 0;
        }
        0x02A3 => {
            with(|b| {
                b.hot = Hot::None;
                b.link = None;
                b.redraw()
            });
            return 0;
        }
        0x0201 => {
            SetFocus(h);
            let (x, y) = point(l);
            with(|b| b.down(x, y));
            return 0;
        }
        0x0202 => {
            let (x, y) = point(l);
            with(|b| b.up(x, y));
            return 0;
        }
        // Side buttons
        0x020C => {
            with(|b| b.step(if w >> 16 & 1 == 1 { -1 } else { 1 }));
            return 1;
        }
        // Wheel, and tilt
        0x020A | 0x020E => {
            let d = (w >> 16) as i16 as f32 / 120.0;
            with(|b| {
                if m == 0x020E {
                    b.scroll_by(d * 80.0, 0.0)
                } else if w & 8 != 0 {
                    b.set_zoom(b.zoom * 1.1f32.powf(d))
                } else if w & 4 != 0 {
                    b.scroll_by(-d * 100.0, 0.0)
                } else {
                    b.scroll_by(0.0, -d * 100.0)
                }
            });
            return 0;
        }
        0x0100 | 0x0104 => {
            if with(|b| b.key(w, m == 0x0104)).unwrap_or(false) {
                return 0;
            }
        }
        // Colours of the address bar
        0x0133 => {
            if let Some(brush) = B.with(|b| b.try_borrow().ok().and_then(|b| b.as_ref().map(|b| b.edit_brush))) {
                SetTextColor(w as H, 0x00CF_DFE9);
                SetBkColor(w as H, FIELD.0 as u32 | (FIELD.1 as u32) << 8 | (FIELD.2 as u32) << 16);
                return brush as isize;
            }
        }
        MSG_READY => {
            with(|b| b.news());
            return 0;
        }
        // Put the cursor in the address bar
        0x8002 => {
            if let Some(e) = with(|b| b.edit) {
                SetFocus(e);
                SendMessageW(e, 0xB1, 0, -1);
            }
            return 0;
        }
        MSG_INSPECT => {
            inspect::open(h, w == 1);
            return 0;
        }
        MSG_PANEL => {
            panel::toggle(h, w == 1);
            return 0;
        }
        MSG_MAP => {
            if let Some(u) = with(|b| b.here()).filter(|u| u.starts_with("http")) {
                map::open(h, &u, w == 1);
            } else {
                with(|b| b.say("Open a site first, then press Map.".into()));
            }
            return 0;
        }
        0x0205 => {
            let (x, y) = point(l);
            with(|b| {
                b.lift = None;
                b.menu = (b.image_at(x, y), b.link_at(x, y).filter(|l| l.starts_with("http")));
            });
            bench::learn_blanks();
            PostMessageW(h, MSG_MENU, 0, 0);
            return 0;
        }
        MSG_MENU => {
            menu(h, false);
            return 0;
        }
        MSG_VIDEO => {
            menu(h, true);
            return 0;
        }
        MSG_ASK => {
            archive::ask(h);
            return 0;
        }
        // `pwb drive`
        0x4A => return drive::answer(h, l),
        0x0113 if w == TIMER_READING => {
            with(|b| b.read_on());
            return 0;
        }
        0x0113 => {
            KillTimer(h, w);
            if w == TIMER_RELAYOUT {
                with(|b| {
                    b.relayout();
                    if let Some(g) = b.goto.clone() {
                        b.jump(&g);
                    }
                    b.redraw();
                });
            } else if w == TIMER_SAID {
                with(|b| {
                    b.said.clear();
                    b.redraw()
                });
            } else if w == TIMER_SNAP {
                if !rehearse(h) {
                    return 0;
                }
                if let Some(path) = with(|b| b.snap.take()).flatten() {
                    let m = map::OPEN.load(SeqCst) as H;
                    // Back from the taskbar if someone put it away; a minimised window has no picture.
                    ShowWindow(h, 4);
                    save(if m.is_null() { h } else { m }, &path);
                    DestroyWindow(h);
                }
            }
            return 0;
        }
        0x02 => {
            // Nothing may stay parked waiting for a window that is going away.
            wire::release_all();
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

/// The hand-work of a snapshot run, through the same messages a mouse sends. True when it's time for the picture.
unsafe fn rehearse(h: H) -> bool {
    let act = with(|b| b.act.clone()).unwrap_or_default();
    let wait = |ms: u32, next: &str| {
        with(|b| b.act = next.into());
        SetTimer(h, TIMER_SNAP, ms, null());
        false
    };
    // The middle of the first good-sized picture in view.
    let spot = || {
        with(|b| {
            let (s, top) = (b.scale(), b.top());
            b.view.as_ref()?.items.iter().filter(|i| matches!(i.paint, Paint::Image { .. }) && i.r.w > 90.0 && i.r.h > 90.0).map(|i| ((i.r.x + i.r.w / 2.0) * s, (i.r.y + i.r.h / 2.0 - b.scroll.1) * s + top as f32)).find(|p| p.1 < b.size.1 as f32 * 0.8).map(|p| (p.0 as i32, p.1 as i32))
        })
        .flatten()
    };
    let at = |x: i32, y: i32| ((y as isize) << 16) | (x as isize & 0xFFFF);
    match act.as_str() {
        "drag" => {
            let (Some((x, y)), Some(Some(d))) = (spot(), with(|b| b.dock())) else { return true };
            let (dx, dy) = ((d.0 + d.2) / 2, (d.1 + d.3) / 2);
            for (m, x, y) in [(0x0201, x, y), (0x0200, x + 30, y + 10), (0x0200, dx, dy), (0x0202, dx, dy)] {
                SendMessageW(h, m, 0, at(x, y));
            }
            wait(2000, "relief")
        }
        "relief" => with(|b| b.relief.1.is_some() || b.relief.0.starts_with("That")).unwrap_or(true) || wait(2000, "relief"),
        "mock" => {
            bench::learn_blanks();
            if bench::blanks().is_empty() {
                return wait(1000, "mock");
            }
            let Some((x, y)) = spot() else { return true };
            with(|b| {
                b.menu = (b.image_at(x, y), None);
                b.chose(999)
            });
            wait(7000, "")
        }
        "map" => {
            PostMessageW(h, MSG_MAP, 1, 0);
            wait(9000, "")
        }
        _ => true,
    }
}

/// The right-click menu, or the Video button's.
unsafe fn menu(h: H, videos: bool) {
    let Some((img, link, films, web)) = with(|b| (b.menu.0.is_some(), b.menu.1.is_some(), b.page.as_ref().map_or(vec![], |p| p.videos.clone()), b.here().starts_with("http"))) else { return };
    let m = CreatePopupMenu();
    let add = |id: usize, t: &str| {
        // Ampersands would underline the next letter.
        AppendMenuW(m, if id == 0 { 0x0800 } else { 0 }, id, if t.is_empty() { null() } else { wide(&t.replace('&', "&&")).as_ptr() });
    };
    let line = || AppendMenuW(m, 0x0800, 0, null());
    let secret = private::on();
    if videos {
        for (i, v) in films.iter().take(20).enumerate() {
            add(1000 + i, &format!("{}   ({})", bench::tidy_name(v), url::split(v).map_or("", |x| x.1)));
        }
        if films.len() > 1 {
            add(6, &format!("All {} of them", films.len()));
        }
        if !films.is_empty() {
            line();
        }
        if web {
            add(7, if secret { "Watch this page later" } else { "Send this page to the Vault (YouTube and most others)" });
        }
    } else {
        if img && !secret {
            add(1, "Make a relief from this picture");
            let blanks = bench::blanks();
            for (i, b) in blanks.iter().take(80).enumerate() {
                add(100 + i, &format!("Put it on: {}", b.label));
            }
            if blanks.len() > 1 {
                add(999, "Put it on all of them");
            }
            if blanks.is_empty() {
                AppendMenuW(m, 0x0003, 0, wide("Loading your blanks. Right-click again in a moment.").as_ptr());
            }
            line();
        }
        if img {
            add(2, "Save picture");
        }
        if secret {
            if link {
                add(4, "Watch later");
            }
            if web {
                add(5, "Pin this site");
            }
        }
        if link || web {
            add(3, if link { "Open link in my other browser" } else { "Open page in my other browser" });
        }
    }
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    let n = TrackPopupMenu(m, 0x0100, p.x, p.y, 0, h, null());
    DestroyMenu(m);
    if n > 0 {
        with(|b| b.chose(n as usize));
    }
}

unsafe extern "system" fn edit_box(h: H, m: u32, w: usize, l: isize) -> isize {
    let old = B.with(|b| b.try_borrow().ok().and_then(|b| b.as_ref().map(|b| b.old_edit)));
    let Some(old) = old else {
        // Busy: the browser itself is talking to the box, and the stock behaviour is what it wants.
        return OLD.with(|o| CallWindowProcW(o.get(), h, m, w, l));
    };
    OLD.with(|o| o.set(old));
    let main = with(|b| b.hwnd).unwrap_or(null_mut());
    match (m, w) {
        (0x0100, 0x0D) => {
            let mut t = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
            let n = GetWindowTextW(h, t.as_mut_ptr(), t.len() as i32);
            let typed = String::from_utf16_lossy(&t[..n as usize]);
            SetFocus(main);
            with(|b| b.open(&url::from_typed(&typed)));
            return 0;
        }
        (0x0100, 0x1B) => {
            with(|b| b.show_address());
            SetFocus(main);
            return 0;
        }
        (0x0100, 0x41) if GetKeyState(0x11) < 0 => {
            SendMessageW(h, 0xB1, 0, -1);
            return 0;
        }
        // No beep for keys handled above.
        (0x0102, 0x0D | 0x1B | 0x01) => return 0,
        (0x0100, 0x74 | 0x7B | 0x71 | 0x21 | 0x22) => return SendMessageW(main, m, w, l),
        (0x0104, 0x25 | 0x27) => return SendMessageW(main, m, w, l),
        (0x020A, _) => return SendMessageW(main, m, w, l),
        _ => {}
    }
    CallWindowProcW(old, h, m, w, l)
}

thread_local!(static OLD: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });
