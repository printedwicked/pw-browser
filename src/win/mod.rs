//! The browser window: toolbar, address bar, page, scrolling, links and history.

mod archive;
mod bench;
mod brain;
mod card;
mod cookies;
mod crawl;
pub mod drive;
mod ffi;
mod frames;
pub mod grab;
mod hello;
mod inspect;
mod live;
mod load;
mod map;
mod media;
mod net;
mod panel;
mod player;
pub mod locker;
pub mod private;
mod relay;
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
use crate::{find, form, memory, reader, talk, url};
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
const TABS: f32 = 36.0;
const MSG_READY: u32 = 0x8001;
const MSG_INSPECT: u32 = 0x8004;
const MSG_ASK: u32 = 0x8005;
const MSG_FILL: u32 = 0x8150;
thread_local!(static FILL: std::cell::Cell<Option<(isize, RECT)>> = const { std::cell::Cell::new(None) });
const MSG_PANEL: u32 = 0x8006;
const MSG_MAP: u32 = 0x8007;
const MSG_MENU: u32 = 0x8008;
const MSG_VIDEO: u32 = 0x8009;
const MSG_TYPED: u32 = 0x800A;
const MSG_TYPE: u32 = 0x800B;
const MSG_CHOOSE: u32 = 0x800C;
const MSG_CRAWL: u32 = 0x800E;
const MSG_FORGET: u32 = 0x800F;
const TIMER_CRAWL: usize = 8;
const MSG_PLAY: u32 = 0x800D;
const TIMER_SAID: usize = 4;
const TIMER_READING: usize = 5;
const TIMER_STUCK: usize = 6;
const TIMER_RATE: usize = 7;
/// Seconds with a page in front of someone before it is remembered.
const READ: u64 = 30;
const TIMER_RELAYOUT: usize = 1;
const TIMER_SNAP: usize = 2;
/// Room for layout to walk very deep pages.
const STACK: usize = 256 << 20;

enum News {
    Page(u64, Box<Loaded>),
    Picture(u64, String, Option<Bitmap>),
    /// Fonts a page asked for are here.
    Fonts(u64),
    /// From a page's own thread, by its number.
    Live(u64, crate::web::Tell),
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

#[derive(Clone)]
struct Entry {
    url: String,
    scroll: f32,
    /// The running page it belongs to: going back within one doesn't load anything.
    live: u64,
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
    Crawl,
    Claude,
    Inspect,
    Tab(usize),
    Shut(usize),
    NewTab,
    Thumb,
}

/// One tab's page and history. The tab in front keeps its own in the browser itself.
#[derive(Default)]
struct Tab {
    ticket: u64,
    loading: bool,
    left: usize,
    page: Option<Box<Loaded>>,
    styles: Option<(u32, Arc<Styles>)>,
    view: Option<Page>,
    live: Option<live::Live>,
    pictures: HashMap<String, Arc<Bitmap>>,
    scaled: HashMap<(String, usize, usize, u64), Arc<Bitmap>>,
    history: Vec<Entry>,
    at: usize,
    scroll: (f32, f32),
    goto: Option<String>,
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
    /// Every tab in order; the one in front is an empty stand-in while its real self is in the fields below.
    tabs: Vec<Tab>,
    front: usize,
    /// The everyday tabs, set aside while private mode is on.
    aside: Option<(Vec<Tab>, usize)>,
    shut: Vec<String>,
    /// The last ticket handed out. Every load in every tab has its own.
    tickets: u64,
    /// The box being typed in: which control, and its window.
    typing: Option<(usize, H)>,
    /// A form about to be sent.
    form: Option<load::Form>,
    ticket: u64,
    loading: bool,
    left: usize,
    page: Option<Box<Loaded>>,
    styles: Option<(u32, Arc<Styles>)>,
    view: Option<Page>,
    live: Option<live::Live>,
    events: u64,
    clicked: Option<(std::time::Instant, i32, i32)>,
    pictures: HashMap<String, Arc<Bitmap>>,
    scaled: HashMap<(String, usize, usize, u64), Arc<Bitmap>>,
    gdi: Option<Gdi>,
    history: Vec<Entry>,
    at: usize,
    scroll: (f32, f32),
    goto: Option<String>,
    hot: Hot,
    link: Option<String>,
    press: Option<String>,
    /// The control the mouse went down on.
    held: Option<usize>,
    drag: Option<(i32, f32)>,
    snap: Option<String>,
    /// A snapshot run that first does something by hand: `drag`, `mock` or `map`.
    act: String,
    said: String,
    /// The box that finds words on the page, and whether it's open.
    seek: H,
    seeking: bool,
    /// Where they are: each find as one or more boxes, and whether it stays put in the window.
    hits: Vec<Vec<(Rect, bool)>>,
    hit: usize,
    /// The page has been laid out anew since the last look.
    moved_on: bool,
    /// The page has the whole screen: the window's style and place to go back to.
    full: Option<(isize, RECT)>,
    /// How fast bytes are moving, in words.
    rate: String,
    /// The film pressed on, and one to open in the player.
    film: Option<String>,
    play: Option<(String, String, String)>,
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
    /// The spider, while the Crawl pane is open.
    crawl: Option<crawl::Crawl>,
    /// The next drawing only has to move the spider.
    light: std::cell::Cell<bool>,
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
        let (act, address) = match address.and_then(|a| a.split_once(':')).filter(|a| snap.is_some() && ["drag", "mock", "map", "wait", "find", "thumbs", "form", "tabs", "press", "crawl", "follow", "pane"].contains(&a.0)) {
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
        // A snapshot run stays out of sight and out of the way: past the edge of the screen, off the taskbar, never in front.
        let (out, at) = if snap.is_some() { (0x0800_0080, -20000) } else { (0, i32::MIN) };
        let hwnd = CreateWindowExW(out, class.as_ptr(), wide("pwb").as_ptr(), 0x02CF_0000, at, if snap.is_some() { 0 } else { at }, (1200.0 * k) as i32, (820.0 * k) as i32, null_mut(), null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        // Child, tab stop, keep the end of long text in view.
        let edit = CreateWindowExW(0, wide("EDIT").as_ptr(), null(), 0x5001_0080, 0, 0, 10, 10, hwnd, null_mut(), inst, null());
        // The same for finding words, hidden until it's asked for.
        let seek = CreateWindowExW(0, wide("EDIT").as_ptr(), null(), 0x4001_0080, 0, 0, 10, 10, hwnd, null_mut(), inst, null());
        SEEK.with(|o| o.set(SetWindowLongPtrW(seek, -4, seek_box as *const () as isize)));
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
                tabs: vec![Tab::default()],
                front: 0,
                aside: None,
                shut: vec![],
                tickets: 0,
                typing: None,
                form: None,
                ticket: 0,
                loading: false,
                left: 0,
                page: None,
                styles: None,
                view: None,
                live: None,
                events: 0,
                clicked: None,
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
                held: None,
                drag: None,
                snap: snap.map(str::to_string),
                act: act.clone(),
                said: String::new(),
                seek,
                seeking: false,
                hits: vec![],
                hit: 0,
                moved_on: false,
                full: None,
                rate: String::new(),
                film: None,
                play: None,
                chat: vec![],
                thinking: false,
                reading: (0, 0),
                driven: false,
                dock_open: true,
                relief: (String::new(), None),
                lift: None,
                menu: (None, None),
                inspected: snap.is_some(),
                crawl: None,
                light: std::cell::Cell::new(false),
            })
        });
        SetTimer(hwnd, TIMER_RATE, 500, null());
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

const OFF: &str = "Nothing happened: that needs a script this page isn't running.";
const BG: Rgba = Rgba(28, 25, 21, 255);
const FIELD: Rgba = Rgba(46, 42, 38, 255);
const BRASS: Rgba = Rgba(217, 179, 106, 255);

impl Browser {
    fn px(&self, v: f32) -> i32 {
        (v * self.dpi).round() as i32
    }
    fn top(&self) -> i32 {
        if self.full.is_some() {
            return 0;
        }
        self.px(BAR + TABS)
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
        self.light.set(false);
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
        // The spider stops at once; its pane goes with the next message.
        self.crawl = None;
        unsafe { PostMessageW(self.hwnd, MSG_FORGET, 0, 0) };
        self.said.clear();
        self.stop_typing();
        self.park();
        if on {
            // The everyday tabs wait out of sight.
            self.aside = Some((std::mem::replace(&mut self.tabs, vec![Tab::default()]), self.front));
            self.front = 0;
            self.unpark(0);
            self.open("about:private");
        } else {
            cookies::drop_secret();
            live::drop_secret();
            // What was playing goes with it.
            unsafe { PostMessageW(player::OPEN.load(SeqCst) as H, 0x10, 0, 0) };
            let (tabs, front) = self.aside.take().unwrap_or((vec![Tab::default()], 0));
            self.tabs = tabs;
            self.unpark(front);
            if self.history.is_empty() {
                self.open("about:home");
            }
            self.refresh_front();
        }
        if on {
            private::work();
        }
    }

    // ---- finding words

    fn seek_bar(&self) -> Px {
        let r = self.size.0 - self.px(22.0);
        let y = self.top() + self.px(8.0);
        Px((r - self.px(392.0)).max(0), y, r, y + self.px(44.0))
    }

    /// Up, down and close, at the right of the bar.
    fn seek_button(&self, i: i32) -> Px {
        let b = self.seek_bar();
        let (s, m) = (self.px(32.0), self.px(6.0));
        let x = b.2 - m - (3 - i) * s;
        Px(x, b.1 + m, x + s, b.3 - m)
    }

    fn look_for(&mut self, on: bool) {
        self.seeking = on;
        unsafe {
            ShowWindow(self.seek, if on { 5 } else { 0 });
            if on {
                // What was looked for last is ready to be typed over.
                SendMessageW(self.seek, 0xB1, 0, -1);
            }
            SetFocus(if on { self.seek } else { self.hwnd });
        }
        self.hits.clear();
        if on {
            self.search(true);
        }
        self.redraw();
    }

    /// Look again: for new words from where the page is now, or for the same ones after the page changed.
    fn search(&mut self, fresh: bool) {
        self.moved_on = false;
        let words = unsafe { words_in(self.seek) };
        let (scale, top) = (self.scale(), self.scroll.1);
        let site = self.page.as_ref().map_or(String::new(), |p| text::site(&p.url));
        let Some(v) = self.view.as_ref().filter(|_| self.seeking) else { return };
        let mut gdi = Gdi::on(&site, scale, Arc::default());
        let mut wide = |t: &str, f: &Font| layout::Metrics::width(&mut gdi, t, f);
        let hits: Vec<Vec<(Rect, bool)>> = find::find(&v.items, &words)
            .into_iter()
            .take(5000)
            .map(|h| {
                h.into_iter()
                    .filter_map(|b| {
                        let i = &v.items[b.item];
                        let Paint::Text { text, font, .. } = &i.paint else { return None };
                        let (x, w) = (wide(&text[..b.from], font), wide(&text[b.from..b.to], font));
                        Some((Rect::new(i.r.x + x, i.r.y, w, i.r.h), i.fixed))
                    })
                    .collect()
            })
            .collect();
        let was = self.hits.get(self.hit).and_then(|h| h.first()).map(|h| h.0);
        self.hits = hits;
        let near = |p: (f32, f32)| self.hits.iter().enumerate().min_by(|a, b| { let d = |h: &Vec<(Rect, bool)>| h.first().map_or(f32::MAX, |h| (h.0.y - p.1).abs() * 4.0 + (h.0.x - p.0).abs()); d(a.1).total_cmp(&d(b.1)) }).map_or(0, |x| x.0);
        self.hit = match was.filter(|_| !fresh) {
            Some(r) => near((r.x, r.y)),
            None => self.hits.iter().position(|h| h.first().is_some_and(|h| h.1 || h.0.y >= top)).unwrap_or(0),
        };
        if fresh {
            self.show_hit();
        }
        self.redraw();
    }

    fn next_hit(&mut self, by: i32) {
        if !self.seeking {
            return self.look_for(true);
        }
        let n = self.hits.len() as i32;
        if n > 0 {
            self.hit = (self.hit as i32 + by).rem_euclid(n) as usize;
            self.show_hit();
        }
        self.redraw();
    }

    /// Bring it into view, a third of the way down, unless it's there already.
    fn show_hit(&mut self) {
        let Some(&(r, fixed)) = self.hits.get(self.hit).and_then(|h| h.first()) else { return };
        if fixed {
            return;
        }
        let vp = self.viewport();
        // Clear of the find bar as well.
        if r.y < self.scroll.1 + 70.0 || r.y + r.h > self.scroll.1 + vp.height - 30.0 {
            self.scroll.1 = r.y - vp.height / 3.0;
        }
        if r.x < self.scroll.0 || r.x + r.w > self.scroll.0 + vp.width {
            self.scroll.0 = r.x - vp.width / 3.0;
        }
        self.goto = None;
        self.clamp();
    }

    fn paint_hits(&self, c: &mut Canvas) {
        let (area, s) = (Px(0, self.top(), self.size.0, self.size.1), self.scale());
        for (i, h) in self.hits.iter().enumerate().filter(|_| self.seeking) {
            for (r, fixed) in h {
                let (sx, sy) = if *fixed { (0.0, 0.0) } else { self.scroll };
                let b = Px::from(Rect::new((r.x - sx) * s - 1.0, (r.y - sy) * s + area.1 as f32, r.w * s + 2.0, r.h * s));
                let now = i == self.hit;
                c.fill(b, area, if now { Rgba(255, 140, 0, 120) } else { Rgba(255, 221, 0, 90) }, 2.0);
                if now {
                    c.border(b, area, [2.0; 4], [Rgba(214, 96, 0, 255); 4], 2.0);
                }
            }
        }
    }

    fn paint_seek(&self, c: &mut Canvas, dc: H, gdi: &mut Gdi) {
        if !self.seeking {
            return;
        }
        let (b, all) = (self.seek_bar(), Px(0, 0, self.size.0, self.size.1));
        c.fill(b, all, BG, self.dpi * 8.0);
        c.border(b, all, [1.0; 4], [BRASS; 4], self.dpi * 8.0);
        let m = self.px(6.0);
        c.fill(Px(b.0 + m, b.1 + m, b.0 + self.px(212.0), b.3 - m), all, FIELD, self.dpi * 5.0);
        unsafe { GdiFlush() };
        let small = Font { family: "Segoe UI".into(), size10: 125, weight: 400, italic: false, space10: 0 };
        let icons = Font { family: "Segoe Fluent Icons, Segoe MDL2 Assets".into(), size10: 120, weight: 400, italic: false, space10: 0 };
        let some = !self.hits.is_empty();
        let empty = unsafe { GetWindowTextLengthW(self.seek) } == 0;
        let t = if empty { String::new() } else if some { format!("{} of {}", self.hit + 1, self.hits.len()) } else { "None".into() };
        let k = RECT { left: b.0, top: b.1, right: b.2, bottom: b.3 };
        gdi.draw(dc, &t, &small, if some { Rgba(220, 210, 194, 255) } else { Rgba(226, 132, 110, 255) }, b.0 + self.px(220.0), b.1 + self.px(13.0), k);
        for (i, g) in ["\u{E70E}", "\u{E70D}", "\u{E711}"].iter().enumerate() {
            let r = self.seek_button(i as i32);
            let live = some || i == 2;
            gdi.draw(dc, g, &icons, if live { BRASS } else { Rgba(96, 88, 78, 255) }, r.0 + self.px(10.0), r.1 + self.px(10.0), k);
        }
        unsafe { GdiFlush() };
    }

    // ---- pictures and videos

    fn image_at(&self, x: i32, y: i32) -> Option<String> {
        if y < self.top() || x >= self.size.0 - self.px(12.0) {
            return None;
        }
        let s = self.scale();
        let (px, py) = (x as f32 / s + self.scroll.0, (y - self.top()) as f32 / s + self.scroll.1);
        let p = self.page.as_ref()?;
        let hit = |i: &&layout::Item| !i.fixed && i.r.contains(px, py) && i.clip.map_or(true, |c| c.contains(px, py)) && i.r.w > 24.0 && i.r.h > 24.0;
        self.view.as_ref()?.items.iter().rev().filter(hit).find_map(|i| match &i.paint {
            // A canvas takes its own drags.
            Paint::Image { src, .. } if !src.starts_with("canvas:") && !src.starts_with("film:") => Some(url::join(&p.base, src)),
            _ => None,
        })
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
        self.take_from(list, page, title);
    }

    /// The film of the `<video>` under the mouse; empty if the page feeds it in a way that can't be followed.
    fn film_at(&self, x: i32, y: i32) -> Option<String> {
        if y < self.top() || x >= self.size.0 - self.px(12.0) || self.in_dock(x, y) || self.link_at(x, y).is_some_and(|l| l.starts_with("http")) {
            return None;
        }
        let s = self.scale();
        let (px, py) = (x as f32 / s + self.scroll.0, (y - self.top()) as f32 / s + self.scroll.1);
        let (v, p) = (self.view.as_ref()?, self.page.as_ref()?);
        let n = v.boxes.iter().rev().find(|b| self.under(b.1, b.2, px, py) && p.dom.tag(b.0) == Some("video"))?.0;
        // The page has something of its own on top, such as its own play button.
        if self.live.is_some() && self.node_at(x, y).is_some_and(|m| m != n) {
            return None;
        }
        if !layout::plays(&p.dom, n) {
            return None;
        }
        Some(layout::film(&p.dom, n).map(|f| url::join(&p.base, &f)).or_else(|| p.videos.first().cloned()).unwrap_or_default())
    }

    /// Open the player on a film from this page.
    fn watch(&mut self, film: String) {
        if film.is_empty() {
            return self.say("This page feeds its video through scripts in a way pwb can't play yet. Right-click for your other browser.".into());
        }
        let (page, title) = self.page.as_ref().map_or(Default::default(), |p| (p.url.clone(), p.title.clone()));
        let title = private::title(&film).unwrap_or(title);
        self.play = Some((film, page, title));
        unsafe { PostMessageW(self.hwnd, MSG_PLAY, 0, 0) };
    }

    /// Go to a film's place on its page.
    fn show_film(&mut self, page: &str, film: &str) {
        let to = format!("film:{film}");
        if url::without_fragment(&self.here()) == url::without_fragment(page) {
            self.jump(&to);
            self.redraw();
        } else {
            self.open(page);
        }
        self.goto = Some(to);
    }

    fn take_from(&mut self, list: Vec<String>, page: String, title: String) {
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
        if self.full.is_some() || private::on() || self.size.0 < self.px(500.0) {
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
            let f = raster::fitted(body, p.w, p.h, layout::Fit::Contain, (0.5, 0.5), (0.0, 0.0), 1.0);
            let (w, h) = ((f.2 - f.0).max(1) as usize, (f.3 - f.1).max(1) as usize);
            c.picture(&raster::scale(p, w, h), f.0, f.1, f, all, 0.0, &layout::PLAIN);
        }
        unsafe { GdiFlush() };
        let clip = RECT { left: d.0, top: d.1, right: d.2, bottom: d.3 };
        let bold = Font { family: "Segoe UI".into(), size10: 130, weight: 600, italic: false, space10: 0 };
        let small = Font { family: "Segoe UI".into(), size10: 120, weight: 400, italic: false, space10: 0 };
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

    /// The video pages this page lists.
    fn listed(&self) -> Vec<(String, String)> {
        self.page.as_ref().map_or(vec![], |p| crate::site::video_pages(&p.dom, &p.base))
    }

    /// Give the page the whole screen, or put the window back as it was.
    fn fill_screen(&mut self, on: bool) {
        if on == self.full.is_some() {
            return;
        }
        let h = self.hwnd as usize;
        unsafe {
            ShowWindow(self.edit, if on { 0 } else { 5 });
            let (style, r) = if let Some((style, r)) = self.full.take() {
                (style, r)
            } else {
                let mut r = RECT::default();
                GetWindowRect(self.hwnd, &mut r);
                let style = GetWindowLongPtrW(self.hwnd, -16);
                self.full = Some((style, r));
                let mut m = [40u32, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                GetMonitorInfoW(MonitorFromWindow(self.hwnd, 2), m.as_mut_ptr());
                let m = m.map(|v| v as i32);
                (style & !0x00CF_0000, RECT { left: m[1], top: m[2], right: m[3], bottom: m[4] })
            };
            // Resizing comes back to this very object, so it waits for this turn to end.
            FILL.with(|f| f.set(Some((style, r))));
            PostMessageW(h as H, MSG_FILL, 0, 0);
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
            8 => {
                if let Some(l) = link {
                    self.follow(&l, true)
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
            11 => self.look_for(true),
            12 => {
                let list = self.listed();
                let n = private::later_all(&list);
                self.say(match (n, list.len() - n) {
                    (0, _) => "All of these are in line or saved already.".into(),
                    (n, 0) => format!("{n} videos in line. They'll come one at a time while private mode is on."),
                    (n, old) => format!("{n} more videos in line; {old} were there already."),
                });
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
            9 => {
                let on = live::flip(&from);
                self.remember();
                self.start();
                self.say(if on { "Scripts are on for this site." } else { "Scripts are off for this site." }.into());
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
            2000.. => {
                if let Some(v) = self.page.as_ref().and_then(|p| p.videos.get(n - 2000).cloned()) {
                    self.watch(v);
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

    // ---- tabs

    /// Put the front tab's page back in its place in the row.
    fn park(&mut self) {
        let t = Tab {
            ticket: self.ticket,
            loading: std::mem::take(&mut self.loading),
            left: std::mem::take(&mut self.left),
            page: self.page.take(),
            styles: self.styles.take(),
            view: self.view.take(),
            live: self.live.take(),
            pictures: std::mem::take(&mut self.pictures),
            scaled: std::mem::take(&mut self.scaled),
            history: std::mem::take(&mut self.history),
            at: std::mem::take(&mut self.at),
            scroll: std::mem::take(&mut self.scroll),
            goto: self.goto.take(),
        };
        self.tabs[self.front] = t;
        self.ticket = 0;
    }

    fn unpark(&mut self, i: usize) {
        self.front = i.min(self.tabs.len() - 1);
        let t = std::mem::take(&mut self.tabs[self.front]);
        (self.ticket, self.loading, self.left, self.page, self.styles, self.view, self.live) = (t.ticket, t.loading, t.left, t.page, t.styles, t.view, t.live);
        (self.pictures, self.scaled, self.history, self.at, self.scroll, self.goto) = (t.pictures, t.scaled, t.history, t.at, t.scroll, t.goto);
    }

    /// After another tab has come to the front.
    fn refresh_front(&mut self) {
        (self.link, self.press, self.lift, self.reading) = (None, None, None, (0, 0));
        // The window may have changed size since it was last seen; styles are kept if it hasn't.
        self.relayout();
        self.show_address();
        self.show_title();
        self.label_look();
        self.redraw();
    }

    fn show_title(&self) {
        let t = match &self.page {
            Some(p) if p.url != "about:home" && !private::on() => format!("{} - pwb", p.title),
            _ => "pwb".into(),
        };
        unsafe { SetWindowTextW(self.hwnd, wide(&t).as_ptr()) };
    }

    fn to_tab(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.front {
            self.stop_typing();
            self.live_shown(false);
            self.remember();
            self.park();
            self.unpark(i);
            self.live_shown(true);
            self.refresh_front();
        }
    }

    /// Open an address in a tab of its own, in front or behind.
    fn new_tab(&mut self, address: &str, behind: bool) {
        self.stop_typing();
        self.remember();
        let from = self.front;
        self.live_shown(behind);
        self.park();
        self.tabs.insert(from + 1, Tab::default());
        self.unpark(from + 1);
        self.open(address);
        if behind {
            self.park();
            self.unpark(from);
        }
        self.refresh_front();
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.stop_typing();
        self.remember();
        let front = self.front;
        self.park();
        let gone = self.tabs.remove(i);
        if let Some(e) = gone.history.get(gone.at).filter(|e| e.url != "about:home" && !private::on()) {
            self.shut.push(e.url.clone());
        }
        let none = self.tabs.is_empty();
        if none {
            self.tabs.push(Tab::default());
        }
        self.unpark(if i < front || front >= self.tabs.len() { front.saturating_sub(1) } else { front });
        self.live_shown(true);
        if none {
            self.open(if private::on() { "about:private" } else { "about:home" });
        }
        self.refresh_front();
    }

    fn tab_name(&self, i: usize) -> String {
        let (p, h, at, busy) = if i == self.front { (&self.page, &self.history, self.at, self.loading) } else { (&self.tabs[i].page, &self.tabs[i].history, self.tabs[i].at, self.tabs[i].loading) };
        match (p, h.get(at)) {
            (_, Some(e)) if busy => url::split(&e.url).map_or("Loading".into(), |x| x.1.trim_start_matches("www.").to_string()),
            (Some(p), _) if p.url == "about:home" => "New tab".into(),
            (Some(p), _) => p.title.clone(),
            _ => "New tab".into(),
        }
    }

    fn tab_box(&self, i: usize) -> Px {
        let (x0, room) = (self.px(8.0), self.size.0 - self.px(56.0));
        let w = (room / self.tabs.len() as i32).min(self.px(220.0)).max(self.px(36.0));
        let x = x0 + w * i as i32;
        Px(x, self.px(5.0), x + w - self.px(4.0), self.px(TABS))
    }

    fn paint_tabs(&self, c: &mut Canvas, dc: H, gdi: &mut Gdi) {
        let all = Px(0, 0, self.size.0, self.size.1);
        let words = Font { family: "Segoe UI".into(), size10: 125, weight: 400, italic: false, space10: 0 };
        let glyph = Font { family: "Segoe Fluent Icons, Segoe MDL2 Assets".into(), size10: 90, weight: 400, italic: false, space10: 0 };
        for i in 0..self.tabs.len() {
            let b = self.tab_box(i);
            let on = i == self.front;
            if on || matches!(self.hot, Hot::Tab(h) | Hot::Shut(h) if h == i) {
                c.fill(b, all, if on { FIELD } else { Rgba(255, 255, 255, 14) }, self.dpi * 6.0);
            }
            let x = self.shut_box(i);
            if self.hot == Hot::Shut(i) {
                c.fill(x, all, Rgba(255, 255, 255, 30), self.dpi * 4.0);
            }
            unsafe { GdiFlush() };
            let room = RECT { left: b.0 + self.px(10.0), top: b.1, right: x.0 - self.px(2.0), bottom: b.3 };
            let color = if on { Rgba(240, 230, 214, 255) } else { Rgba(158, 145, 126, 255) };
            gdi.draw(dc, memory::cut(&self.tab_name(i), 60), &words, color, room.left, b.1 + self.px(6.0), room);
            if on || self.px(80.0) < b.2 - b.0 {
                gdi.draw(dc, "\u{E711}", &glyph, color, x.0 + self.px(4.5), x.1 + self.px(4.5), RECT { left: x.0, top: x.1, right: x.2, bottom: x.3 });
            }
        }
        let n = self.plus_box();
        if self.hot == Hot::NewTab {
            c.fill(n, all, Rgba(255, 255, 255, 26), self.dpi * 6.0);
        }
        unsafe { GdiFlush() };
        let plus = Font { size10: 120, ..glyph };
        gdi.draw(dc, "\u{E710}", &plus, Rgba(217, 179, 106, 255), n.0 + self.px(8.0), n.1 + self.px(8.0), RECT { left: n.0, top: n.1, right: n.2, bottom: n.3 });
        unsafe { GdiFlush() };
    }

    fn shut_box(&self, i: usize) -> Px {
        let b = self.tab_box(i);
        let (s, y) = (self.px(18.0), b.1 + self.px(6.0));
        Px(b.2 - s - self.px(6.0), y, b.2 - self.px(6.0), y + s)
    }

    fn plus_box(&self) -> Px {
        let b = self.tab_box(self.tabs.len() - 1);
        Px(b.2 + self.px(4.0), b.1 + self.px(1.0), b.2 + self.px(32.0), b.1 + self.px(29.0))
    }

    // ---- forms

    /// Is this place on the page (scroll counted in) on that box?
    fn under(&self, r: Rect, fixed: bool, x: f32, y: f32) -> bool {
        if fixed { r.contains(x - self.scroll.0, y - self.scroll.1) } else { r.contains(x, y) }
    }

    fn control_at(&self, x: i32, y: i32) -> Option<usize> {
        if y < self.top() || x >= self.size.0 - self.px(12.0) || self.in_dock(x, y) {
            return None;
        }
        let s = self.scale();
        let (px, py) = (x as f32 / s + self.scroll.0, (y - self.top()) as f32 / s + self.scroll.1);
        let (v, p) = (self.view.as_ref()?, self.page.as_ref()?);
        let n = v.controls.iter().rev().find(|c| self.under(c.1, c.2, px, py))?.0;
        // A disabled control does nothing, and neither does the page behind it.
        (!form::off(&p.dom, n)).then_some(n)
    }

    /// A control was clicked.
    fn press_control(&mut self, n: usize) {
        let Some(p) = &mut self.page else { return };
        let d = &mut p.dom;
        if d.tag(n) == Some("label") {
            if let Some(to) = form::labelled(d, n).filter(|&t| t != n && d.tag(t) != Some("label") && !form::off(d, t)) {
                self.press_control(to);
            }
            return;
        }
        if d.tag(n) == Some("summary") {
            if let Some(up) = d.nodes[n].parent.filter(|&u| d.tag(u) == Some("details")) {
                let open = d.attr(up, "open").is_some();
                form::set_attr(d, up, "open", (!open).then_some(""));
                self.restyle_page();
            }
            return;
        }
        if form::typed(d, n) {
            // The box is a window of its own: made from the message loop.
            unsafe { PostMessageW(self.hwnd, MSG_TYPE, n, 0) };
            return;
        }
        match form::kind(d, n).as_str() {
            "checkbox" | "radio" => {
                form::tick(d, n);
                self.restyle_page();
            }
            "select" => unsafe {
                PostMessageW(self.hwnd, MSG_CHOOSE, n, 0);
            },
            "submit" | "image" => match form::owner(d, n) {
                Some(f) => self.send_form(f, Some(n)),
                None => self.say(OFF.into()),
            },
            "reset" => {
                self.remember();
                self.start();
            }
            "file" => self.say("Attaching files isn't built yet.".into()),
            _ => self.say(OFF.into()),
        }
    }

    fn restyle_page(&mut self) {
        self.styles = None;
        self.relayout();
        self.redraw();
    }

    fn send_form(&mut self, f: usize, by: Option<usize>) {
        let Some(p) = &self.page else { return };
        let skip = by.map_or(false, |b| p.dom.attr(b, "formnovalidate").is_some());
        if let Some(m) = form::missing(&p.dom, f).filter(|_| !skip) {
            if form::typed(&p.dom, m) {
                unsafe { PostMessageW(self.hwnd, MSG_TYPE, m, 0) };
            }
            return self.say("Fill in the empty box first.".into());
        }
        let secret = p.url.starts_with("http:") && p.dom.find_tag("input").iter().any(|&n| form::kind(&p.dom, n) == "password" && form::owner(&p.dom, n) == Some(f));
        let Some(s) = form::send(&p.dom, f, by, &p.base, &p.url) else {
            return self.say(OFF.into());
        };
        // Away from the open web a password on plain http is one his VPN already covers.
        if secret && !["127.", "10.", "100.", "192.168.", "localhost"].iter().any(|a| crate::jar::host(&p.url).starts_with(a)) && !crate::jar::host(&p.url).ends_with(".vpn") {
            return self.say("This page isn't secure, so I didn't send your password.".into());
        }
        let from = p.url.clone();
        self.form = s.body.map(|(k, b)| (k, b, from));
        self.open(&s.url);
    }

    /// Where a control is in the window.
    fn control_box(&self, n: usize) -> Option<Px> {
        let (_, r, fixed) = *self.view.as_ref()?.controls.iter().find(|c| c.0 == n)?;
        let s = self.scale();
        let by = if fixed { (0.0, 0.0) } else { self.scroll };
        let (x, y) = (((r.x - by.0) * s) as i32, ((r.y - by.1) * s) as i32 + self.top());
        Some(Px(x, y, x + (r.w * s) as i32, y + (r.h * s) as i32))
    }

    /// Put away the typing box, keeping what was typed.
    fn stop_typing(&mut self) {
        let Some((n, h)) = self.typing.take() else { return };
        let t = unsafe { words_in(h) };
        if let Some(p) = &mut self.page {
            if form::value(&p.dom, n) != t {
                form::set_attr(&mut p.dom, n, "value", Some(&t));
                if !self.tell_page("input", n, Some(t), 0) {
                    self.restyle_page();
                }
            }
        }
        self.tell_page("blur", n, None, 0);
        // Closed later: this may be running inside one of its own messages.
        unsafe { PostMessageW(h, 0x0010, 0, 0) };
    }

    /// The next box to type in after this one, or before it.
    fn next_box(&self, n: usize, back: bool) -> Option<usize> {
        let (v, p) = (self.view.as_ref()?, self.page.as_ref()?);
        let mut all: Vec<usize> = v.controls.iter().map(|c| c.0).filter(|&c| form::typed(&p.dom, c) && !form::off(&p.dom, c)).collect();
        all.sort();
        all.dedup();
        let i = all.iter().position(|&c| c == n)?;
        if back { i.checked_sub(1).map(|i| all[i]) } else { all.get(i + 1).copied() }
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
                self.same_page(&address);
                self.jump(&name);
                self.show_address();
                return self.redraw();
            }
        }
        self.stop_typing();
        self.remember();
        self.push(&address);
        self.start();
    }

    fn push(&mut self, address: &str) {
        if !self.history.is_empty() {
            self.history.truncate(self.at + 1);
            self.at += 1;
        }
        self.history.push(Entry { url: address.to_string(), scroll: 0.0, live: 0 });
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
        self.stop_typing();
        self.remember();
        self.at = to as usize;
        let e = self.history[self.at].clone();
        if self.live.as_ref().is_some_and(|l| l.id == e.live) {
            if let Some(p) = &mut self.page {
                p.url = e.url.clone();
            }
            self.same_page(&e.url);
            self.scroll.1 = e.scroll;
            self.clamp();
            self.show_address();
            return self.redraw();
        }
        self.start();
    }

    fn start(&mut self) {
        let Some(e) = self.history.get(self.at) else { return };
        let address = e.url.clone();
        self.tickets += 1;
        self.ticket = self.tickets;
        let form = self.form.take();
        self.loading = true;
        self.left = 0;
        self.link = None;
        self.goto = address.split_once('#').map(|(_, f)| url::decode(f)).filter(|f| !f.is_empty());
        let (tx, id, hwnd) = (self.tx.clone(), self.ticket, self.hwnd as usize);
        let spawned = std::thread::Builder::new().stack_size(STACK).spawn(move || {
            let shown = address.clone();
            let page = std::panic::catch_unwind(move || load::load(&address, form)).unwrap_or_else(|_| load::problem(&shown, "This page didn't load", "The browser tripped over something in this page. That's a bug in the browser, not the site."));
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
            // Something for a tab behind: bring it forward for a moment, then put it back.
            let id = match &n {
                News::Page(id, _) | News::Picture(id, ..) | News::Fonts(id) => *id,
                _ => self.ticket,
            };
            let live = if let News::Live(id, _) = &n { Some(*id) } else { None };
            let behind = match live {
                Some(l) if self.live.as_ref().is_some_and(|x| x.id == l) => None,
                // From a page that's gone, or a tab set aside.
                Some(l) => match self.tabs.iter().position(|t| t.live.as_ref().is_some_and(|x| x.id == l)) {
                    None => continue,
                    i => i,
                },
                None if id == self.ticket => None,
                None => self.tabs.iter().position(|t| t.ticket == id && id != 0),
            };
            if let Some(i) = behind {
                let front = self.front;
                self.park();
                self.unpark(i);
                self.hear(n, true);
                self.park();
                self.unpark(front);
                continue;
            }
            self.hear(n, false);
        }
        if !self.loading && self.left == 0 && self.snap.is_some() && self.live.as_mut().map_or(true, |l| l.ready && !std::mem::replace(&mut l.timed, true)) {
            unsafe { SetTimer(self.hwnd, TIMER_SNAP, 900, null()) };
        }
        self.redraw();
    }

    fn hear(&mut self, n: News, behind: bool) {
        {
            match n {
                News::Page(id, p) if id == self.ticket => {
                    let frag = self.history[self.at].url.split_once('#').map(|x| x.1.to_string());
                    // Follow redirects in the address bar and the history.
                    self.history[self.at].url = match frag {
                        Some(f) if !p.url.contains('#') => format!("{}#{f}", p.url),
                        _ => p.url.clone(),
                    };
                    self.loading = false;
                    if !behind {
                        self.reading = (0, 0);
                    }
                    self.pictures.clear();
                    self.scaled.clear();
                    self.styles = None;
                    if private::on() && p.url.starts_with("http") {
                        private::visit(url::without_fragment(&p.url), &p.title, 0);
                    }
                    self.page = Some(p);
                    let scripts = self.scripted();
                    if let Some(p) = self.page.as_mut().filter(|_| scripts) {
                        // Written for browsers that don't run scripts.
                        for n in p.dom.find_tag("noscript") {
                            p.dom.nodes[n].children.clear();
                        }
                    }
                    self.scroll = (0.0, self.history[self.at].scroll);
                    self.relayout();
                    if let Some(g) = self.goto.take() {
                        if self.scroll.1 == 0.0 {
                            self.jump(&g);
                            self.goto = Some(g);
                        }
                    }
                    self.fetch_fonts();
                    // A running page fetches its own pictures.
                    self.enliven();
                    // A page that never settles is pictured anyway.
                    if self.snap.is_some() && self.live.is_some() {
                        unsafe { SetTimer(self.hwnd, TIMER_SNAP, 8000, null()) };
                    }
                    if self.live.is_none() {
                        self.fetch_pictures();
                    }
                    if behind {
                        self.live_shown(false);
                        return;
                    }
                    self.show_address();
                    self.show_title();
                    self.label_look();
                    // A page with one job, such as a sign-in, starts with its box ready.
                    if self.snap.is_none() {
                        let first = self.page.as_ref().and_then(|p| (0..p.dom.nodes.len()).find(|&n| p.dom.attr(n, "autofocus").is_some() && form::typed(&p.dom, n)));
                        if let Some(n) = first {
                            unsafe { PostMessageW(self.hwnd, MSG_TYPE, n, 0) };
                        }
                    }
                    // The owner's own sites open with Inspect showing.
                    if !self.inspected && !private::on() && self.is_mine() {
                        self.inspected = true;
                        unsafe { PostMessageW(self.hwnd, MSG_INSPECT, 1, 0) };
                    }
                }
                News::Live(_, t) => self.live_news(t, behind),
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
                News::Fonts(id) if id == self.ticket => {
                    if !behind {
                        self.relayout();
                        self.redraw();
                    }
                    self.live_fonts();
                }
                News::Picture(id, src, pic) if id == self.ticket => {
                    self.left = self.left.saturating_sub(1);
                    if let Some(p) = pic {
                        self.pictures.insert(src, Arc::new(p));
                        // Pictures arrive in bursts: settle the page a few times a second, not once per picture. A tab
                        // behind settles when it comes forward.
                        if !behind {
                            unsafe { SetTimer(self.hwnd, TIMER_RELAYOUT, 150, null()) };
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn fetch_fonts(&self) {
        let Some(p) = self.page.as_ref().filter(|p| p.css.contains("@font-face")) else { return };
        let (tx, id, hwnd) = (self.tx.clone(), self.ticket, self.hwnd as usize);
        let (page, base, css) = (p.url.clone(), p.base.clone(), p.css.clone());
        std::thread::spawn(move || {
            if text::bring(&page, &base, &css) && tx.send(News::Fonts(id)).is_ok() {
                unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) };
            }
        });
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
                let film = src.strip_prefix("film:").map(|f| url::join(&base, f));
                let full = url::join(&base, &src);
                let pic = if let Some(f) = film { frames::still(&f, &from, 0.0, 1080) } else { net::fetch(&full, Some(&from)).ok().filter(|r| r.status < 400).and_then(|r| net::decode_image(&r.body)) };
                if tx.send(News::Picture(id, src, pic)).is_err() {
                    return;
                }
                unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) };
            });
        }
    }

    /// Work out styles (when the width changed) and positions for the page.
    fn relayout(&mut self) {
        self.rescale();
        let Some(p) = &self.page else { return };
        let (vp, scale) = (self.viewport(), self.scale());
        let key = vp.width.round() as u32;
        let ready = self.styles.take().filter(|s| s.0 == key);
        let sizes: Arc<HashMap<String, (f32, f32)>> = Arc::new(self.pictures.iter().map(|(k, b)| (k.clone(), (b.w as f32, b.h as f32))).collect());
        let site = text::site(&p.url);
        let done = std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(STACK)
                .spawn_scoped(s, || {
                    let st = ready.map(|r| r.1).unwrap_or_else(|| Arc::new(style::compute(&p.dom, &p.css, vp)));
                    let v = layout::layout(&p.dom, &st, vp, &mut Gdi::on(&site, scale, sizes));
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
        self.gdi = Some(Gdi::on(&site, scale, Arc::default()));
        self.moved_on = true;
        self.clamp();
    }

    fn jump(&mut self, name: &str) {
        if let Some(f) = name.strip_prefix("film:") {
            let bare = |u: &str| u.split(['?', '#']).next().unwrap_or("").to_string();
            let (Some(v), Some(p)) = (&self.view, &self.page) else { return };
            let films: Vec<_> = v.boxes.iter().filter(|b| p.dom.tag(b.0) == Some("video")).collect();
            // The very one; or, where scripts name the film, the first there is.
            let one = films.iter().find(|b| layout::film(&p.dom, b.0).is_some_and(|s| bare(&url::join(&p.base, &s)) == bare(f))).or(films.first());
            if let Some(y) = one.map(|b| b.1.y) {
                self.scroll.1 = (y - 40.0).max(0.0);
            }
            return self.clamp();
        }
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
        self.stop_typing();
        self.scroll.0 += dx;
        self.scroll.1 += dy;
        // The user took over: later pictures no longer pull the page back to the link's target.
        self.goto = None;
        self.crawl_hold();
        self.clamp();
        self.redraw();
    }

    fn set_zoom(&mut self, z: f32) {
        self.stop_typing();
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
            Hot::Crawl => right(368.0, 58.0),
            Hot::Save => right(432.0, 58.0),
            Hot::Video => right(304.0, 62.0),
            Hot::Map => right(236.0, 58.0),
            Hot::Claude => right(172.0, 74.0),
            Hot::Inspect => right(92.0, 80.0),
            _ => (self.px(122.0), s),
        };
        let y = self.px(TABS) + (self.px(BAR) - s) / 2;
        Px(x, y, x + w, y + s)
    }

    fn field(&self) -> Px {
        let y = self.px(7.0);
        Px(self.px(168.0), self.px(TABS) + y, (self.size.0 - self.px(442.0)).max(self.px(220.0)), self.top() - y)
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
        r.right -= crawl::place(r.right, r.bottom, self.dpi);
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
            SendMessageW(self.seek, 0x30, self.edit_font as usize, 1);
            let b = self.seek_bar();
            SetWindowPos(self.seek, null_mut(), b.0 + self.px(14.0), (b.1 + b.3 - self.px(21.0)) / 2, self.px(190.0), self.px(21.0), 0x14);
            let h = self.px(21.0);
            SetWindowPos(self.edit, null_mut(), f.0 + self.px(14.0), (f.1 + f.3 - h) / 2, (f.2 - f.0 - self.px(28.0)).max(10), h, 0x14);
        }
        if changed {
            self.stop_typing();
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
        let clock = std::time::Instant::now();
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
            // While only the spider moves, the page under it is put back instead of drawn again.
            let light = self.light.replace(false);
            if let Some(k) = self.crawl.as_ref().filter(|k| light && k.under.len() == px.len() && k.under_at == self.scroll) {
                px.copy_from_slice(&k.under);
                self.crawl_paint(px, w, h);
                BitBlt(target, 0, 0, w, h, dc, 0, 0, 0x00CC_0020);
                return;
            }
            let mut c = Canvas { w, h, px };
            self.paint_page(&mut c, dc);
            GdiFlush();
            self.paint_hits(&mut c);
            self.paint_bar(&mut c, dc);
            GdiFlush();
            if let Some(k) = &mut self.crawl {
                let px = std::slice::from_raw_parts_mut(bits, w as usize * h as usize);
                k.under.clear();
                k.under.extend_from_slice(px);
                k.under_at = self.scroll;
                self.crawl_paint(px, w, h);
            }
            BitBlt(target, 0, 0, w, h, dc, 0, 0, 0x00CC_0020);
            self.after_paint(clock.elapsed().as_millis() as u32);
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
        let place = |r: Rect, fixed: bool| {
            let (ox, oy) = if fixed { (0.0, area.1 as f32) } else { (ox, oy) };
            Px::from(Rect::new(r.x * s + ox, r.y * s + oy, r.w * s, r.h * s))
        };
        let Some(gdi) = &mut self.gdi else { return };
        for Item { r, fixed, clip, paint } in &v.items {
            let at = |r: Rect| place(r, *fixed);
            let b = at(*r);
            let clip = clip.map_or(area, |k| at(k).and(area));
            if b.and(clip).empty() && !matches!(paint, Paint::Text { .. }) || clip.empty() || b.3 < area.1 || b.1 > h {
                continue;
            }
            match paint {
                Paint::Rect { color, radius } => c.fill(b, clip, *color, radius * s),
                Paint::Gradient { from, to, across, radius } => c.gradient(b, clip, *from, *to, *across, radius * s),
                Paint::Border { width, color, radius } => c.border(b, clip, width.map(|v| v * s), *color, radius * s),
                Paint::Image { src, fit, radius, lay } => {
                    let Some(pic) = self.pictures.get(src) else { continue };
                    let f = raster::fitted(b, pic.w, pic.h, *fit, lay.at, lay.off, s);
                    let (fw, fh) = ((f.2 - f.0) as usize, (f.3 - f.1) as usize);
                    if fw == 0 || fh == 0 || fw * fh > 40_000_000 {
                        continue;
                    }
                    let same = (pic.w, pic.h) == (fw, fh);
                    let img = if same && lay.filter.is_none() && lay.blur == 0.0 && lay.tint.is_none() {
                        pic
                    } else {
                        let tint = lay.filter.map_or(0, |m| m.iter().flatten().fold(1u64, |h, v| (h ^ v.to_bits() as u64).wrapping_mul(0x100_0000_01b3))) ^ (lay.blur.to_bits() as u64) << 20 ^ lay.tint.map_or(0, |t| 1 << 60 | (t.0 as u64) << 24 | (t.1 as u64) << 16 | (t.2 as u64) << 8 | t.3 as u64);
                        self.scaled.entry((src.clone(), fw, fh, tint)).or_insert_with(|| {
                            let p = if let Some(a) = &pic.art { a.draw(fw, fh) } else if same { Bitmap::clone(pic) } else if src.starts_with("canvas:") { raster::stretch(pic, fw, fh) } else { raster::scale(pic, fw, fh) };
                            let p = match lay.tint { Some(t) => raster::tinted(&p, t), None => p };
                            let p = match &lay.filter { Some(m) => raster::filtered(&p, m), None => p };
                            Arc::new(if lay.blur > 0.0 { raster::blurred(&p, lay.blur * s) } else { p })
                        })
                    };
                    let layout::Fit::Size(_, _, rx, ry) = *fit else {
                        c.picture(img, f.0, f.1, if *fit == layout::Fit::Contain { f } else { b }, clip, radius * s, lay);
                        continue;
                    };
                    // Again and again: small ones are first joined into a larger piece, so there are few to draw.
                    let few = |yes: bool, n: usize| if yes { 256usize.div_ceil(n).max(1) } else { 1 };
                    let (nx, ny) = (few(rx, fw), few(ry, fh));
                    let img = if (nx, ny) == (1, 1) { img.clone() } else {
                        let img = img.clone();
                        self.scaled.entry((format!("tiles:{src}"), fw, fh, (nx * 1000 + ny) as u64)).or_insert_with(|| Arc::new(raster::tiled(&img, nx, ny))).clone()
                    };
                    let (iw, ih) = (img.w as i32, img.h as i32);
                    let see = b.and(clip);
                    // The first copy that reaches into view.
                    let first = |at: i32, step: i32, edge: i32, yes: bool| if yes { at + (edge - at).div_euclid(step) * step } else { at };
                    let mut y = first(f.1, ih, see.1, ry);
                    while y < see.3 {
                        let mut x = first(f.0, iw, see.0, rx);
                        while x < see.2 {
                            c.picture(&img, x, y, b, clip, radius * s, lay);
                            if !rx { break; }
                            x += iw;
                        }
                        if !ry { break; }
                        y += ih;
                    }
                }
                Paint::Drawing { art, lay } => {
                    let (w, h) = ((b.2 - b.0) as usize, (b.3 - b.1) as usize);
                    if w == 0 || h == 0 || w * h > 16_000_000 {
                        continue;
                    }
                    // One that keeps changing would fill the memory with its old selves.
                    if self.scaled.len() > 800 {
                        self.scaled.clear();
                    }
                    let img = self.scaled.entry(("svg:".into(), w, h, art.key)).or_insert_with(|| Arc::new(art.draw(w, h)));
                    c.picture(img, b.0, b.1, b, clip, 0.0, lay);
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
        if self.full.is_some() {
            return;
        }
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
        let glyphs = Font { family: "Segoe Fluent Icons, Segoe MDL2 Assets".into(), size10: 150, weight: 400, italic: false, space10: 0 };
        self.paint_tabs(c, dc, &mut gdi);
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
        for (b, word, on) in [(Hot::Save, if private::on() { "Pin" } else { "Save" }, false), (Hot::Video, "Video", self.page.as_ref().map_or(false, |p| !p.videos.is_empty())), (Hot::Crawl, "Crawl", self.crawl.is_some()), (Hot::Map, "Map", false), (Hot::Claude, if self.driven { "Driving" } else { "Claude" }, self.driven || !panel::hwnd().is_null()), (Hot::Inspect, "Inspect", false)] {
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
            let f = Font { family: "Segoe UI".into(), size10: 130, weight: 600, italic: false, space10: 0 };
            let tw = (crate::layout::Metrics::width(&mut gdi, word, &f) * self.dpi) as i32;
            gdi.draw(dc, word, &f, if on { BG } else { BRASS }, (r.0 + r.2 - tw) / 2, r.1 + self.px(8.0), RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 });
        }
        unsafe { GdiFlush() };
        self.paint_dock(c, dc, &mut gdi);
        self.paint_seek(c, dc, &mut gdi);
        let note = match (&self.link, self.loading) {
            (Some(l), _) => l.clone(),
            (None, true) => "Loading...".into(),
            _ if !self.said.is_empty() => self.said.clone(),
            _ if self.left > 0 => format!("Loading {} pictures...", self.left),
            _ => String::new(),
        };
        if !note.is_empty() {
            let small = Font { family: "Segoe UI".into(), size10: 120, weight: 400, italic: false, space10: 0 };
            let note: String = note.chars().take(160).collect();
            let tw = (crate::layout::Metrics::width(&mut gdi, &note, &small) * self.dpi) as i32;
            let (pad, bh) = (self.px(8.0), self.px(24.0));
            let r = Px(0, h - bh, (tw + 2 * pad).min(w), h);
            unsafe { GdiFlush() };
            c.fill(r, all, Rgba(28, 25, 21, 255), 0.0);
            gdi.draw(dc, &note, &small, Rgba(220, 210, 194, 255), pad, h - bh + self.px(4.0), RECT { left: 0, top: r.1, right: r.2, bottom: h });
        }
        // How fast things are moving, at the other end.
        if !self.rate.is_empty() {
            let small = Font { family: "Segoe UI".into(), size10: 120, weight: 600, italic: false, space10: 0 };
            let tw = (crate::layout::Metrics::width(&mut gdi, &self.rate, &small) * self.dpi) as i32;
            let (pad, bh, edge) = (self.px(8.0), self.px(24.0), self.dock().map_or(w - self.px(12.0), |d| d.0 - self.px(8.0)));
            let r = Px(edge - tw - 2 * pad, h - bh, edge, h);
            unsafe { GdiFlush() };
            c.fill(r, all, Rgba(28, 25, 21, 255), 0.0);
            gdi.draw(dc, &self.rate, &small, BRASS, r.0 + pad, h - bh + self.px(4.0), RECT { left: r.0, top: r.1, right: r.2, bottom: h });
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
        let l = self.view.as_ref()?.links.iter().rev().find(|l| self.under(l.r, l.fixed, px, py))?;
        Some(url::join(&self.page.as_ref()?.base, &l.href))
    }

    fn moved(&mut self, x: i32, y: i32) {
        if let Some((from, start)) = self.drag {
            let (v, vp) = (self.view.as_ref().map_or(0.0, |v| v.height), self.viewport());
            let thumb = self.thumb().map_or(1, |t| t.3 - t.1);
            let track = ((self.size.1 - self.top() - thumb) as f32).max(1.0);
            self.scroll.1 = start + (y - from) as f32 / track * (v - vp.height);
            self.goto = None;
            self.crawl_hold();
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
        self.live_move(x, y);
        let hit = |b: Px| x >= b.0 && x < b.2 && y >= b.1 && y < b.3;
        let hot = [Hot::Back, Hot::Forward, Hot::Reload, Hot::Home, Hot::Save, Hot::Crawl, Hot::Video, Hot::Map, Hot::Claude, Hot::Inspect].into_iter().find(|b| hit(self.button(*b)));
        let hot = hot.or((0..self.tabs.len()).find(|&i| hit(self.tab_box(i))).map(|i| if hit(self.shut_box(i)) { Hot::Shut(i) } else { Hot::Tab(i) })).or(hit(self.plus_box()).then_some(Hot::NewTab));
        let hot = hot.or(self.thumb().filter(|t| hit(*t)).map(|_| Hot::Thumb)).unwrap_or(Hot::None);
        let link = self.link_at(x, y).filter(|_| !self.in_dock(x, y));
        let over = self.control_at(x, y);
        let text = over.map_or(false, |n| self.page.as_ref().map_or(false, |p| form::typed(&p.dom, n)));
        // A beam over boxes, a hand over links and buttons.
        let shape = if text { 32513 } else if link.is_some() || over.is_some() || self.handy(x, y) { 32649 } else { 32512 };
        unsafe { SetCursor(LoadCursorW(null_mut(), shape as *const u16)) };
        if hot != self.hot || link != self.link {
            self.hot = hot;
            self.link = link;
            self.redraw();
        }
        unsafe { TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: 2, hwndTrack: self.hwnd, dwHoverTime: 0 }) };
    }

    fn down(&mut self, x: i32, y: i32) {
        let on = |b: Px| x >= b.0 && x < b.2 && y >= b.1 && y < b.3;
        if self.seeking && on(self.seek_bar()) {
            (self.film, self.lift, self.press, self.held) = (None, None, None, None);
            match (0..3).find(|&i| on(self.seek_button(i))) {
                Some(2) => self.look_for(false),
                Some(i) => self.next_hit(if i == 0 { -1 } else { 1 }),
                None => {}
            }
            if self.seeking {
                unsafe { SetFocus(self.seek) };
            }
            return;
        }
        self.moved(x, y);
        match self.hot {
            Hot::Tab(i) => self.to_tab(i),
            Hot::Shut(i) => self.close_tab(i),
            Hot::NewTab => {
                self.fresh_tab();
            }
            Hot::Back => self.step(-1),
            Hot::Forward => self.step(1),
            Hot::Reload if self.loading => {
                // Stop: whatever still arrives belongs to an old ticket.
                self.tickets += 1;
                self.ticket = self.tickets;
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
            Hot::Crawl => unsafe {
                PostMessageW(self.hwnd, MSG_CRAWL, 0, 0);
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
                self.film = self.film_at(x, y);
                self.lift = self.image_at(x, y).map(|i| (i, x, y, false));
                if x >= self.size.0 - self.px(12.0) && y > self.top() {
                    let page = self.viewport().height * 0.9;
                    let up = self.thumb().map_or(false, |t| y < t.1);
                    return self.scroll_by(0.0, if up { -page } else { page });
                }
                if self.live_down(x, y) {
                    return;
                }
                self.press = self.link_at(x, y);
                self.held = self.control_at(x, y);
            }
        }
    }

    fn fresh_tab(&mut self) {
        self.new_tab(if private::on() { "about:private" } else { "about:home" }, false);
        unsafe { PostMessageW(self.hwnd, MSG_READY + 1, 0, 0) };
    }

    /// Follow a link the page offered, if it leads somewhere a page may send him.
    fn follow(&mut self, l: &str, new: bool) {
        let from_web = self.page.as_ref().map_or(false, |p| p.url.starts_with("http"));
        if !from_web && private::on() && l.starts_with(&locker::address("")) {
            return self.watch(l.to_string());
        }
        if !from_web && l == "about:private?sign=in" {
            unsafe { PostMessageW(self.hwnd, MSG_ASK, 0, 0) };
            return;
        }
        if from_web && ["file:", "about:"].iter().any(|s| l.to_ascii_lowercase().starts_with(s)) {
            return;
        }
        if new {
            self.new_tab(l, true);
        } else {
            self.open(l);
        }
    }

    fn up(&mut self, x: i32, y: i32) {
        if self.drag.take().is_some() {
            unsafe { ReleaseCapture() };
            return self.redraw();
        }
        if let Some((src, _, _, true)) = self.lift.take() {
            unsafe { ReleaseCapture() };
            self.live_drop();
            if self.in_dock(x, y) {
                self.relieve(src);
            }
            return self.redraw();
        }
        // The page hears about the press as well.
        if let Some(f) = self.film.take().filter(|f| self.film_at(x, y).as_ref() == Some(f)) {
            self.watch(f);
        }
        if self.live_up(x, y) {
            return;
        }
        let link = self.link_at(x, y);
        let held = self.held.take();
        if let Some(n) = held.filter(|n| self.control_at(x, y) == Some(*n)) {
            return self.press_control(n);
        }
        if let Some(l) = self.press.take().filter(|p| link.as_ref() == Some(p)) {
            self.follow(&l, unsafe { GetKeyState(0x11) } < 0);
        }
    }

    /// Returns true when the key was used.
    fn key(&mut self, k: usize, alt: bool, again: bool) -> bool {
        let ctrl = unsafe { GetKeyState(0x11) } < 0;
        let shift = unsafe { GetKeyState(0x10) } < 0;
        match (k, ctrl, alt) {
            (0x54, true, _) if shift => {
                if let Some(u) = self.shut.pop() {
                    self.new_tab(&u, false);
                }
            }
            (0x54, true, _) => self.fresh_tab(),
            (0x57, true, _) => self.close_tab(self.front),
            (0x09, true, _) => {
                let n = self.tabs.len();
                self.to_tab((self.front + if shift { n - 1 } else { 1 }) % n);
            }
            (0x31..=0x38, true, _) => self.to_tab(k - 0x31),
            (0x39, true, _) => self.to_tab(self.tabs.len() - 1),
            (0x25, _, true) => self.step(-1),
            (0x27, _, true) => self.step(1),
            (0x46, true, _) => self.look_for(true),
            (0x72, ..) => self.next_hit(if shift { -1 } else { 1 }),
            (0x1B, ..) if self.seeking => self.look_for(false),
            (0x1B, ..) if self.full.is_some() => {
                self.fill_screen(false);
                self.tell_page("unfull", 0, None, 0);
            }
            (0x7A, ..) => self.fill_screen(self.full.is_none()),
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
            (0x4B, true, _) => unsafe {
                PostMessageW(self.hwnd, MSG_CRAWL, 0, 0);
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
            (0x1B, ..) if self.stop_script() => {}
            _ if !alt && self.live_key(k, false, again) => {}
            (_, true, _) | (_, _, true) => return false,
            _ => return self.scroll_key(k, shift),
        }
        true
    }

    fn scroll_key(&mut self, k: usize, shift: bool) -> bool {
        let page = self.viewport().height * 0.9;
        match k {
            0x26 => self.scroll_by(0.0, -60.0),
            0x28 => self.scroll_by(0.0, 60.0),
            0x25 => self.scroll_by(-60.0, 0.0),
            0x27 => self.scroll_by(60.0, 0.0),
            0x20 => self.scroll_by(0.0, if shift { -page } else { page }),
            0x21 => self.scroll_by(0.0, -page),
            0x22 => self.scroll_by(0.0, page),
            0x24 => self.scroll_by(0.0, -1e9),
            0x23 => self.scroll_by(0.0, 1e9),
            0x08 => self.step(-1),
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
            *p.add(3) = POINT { x: 860, y: 500 };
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
            with(|b| b.stop_typing());
            with(|b| b.down(x, y));
            return 0;
        }
        0x0202 => {
            let (x, y) = point(l);
            with(|b| b.up(x, y));
            return 0;
        }
        // Middle button: a link in a tab behind, or close a tab
        0x0208 => {
            let (x, y) = point(l);
            with(|b| {
                b.moved(x, y);
                match (b.hot, b.link_at(x, y)) {
                    (Hot::Tab(i) | Hot::Shut(i), _) => b.close_tab(i),
                    (Hot::None, Some(l)) => b.follow(&l, true),
                    _ => {}
                }
            });
            return 0;
        }
        MSG_TYPE => {
            type_in(h, w);
            return 0;
        }
        // The typing box: 0 lost the keyboard, 1 Enter, 2 Esc, 3 Tab, 4 Shift+Tab
        MSG_TYPED => {
            typed(h, w, l as H);
            return 0;
        }
        MSG_CHOOSE => {
            choose(h, w);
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
                    if !b.live_wheel(-d * 100.0) {
                        b.scroll_by(0.0, -d * 100.0)
                    }
                }
            });
            return 0;
        }
        0x0100 | 0x0104 => {
            if with(|b| b.key(w, m == 0x0104, l >> 30 & 1 == 1)).unwrap_or(false) {
                return 0;
            }
        }
        0x0101 => {
            with(|b| b.live_key(w, true, false));
        }
        // The words to find were changed.
        0x0111 if w >> 16 == 0x300 && with(|b| b.seek as isize == l) == Some(true) => {
            with(|b| b.search(true));
            return 0;
        }
        // Something was typed in a box over the page
        0x0111 if w >> 16 == 0x300 => {
            with(|b| {
                if let Some((n, _)) = b.typing.filter(|t| t.1 as isize == l) {
                    let t = unsafe { words_in(l as H) };
                    b.tell_page("input", n, Some(t), 0);
                }
            });
            return 0;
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
        MSG_CRAWL => {
            crawl::toggle(h);
            return 0;
        }
        // Private mode was switched
        MSG_FORGET => {
            crawl::forget(h);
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
        MSG_PLAY => {
            if let Some((f, p, t)) = with(|b| b.play.take()).flatten() {
                player::open(h, &f, &p, &t, false);
            }
            return 0;
        }
        MSG_VIDEO => {
            menu(h, true);
            return 0;
        }
        MSG_FILL => {
            if let Some((style, r)) = FILL.with(|f| f.take()) {
                SetWindowLongPtrW(h, -16, style);
                SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, 0x24);
                with(|b| b.redraw());
            }
            return 0;
        }
        MSG_ASK => {
            archive::ask(h);
            return 0;
        }
        // `pwb drive`
        0x4A => return drive::answer(h, l),
        0x0113 if w == TIMER_CRAWL => {
            with(|b| b.crawl_on());
            return 0;
        }
        0x0113 if w == TIMER_RATE => {
            with(|b| {
                let now = net::meter();
                if b.seeking && b.moved_on {
                    b.search(false);
                }
                if now != b.rate {
                    b.rate = now;
                    b.redraw();
                }
            });
            return 0;
        }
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
            } else if w == TIMER_STUCK {
                with(|b| b.stuck());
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
        // Type into every box, press Enter in the last, and picture what comes back.
        "form" => {
            let boxes = with(|b| b.page.as_ref().map(|p| (0..p.dom.nodes.len()).filter(|&n| form::typed(&p.dom, n)).collect::<Vec<_>>())).flatten().unwrap_or_default();
            for (i, n) in boxes.iter().enumerate() {
                type_in(h, *n);
                if let Some(Some((_, e))) = with(|b| b.typing) {
                    SetWindowTextW(e, wide(&format!("test {}", i + 1)).as_ptr());
                    if i + 1 == boxes.len() {
                        typed(h, 1, e);
                    }
                }
            }
            wait(3000, "")
        }
        // Click every button in view, turn the wheel, and picture what that did.
        "press" => {
            let mut done = std::collections::HashSet::new();
            let spots = with(|b| b.view.as_ref().map(|v| v.controls.iter().filter(|c| done.insert(c.0)).filter(|c| b.page.as_ref().map_or(false, |p| p.dom.tag(c.0) == Some("button"))).filter_map(|c| b.control_box(c.0)).collect::<Vec<_>>())).flatten().unwrap_or_default();
            for p in spots {
                let l = at((p.0 + p.2) / 2, (p.1 + p.3) / 2);
                for m in [0x0200, 0x0201, 0x0202] {
                    SendMessageW(h, m, 0, l);
                }
            }
            SendMessageW(h, 0x020A, (-240i32 as u32 as usize) << 16, 0);
            wait(2000, "")
        }
        // Three tabs, one opened behind, and one closed.
        "tabs" => {
            with(|b| b.new_tab("https://brasslighter.com/", true));
            with(|b| b.new_tab("https://news.ycombinator.com/", false));
            with(|b| b.fresh_tab());
            with(|b| b.close_tab(b.front));
            wait(3500, "tabs2")
        }
        "tabs2" => {
            with(|b| b.to_tab(b.tabs.len() - 1));
            wait(2500, "")
        }
        "crawl" | "follow" => {
            PostMessageW(h, MSG_CRAWL, 0, 0);
            wait(1500, if act == "follow" { "follow2" } else { "crawl2" })
        }
        "crawl2" => wait(9000, ""),
        // Press everything in the Crawl pane and say what it did.
        "pane" => {
            PostMessageW(h, MSG_CRAWL, 0, 0);
            wait(8000, "pane0")
        }
        s if s.starts_with("pane") => {
            let n: u32 = s[4..].parse().unwrap_or(99);
            match crawl::try_step(h, n) {
                Some(ms) => wait(ms, Box::leak(format!("pane{}", n + 1).into_boxed_str())),
                None => true,
            }
        }
        "follow2" => {
            with(|b| b.crawl_follow(true));
            wait(45_000, "")
        }
        "map" => {
            PostMessageW(h, MSG_MAP, 1, 0);
            wait(15000, "")
        }
        "wait" => wait(9000, ""),
        // The word is the page address's fragment.
        "find" => wait(5000, "find2"),
        "find2" => {
            with(|b| b.look_for(true));
            let word = std::env::args().find_map(|a| a.strip_prefix("find:")?.split_once('#').map(|x| url::decode(x.1))).unwrap_or_default();
            let seek = with(|b| b.seek).unwrap_or(null_mut());
            SetWindowTextW(seek, wide(&word).as_ptr());
            SendMessageW(seek, 0x0100, 0x0D, 0);
            wait(1500, "")
        }
        "thumbs" => {
            PostMessageW(h, MSG_MAP, 1, 0);
            wait(9000, "thumbs2")
        }
        "thumbs2" => {
            map::view(2);
            wait(12000, "")
        }
        _ => true,
    }
}

/// `pwb film <address> [out.bmp]`: measure a film, save a frame of it, then play it without sound and press the buttons.
pub fn try_film(address: &str, out: Option<&str>) -> i32 {
    wire::load_sites();
    println!("measured: {:?}", crate::site::measure(address, &|u, from, n| net::part(u, address, net::NO_COOKIES, from, n)));
    let still = frames::still(address, address, 0.12, 360);
    println!("still: {:?}", still.as_ref().map(|b| (b.w, b.h)));
    if let (Some(b), Some(o)) = (&still, out) {
        let _ = std::fs::write(o, bench::bmp(b));
    }
    unsafe {
        SetProcessDpiAwarenessContext(-4);
        CoInitializeEx(null(), 2);
        player::open(null_mut(), address, address, "Test", true);
        let start = std::time::Instant::now();
        let steps = [(6.0, ""), (7.0, "Seek"), (13.0, "Play"), (15.0, "Play"), (18.0, "Speed"), (22.0, "")];
        let (mut n, mut m) = (0, std::mem::zeroed::<MSG>());
        SetTimer(player::OPEN.load(SeqCst) as H, 9, 100, null());
        while n < steps.len() && GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
            let t = start.elapsed().as_secs_f64();
            if t >= steps[n].0 {
                println!("{t:.0}s: at, length, state, note: {:?}   {}", player::report(), net::meter());
                if !steps[n].1.is_empty() {
                    println!("     press {}", steps[n].1);
                    player::press(steps[n].1);
                }
                n += 1;
            }
        }
        if let Some(o) = out {
            save(player::OPEN.load(SeqCst) as H, &o.replace(".bmp", "-player.bmp"));
        }
        DestroyWindow(player::OPEN.load(SeqCst) as H);
    }
    0
}

unsafe fn words_in(h: H) -> String {
    let mut t = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
    let n = GetWindowTextW(h, t.as_mut_ptr(), t.len() as i32);
    String::from_utf16_lossy(&t[..n as usize]).replace("\r\n", "\n")
}

/// Lay a real Windows text box over the page's drawn one, so typing, pasting and dictation all work as usual.
unsafe fn type_in(main: H, n: usize) {
    with(|b| b.stop_typing());
    // Bring it into view first.
    with(|b| {
        if let Some(p) = b.control_box(n) {
            if p.1 < b.top() || p.3 > b.size.1 {
                b.scroll.1 += (p.1 - b.top() - b.size.1 / 3) as f32 / b.scale();
                b.clamp();
                b.redraw();
            }
        }
    });
    let Some(Some((p, value, many, secret, size, most))) = with(|b| {
        let p = b.control_box(n)?;
        let d = &b.page.as_ref()?.dom;
        let size = b.styles.as_ref().map_or(16.0, |s| s.1.font_px(n)) * b.scale();
        Some((p, form::value(d, n), d.tag(n) == Some("textarea"), form::kind(d, n) == "password", size, d.attr(n, "maxlength").and_then(|m| m.parse::<usize>().ok())))
    }) else {
        return;
    };
    let style = 0x5000_0000 | 0x0080 | if many { 0x0004 | 0x0040 | 0x1000 | 0x0020_0000 } else { 0 } | if secret { 0x0020 } else { 0 };
    let e = CreateWindowExW(0, wide("EDIT").as_ptr(), wide(&value.replace('\n', "\r\n")).as_ptr(), 0x0080_0000 | style, p.0, p.1, (p.2 - p.0).max(40), (p.3 - p.1).max(18), main, null_mut(), GetModuleHandleW(null()), null());
    if e.is_null() {
        return;
    }
    let mut l: LOGFONTW = std::mem::zeroed();
    l.lfHeight = -(size.round() as i32);
    l.lfWeight = 400;
    l.lfQuality = 5;
    l.lfCharSet = 1;
    for (d, c) in l.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
        *d = c;
    }
    SendMessageW(e, 0x30, CreateFontIndirectW(&l) as usize, 1);
    if secret {
        SendMessageW(e, 0xCC, 0x2022, 0);
    }
    SendMessageW(e, 0xC5, most.unwrap_or(1 << 20), 0);
    BOX.with(|b| b.set(SetWindowLongPtrW(e, -4, type_box as *const () as isize)));
    with(|b| {
        b.typing = Some((n, e));
        b.tell_page("focus", n, None, 0)
    });
    SetFocus(e);
    SendMessageW(e, 0xB1, 0, -1);
}

unsafe fn typed(main: H, what: usize, e: H) {
    let Some(Some((n, h))) = with(|b| b.typing) else { return };
    if h != e {
        return;
    }
    if what == 1 && with(|b| b.tell_page("keydown", n, None, 0x0D)).unwrap_or(false) {
        with(|b| b.tell_page("keyup", n, None, 0x0D));
        return;
    }
    if what == 2 {
        // Leave it as it was.
        with(|b| {
            b.typing = None;
            b.tell_page("keydown", n, None, 0x1B);
            b.tell_page("blur", n, None, 0)
        });
        DestroyWindow(e);
        SetFocus(main);
        return;
    }
    with(|b| b.stop_typing());
    match what {
        1 => {
            SetFocus(main);
            with(|b| {
                let to = b.page.as_ref().and_then(|p| form::owner(&p.dom, n).map(|f| (f, form::default_button(&p.dom, f))));
                if let Some((f, by)) = to {
                    b.send_form(f, by);
                }
            });
        }
        3 | 4 => match with(|b| b.next_box(n, what == 4)).flatten() {
            Some(next) => type_in(main, next),
            None => {
                SetFocus(main);
            }
        },
        _ => {}
    }
}

unsafe extern "system" fn type_box(h: H, m: u32, w: usize, l: isize) -> isize {
    let many = GetWindowLongPtrW(h, -16) & 4 != 0;
    let tell = |what: usize| {
        PostMessageW(GetParent(h), MSG_TYPED, what, h as isize);
        0
    };
    // The page hears about keys typed here too; what they do to the box is settled here.
    if matches!(m, 0x0100 | 0x0101) && !matches!(w, 0x0D | 0x1B) {
        with(|b| if let Some((n, _)) = b.typing.filter(|t| t.1 == h) { b.tell_page(if m == 0x0100 { "keydown" } else { "keyup" }, n, None, w); });
    }
    match (m, w) {
        (0x0100, 0x0D) if !many => return tell(1),
        (0x0100, 0x1B) => return tell(2),
        (0x0100, 0x09) if GetKeyState(0x11) >= 0 => return tell(if GetKeyState(0x10) < 0 { 4 } else { 3 }),
        (0x0100, 0x41) if GetKeyState(0x11) < 0 => {
            SendMessageW(h, 0xB1, 0, -1);
            return 0;
        }
        (0x0100, 0x54 | 0x57 | 0x09) if GetKeyState(0x11) < 0 => return SendMessageW(GetParent(h), m, w, l),
        (0x0102, 0x1B | 0x09 | 0x01 | 0x14 | 0x17) => return 0,
        (0x0102, 0x0D) if !many => return 0,
        (0x08, _) => {
            tell(0);
        }
        (0x020A, _) => return SendMessageW(GetParent(h), m, w, l),
        (0x02, _) => {
            DeleteObject(SendMessageW(h, 0x31, 0, 0) as H);
        }
        _ => {}
    }
    CallWindowProcW(BOX.with(|b| b.get()), h, m, w, l)
}

thread_local!(static BOX: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });

/// A drop-down's choices, as a menu under it.
unsafe fn choose(main: H, n: usize) {
    let Some(Some((at, names, now))) = with(|b| {
        let at = b.control_box(n)?;
        let d = &b.page.as_ref()?.dom;
        let o = form::options(d, n);
        let now = form::chosen(d, n);
        Some((at, o.iter().map(|&o| (d.text_content(o).split_whitespace().collect::<Vec<_>>().join(" "), form::off(d, o))).collect::<Vec<_>>(), o.iter().position(|&x| Some(x) == now)))
    }) else {
        return;
    };
    let m = CreatePopupMenu();
    for (i, (t, off)) in names.iter().enumerate().take(500) {
        // Long lists run in columns.
        let flags = if Some(i) == now { 8 } else { 0 } | if *off { 1 } else { 0 } | if i > 0 && i % 30 == 0 { 0x40 } else { 0 };
        AppendMenuW(m, flags, i + 1, wide(&t.replace('&', "&&")).as_ptr());
    }
    let mut c = POINT { x: at.0, y: at.3 };
    ClientToScreen(main, &mut c);
    let pick = TrackPopupMenu(m, 0x0100, c.x, c.y, 0, main, null());
    DestroyMenu(m);
    if pick > 0 {
        with(|b| {
            if b.tell_page("chose", n, None, pick as usize - 1) {
                return;
            }
            if let Some(p) = &mut b.page {
                if let Some(&o) = form::options(&p.dom, n).get(pick as usize - 1) {
                    form::choose(&mut p.dom, n, o);
                    b.restyle_page();
                }
            }
        });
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
    let scripts = with(|b| live::allowed(&b.here())).unwrap_or(true);
    if videos {
        for (i, v) in films.iter().take(20).enumerate() {
            add(2000 + i, &format!("Play {}", bench::tidy_name(v)));
        }
        if !films.is_empty() {
            line();
        }
        for (i, v) in films.iter().take(20).enumerate() {
            add(1000 + i, &format!("Save {}   ({})", bench::tidy_name(v), url::split(v).map_or("", |x| x.1)));
        }
        if films.len() > 1 {
            add(6, &format!("Save all {} of them", films.len()));
        }
        if !films.is_empty() {
            line();
        }
        let listed = if secret { with(|b| b.listed().len()).unwrap_or(0) } else { 0 };
        if listed > 1 {
            add(12, &format!("Watch later: all {listed} videos on this page"));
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
            let listed = with(|b| b.listed().len()).unwrap_or(0);
            if listed > 1 {
                add(12, &format!("Watch later: all {listed} videos on this page"));
            }
            if web {
                add(5, "Pin this site");
            }
        }
        add(11, "Find on this page (Ctrl+F)");
        if link || web {
            if link {
                add(8, "Open link in a new tab");
            }
            add(9, if scripts { "Turn scripts off for this site" } else { "Turn scripts on for this site" });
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
        (0x0102, 0x0D | 0x1B | 0x01 | 0x06 | 0x14 | 0x17 | 0x09) => return 0,
        (0x0100, 0x54 | 0x57 | 0x09 | 0x46 | 0x31..=0x39) if GetKeyState(0x11) < 0 => return SendMessageW(main, m, w, l),
        (0x0100, 0x74 | 0x7B | 0x71 | 0x21 | 0x22) => return SendMessageW(main, m, w, l),
        (0x0104, 0x25 | 0x27) => return SendMessageW(main, m, w, l),
        (0x020A, _) => return SendMessageW(main, m, w, l),
        _ => {}
    }
    CallWindowProcW(old, h, m, w, l)
}

/// The find box: Enter goes on, Shift+Enter back, Esc closes.
unsafe extern "system" fn seek_box(h: H, m: u32, w: usize, l: isize) -> isize {
    let main = with(|b| b.hwnd).unwrap_or(null_mut());
    match (m, w) {
        (0x0100, 0x0D | 0x72) => {
            let back = GetKeyState(0x10) < 0;
            with(|b| b.next_hit(if back { -1 } else { 1 }));
            return 0;
        }
        (0x0100, 0x1B) => {
            with(|b| b.look_for(false));
            return 0;
        }
        (0x0100, 0x41 | 0x46) if GetKeyState(0x11) < 0 => {
            SendMessageW(h, 0xB1, 0, -1);
            return 0;
        }
        // No beep for keys handled above.
        (0x0102, 0x0D | 0x1B | 0x01 | 0x06 | 0x14 | 0x17 | 0x09) => return 0,
        (0x0100, 0x54 | 0x57 | 0x09 | 0x4C | 0x31..=0x39) if GetKeyState(0x11) < 0 => return SendMessageW(main, m, w, l),
        (0x0100, 0x74 | 0x7B | 0x71 | 0x21 | 0x22) | (0x020A, _) => return SendMessageW(main, m, w, l),
        _ => {}
    }
    CallWindowProcW(SEEK.with(|o| o.get()), h, m, w, l)
}
thread_local!(static SEEK: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });

thread_local!(static OLD: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });
