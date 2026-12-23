//! The Crawl pane: the browser's memory as a brain, beside the page the spider is walking. The thinking is in
//! `crate::crawl` and `crate::brain`; this is the window around them.

use super::ffi::*;
use super::{grab, panel, private, shelf, with, wire, Browser, BG, BRASS};
use crate::brain::{self, Brain, Part, Shelf, PARTS};
use crate::color::Rgba;
use crate::crawl::{self, Did, Kind, Mark, Walk};
use crate::ink::Ink;
use crate::layout::{Font, Metrics, Rect};
use crate::memory;
use crate::raster::{Canvas, Px};
use crate::url;
use super::text::Gdi;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub static OPEN: AtomicIsize = AtomicIsize::new(0);
const WIDTH: f32 = 400.0;
/// The page keeps at least this much.
const PAGE: f32 = 620.0;

/// The spider on the page in front, kept by the browser.
pub struct Crawl {
    walk: Walk,
    /// The load the marks belong to.
    ticket: u64,
    /// What the layout looked like when the words were last found, and when.
    shape: (usize, u32, u32),
    looked: Instant,
    last: Instant,
    /// robots.txt, being fetched: (site, the paths it closes).
    robots: Arc<Mutex<Option<(String, Vec<String>)>>>,
    asked: String,
    /// Beats since the spider last had anything to do.
    rest: u32,
    /// The window as it was before the spider was drawn on it.
    pub under: Vec<u32>,
    pub under_at: (f32, f32),
}

struct Pane {
    brain: Brain,
    shelf: Arc<Mutex<Option<Shelf>>>,
    names: Vec<(String, String)>,
    /// What the spider found, newest first: (kind, words, address).
    found: Vec<(Kind, String, String)>,
    title: String,
    done: (usize, usize),
    left: usize,
    follow: bool,
    paused: bool,
    size: (i32, i32),
    dpi: f32,
    drag: Option<(i32, i32, i32)>,
    over: Option<usize>,
    hot: usize,
    /// The shelf is in, so its names can be looked for.
    ready: bool,
    last: Instant,
}

thread_local!(static P: RefCell<Option<Pane>> = const { RefCell::new(None) });
fn pane<R>(f: impl FnOnce(&mut Pane) -> R) -> Option<R> {
    P.with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.as_mut().map(f)))
}

pub fn hwnd() -> H {
    OPEN.load(SeqCst) as H
}

/// Is movement switched off in Windows' settings?
fn still() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(0x1042, 0, &mut on as *mut i32 as *mut _, 0) };
    on == 0
}

/// Open the pane and let the spider out, or put both away.
pub fn toggle(main: H) {
    unsafe {
        if !hwnd().is_null() {
            DestroyWindow(hwnd());
            with(|b| {
                b.crawl = None;
                b.resized()
            });
            SetFocus(main);
            return;
        }
        let inst = GetModuleHandleW(null());
        let class = wide("pwb-crawl");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // Tells of double clicks.
            style: 3 | 8,
            lpfnWndProc: window,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), 32512 as *const u16),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        });
        let h = CreateWindowExW(0, class.as_ptr(), wide("Crawl").as_ptr(), 0x4200_0000, 0, 0, 10, 10, main, null_mut(), inst, null());
        if h.is_null() {
            return;
        }
        let shelf: Arc<Mutex<Option<Shelf>>> = Arc::default();
        P.with(|p| *p.borrow_mut() = Some(Pane { brain: Brain::default(), shelf: shelf.clone(), names: vec![], found: vec![], title: String::new(), done: (0, 0), left: 0, follow: false, paused: false, size: (0, 0), dpi: 1.0, drag: None, over: None, hot: 0, ready: private::on(), last: Instant::now() }));
        OPEN.store(h as isize, SeqCst);
        // Private mode never looks at the shelf.
        if !private::on() {
            std::thread::spawn(move || {
                let s = brain::shelve(&memory::all(&shelf::dir()), &wire::mine);
                if let Ok(mut d) = shelf.lock() {
                    *d = Some(s);
                }
            });
        }
        // Two side panes need a wide window: the one just asked for wins.
        let mut r = RECT::default();
        GetClientRect(main, &mut r);
        let dpi = with(|b| b.dpi).unwrap_or(1.0);
        if !panel::hwnd().is_null() && (r.right as f32) < (PAGE + WIDTH * 0.7 + panel::WIDTH) * dpi {
            panel::toggle(main, false);
        }
        let mut walk = Walk::default();
        walk.still = still();
        with(|b| {
            b.crawl = Some(Crawl { walk, ticket: u64::MAX, shape: (0, 0, 0), looked: Instant::now(), last: Instant::now(), robots: Arc::default(), asked: String::new(), rest: 0, under: vec![], under_at: (0.0, 0.0) });
            b.resized()
        });
        ShowWindow(h, 5);
        SetTimer(main, super::TIMER_CRAWL, 33, null());
        SetTimer(h, 1, 50, null());
    }
}

/// Private mode was switched: nothing from one side is shown on the other.
pub fn forget(main: H) {
    if !hwnd().is_null() {
        toggle(main);
    }
}

/// Fit the pane left of whatever else is on the right. Hidden while the window is too narrow for it.
pub fn place(right: i32, height: i32, dpi: f32) -> i32 {
    let h = hwnd();
    if h.is_null() {
        return 0;
    }
    let k = |v: f32| (v * dpi).round() as i32;
    let w = (right - k(PAGE)).min(k(WIDTH));
    let w = if w < k(240.0) { 0 } else { w };
    pane(|p| (p.size, p.dpi) = ((w, height), dpi));
    unsafe { SetWindowPos(h, null_mut(), right - w, 0, w, height, 0x14) };
    w
}

// ---- the spider's side, called with the browser in hand

impl Browser {
    /// One beat, thirty times a second.
    pub(super) fn crawl_on(&mut self) {
        let Some(mut c) = self.crawl.take() else { return };
        let did = if unsafe { IsIconic(self.hwnd) } != 0 { Did::default() } else { self.crawl_beat(&mut c) };
        self.crawl = Some(c);
        if let Some(y) = did.scroll {
            self.scroll.1 = y;
            self.clamp();
            self.redraw();
        } else {
            // Only the spider moved: the picture of the page underneath still stands. At rest it settles, then costs nothing.
            let still = self.crawl.as_mut().is_some_and(|c| {
                c.rest = if (c.walk.left() == 0 || c.walk.paused) && did.marked.is_empty() { c.rest + 1 } else { 0 };
                c.rest > 60
            });
            if !still {
                self.light.set(true);
                unsafe { InvalidateRect(self.hwnd, null(), 0) };
            }
        }
        if let Some(s) = did.say {
            self.say(s);
        }
        if let Some(u) = did.go.filter(|_| self.typing.is_none()) {
            self.open(&u);
        }
    }

    fn crawl_beat(&mut self, c: &mut Crawl) -> Did {
        let dt = c.last.elapsed().as_secs_f32().min(0.08);
        c.last = Instant::now();
        let (Some(v), Some(p), false) = (&self.view, &self.page, self.loading) else { return Did::default() };
        let shape = (v.items.len(), v.width.to_bits(), v.height.to_bits());
        let new = c.ticket != self.ticket || crawl::key(&c.walk.here) != crawl::key(&p.url);
        // Hands off while something is being typed, and until the shelf's names are in.
        if self.typing.is_some() || !pane(|q| q.ready).unwrap_or(false) {
            return Did::default();
        }
        if new || (shape != c.shape && c.looked.elapsed().as_millis() > 400) {
            (c.shape, c.looked) = (shape, Instant::now());
            let mut m = Gdi::new(self.scale(), Arc::default());
            // The browser's own pages are his: nothing there is walked or remembered.
            let words = if p.url.starts_with("http") { crawl::words(v, &mut m) } else { vec![] };
            let links: Vec<(Rect, String)> = v.links.iter().filter(|l| !l.fixed && !l.href.starts_with('\u{2}')).map(|l| (l.r, url::join(&p.base, &l.href))).filter(|l| l.1.starts_with("http")).collect();
            if new {
                c.ticket = self.ticket;
                pane(|q| {
                    c.walk.sense.names.extend(std::mem::take(&mut q.names));
                });
                let ahead = c.walk.arrive(&p.url, words, &links);
                if let Some(n) = crawl::name_of(&p.title).filter(|_| p.url.starts_with("http")) {
                    c.walk.sense.names.entry(n).or_insert(p.url.clone());
                }
                arrived(&p.url, &p.title, &ahead);
            } else {
                c.walk.again(words, &links);
            }
        }
        self.crawl_robots(c);
        let vp = self.viewport();
        let did = c.walk.step(dt, (self.scroll.1, vp.height), v.height, vp.width);
        for m in &did.marked {
            marked(&c.walk.here, m);
        }
        pane(|q| {
            (q.done, q.left, q.follow, q.paused) = (c.walk.done(), c.walk.left(), c.walk.follow, c.walk.paused);
        });
        did
    }

    /// Before following links on someone else's site, read what it asks robots to leave alone.
    fn crawl_robots(&self, c: &mut Crawl) {
        if !c.walk.follow || c.walk.shut.is_some() {
            return;
        }
        if wire::mine(&c.walk.here) {
            c.walk.shut = Some(vec![]);
            return;
        }
        let Some((scheme, name, _)) = url::split(&c.walk.here) else { return };
        let base = format!("{scheme}://{name}");
        if let Some((_, shut)) = c.robots.lock().ok().and_then(|r| r.clone()).filter(|r| r.0 == base) {
            c.walk.shut = Some(shut);
        } else if c.asked != base {
            c.asked = base.clone();
            let to = c.robots.clone();
            std::thread::spawn(move || {
                let got = grab::got(&format!("{base}/robots.txt"), &base).filter(|r| r.status == 200 && !r.kind.contains("html"));
                let shut = got.map_or(vec![], |r| crate::site::closed(&String::from_utf8_lossy(&r.body)));
                if let Ok(mut r) = to.lock() {
                    *r = Some((base, shut));
                }
            });
        }
    }

    pub(super) fn crawl_hold(&mut self) {
        if let Some(c) = &mut self.crawl {
            (c.walk.hold, c.rest) = (4.0, 0);
        }
    }

    pub(super) fn crawl_follow(&mut self, on: bool) {
        let web = self.here().starts_with("http");
        if on && !web {
            return self.say("Open a site first, then press Follow the site.".into());
        }
        if let Some(c) = &mut self.crawl {
            c.walk.set_follow(on);
        }
    }

    fn crawl_pause(&mut self) {
        if let Some(c) = &mut self.crawl {
            c.walk.paused = !c.walk.paused;
        }
    }

    /// Draw the marks and the spider on the finished window.
    pub(super) fn crawl_paint(&self, px: &mut [u32], w: i32, h: i32) {
        let Some(c) = self.crawl.as_ref().filter(|c| c.ticket == self.ticket) else { return };
        let (s, top) = (self.scale(), self.top());
        let vp = self.viewport();
        let bar = self.view.as_ref().map_or(0.0, |v| crawl::bar(v, (vp.width, vp.height)));
        let mut ink = Ink::new(px, w, h).within(0, top + (bar * s) as i32, w - self.px(12.0), h);
        c.walk.draw(&mut ink, s, (-self.scroll.0 * s, top as f32 - self.scroll.1 * s), self.dpi);
    }
}

fn arrived(address: &str, title: &str, ahead: &[String]) {
    pane(|p| {
        p.title = if address.starts_with("http") { title.to_string() } else { String::new() };
        if !address.starts_with("http") {
            p.brain.here = None;
            return;
        }
        let i = p.brain.add(address, title, Part::Walked);
        let s = p.brain.site(address);
        p.brain.tie(i, s, false);
        for u in ahead.iter().take(60) {
            let n = p.brain.add(u, "", Part::Ahead);
            p.brain.tie(i, n, false);
        }
        p.brain.here = Some(i);
        p.brain.warm(i);
    });
}

fn marked(from: &str, m: &Mark) {
    pane(|p| {
        if let (Some(a), Some(b)) = (p.brain.find(from), p.brain.find(&m.to).filter(|_| !m.to.is_empty())) {
            p.brain.warm(b);
            if m.kind == Kind::Known {
                p.brain.tie(a, b, true);
            }
        }
        if m.kind != Kind::Term {
            p.found.retain(|f| f.1 != m.text);
            p.found.insert(0, (m.kind, m.text.clone(), m.to.clone()));
            p.found.truncate(60);
        }
    });
}

// ---- the pane's own window

const PAUSE: usize = 1;
const FOLLOW: usize = 2;
const SHUT: usize = 3;
const ROWS: usize = 10;

impl Pane {
    fn k(&self, v: f32) -> i32 {
        (v * self.dpi).round() as i32
    }
    fn brain_box(&self) -> Px {
        Px(0, self.k(84.0), self.size.0, (self.size.1 as f32 * 0.62) as i32)
    }
    fn button(&self, n: usize) -> Px {
        let (y, h) = (self.k(46.0), self.k(32.0));
        match n {
            PAUSE => Px(self.k(12.0), y, self.k(96.0), y + h),
            FOLLOW => Px(self.k(104.0), y, self.k(244.0), y + h),
            _ => Px(self.size.0 - self.k(42.0), self.k(6.0), self.size.0 - self.k(8.0), self.k(38.0)),
        }
    }
    fn row(&self, i: usize) -> Px {
        let y = self.brain_box().3 + self.k(66.0) + i as i32 * self.k(26.0);
        Px(self.k(12.0), y, self.size.0 - self.k(12.0), y + self.k(26.0))
    }
    /// What is under the pointer: a button, or a row from `ROWS` up.
    fn hit(&self, x: i32, y: i32) -> usize {
        let on = |b: Px| x >= b.0 && x < b.2 && y >= b.1 && y < b.3;
        [PAUSE, FOLLOW, SHUT].into_iter().find(|n| on(self.button(*n))).or((0..self.found.len()).find(|i| on(self.row(*i))).map(|i| ROWS + i)).unwrap_or(0)
    }

    fn paint(&mut self, dc: H, bits: &mut [u32], w: i32, h: i32) {
        let dt = self.last.elapsed().as_secs_f32().min(0.2);
        self.last = Instant::now();
        let dark = Rgba(15, 13, 11, 255);
        let all = Px(0, 0, w, h);
        let b = self.brain_box();
        let labels;
        {
            let mut c = Canvas { w, h, px: bits };
            c.fill(all, all, BG, 0.0);
            c.fill(b, all, dark, 0.0);
            c.fill(Px(0, 0, self.k(1.0), h), all, Rgba(58, 49, 39, 255), 0.0);
            for n in [PAUSE, FOLLOW, SHUT] {
                let r = self.button(n);
                let lit = n == FOLLOW && self.follow;
                if lit {
                    c.fill(r, all, BRASS, 6.0 * self.dpi);
                } else if n != SHUT {
                    c.border(r, all, [1.0; 4], [Rgba(110, 90, 56, 255); 4], 6.0 * self.dpi);
                }
                if self.hot == n && !lit {
                    c.fill(r, all, Rgba(217, 179, 106, 40), 6.0 * self.dpi);
                }
            }
            for (i, f) in self.found.iter().enumerate() {
                let r = self.row(i);
                if r.3 > h - self.k(6.0) {
                    break;
                }
                if self.hot == ROWS + i && !f.2.is_empty() {
                    c.fill(r, all, Rgba(255, 255, 255, 18), 4.0 * self.dpi);
                }
                let q = f.0.color();
                c.fill(Px(r.0 + self.k(6.0), r.1 + self.k(10.0), r.0 + self.k(14.0), r.1 + self.k(18.0)), all, Rgba(q.0, q.1, q.2, 255), 2.0 * self.dpi);
            }
        }
        let quiet = still();
        labels = self.brain.draw(&mut Ink::new(bits, w, h).within(b.0 + 1, b.1, b.2, b.3), dt, self.dpi, quiet, self.over);
        let mut g = Gdi::new(self.dpi, Arc::default());
        let font = |size10: u32, weight: u16| Font { family: "Segoe UI".into(), size10, weight, italic: false, space10: 0 };
        let (small, body, strong, head) = (font(115, 400), font(130, 400), font(130, 600), font(180, 600));
        let (cream, soft) = (Rgba(233, 223, 207, 255), Rgba(168, 156, 138, 255));
        let mut say = |t: &str, f: &Font, c: Rgba, x: i32, y: i32, r: Px| g.draw(dc, t, f, c, x, y, RECT { left: r.0, top: r.1, right: r.2, bottom: r.3 });
        for l in &labels {
            let tw = (Metrics::width(&mut Gdi::new(self.dpi, Arc::default()), &l.text, &small) * self.dpi) as i32;
            let (x, y) = (if l.left { l.x as i32 - tw } else { l.x as i32 }, l.y as i32 - self.k(8.0));
            // A dark edge keeps the words readable over the fibres.
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                say(&l.text, &small, dark, x + dx, y + dy, b);
            }
            say(&l.text, &small, Rgba(l.color.0, l.color.1, l.color.2, 255), x, y, b);
        }
        say("Crawl", &head, cream, self.k(12.0), self.k(10.0), all);
        for (n, t) in [(PAUSE, if self.paused { "Resume" } else { "Pause" }), (FOLLOW, if self.follow { "Stop following" } else { "Follow the site" }), (SHUT, "\u{2715}")] {
            let r = self.button(n);
            let tw = (Metrics::width(&mut Gdi::new(self.dpi, Arc::default()), t, &strong) * self.dpi) as i32;
            say(t, &strong, if n == FOLLOW && self.follow { BG } else { BRASS }, (r.0 + r.2 - tw) / 2, r.1 + self.k(6.0), r);
        }
        let note = if self.title.is_empty() { "Open a web page".to_string() } else { format!("{} of {} marked", self.done.0, self.done.1) };
        say(&note, &small, soft, self.k(254.0), self.k(54.0), all);
        // The key doubles as a count. What does not fit on its line starts another; the last sits under the brain.
        let mut key: Vec<(Part, String, i32, i32)> = Vec::new();
        let (mut x, mut row) = (self.k(12.0), 0);
        for part in PARTS {
            let n = self.brain.count(part);
            if n == 0 {
                continue;
            }
            let t = format!("{} {n}", part.name());
            let wide = self.k(12.0) + (Metrics::width(&mut Gdi::new(self.dpi, Arc::default()), &t, &small) * self.dpi) as i32;
            if x + wide > w - self.k(8.0) && !key.is_empty() {
                (x, row) = (self.k(12.0), row + 1);
            }
            key.push((part, t, x, row));
            x += wide + self.k(10.0);
        }
        for (part, t, x, line) in key {
            let (c, y) = (part.color(), b.3 + self.k(6.0) - (row - line) * self.k(18.0));
            say("\u{25CF}", &small, Rgba(c.0, c.1, c.2, 255), x, y, all);
            say(&t, &small, soft, x + self.k(12.0), y, all);
        }
        let about = self.brain.chosen.or(self.over).and_then(|i| Some((self.brain.nodes.get(i)?, self.brain.tied(i))));
        let line = match about {
            Some((n, t)) => format!("{}: {t} {}{}", brain::short(&n.name, 44), if t == 1 { "tie" } else { "ties" }, if n.part == Part::Site { "" } else { ". Double-click opens it." }),
            None if self.found.is_empty() => "Drag to turn, wheel to zoom, click a point for its ties.".into(),
            None => match self.brain.count(Part::Walked) {
                0 | 1 => "Found on this page".into(),
                n => format!("Found on {n} pages"),
            },
        };
        say(&line, &strong, cream, self.k(12.0), b.3 + self.k(34.0), all);
        for (i, f) in self.found.iter().enumerate() {
            let r = self.row(i);
            if r.3 > h - self.k(6.0) {
                break;
            }
            let kind = f.0.name();
            let tw = (Metrics::width(&mut Gdi::new(self.dpi, Arc::default()), kind, &small) * self.dpi) as i32;
            say(&brain::short(&f.1, 38), &body, cream, r.0 + self.k(22.0), r.1 + self.k(4.0), Px(r.0, r.1, r.2 - tw - self.k(12.0), r.3));
            say(kind, &small, soft, r.2 - tw - self.k(4.0), r.1 + self.k(5.0), r);
        }
    }
}

unsafe fn draw(target: H) {
    pane(|p| {
        // The shelf has been read: put it in, once.
        if let Some(s) = p.shelf.lock().ok().and_then(|mut s| s.take()) {
            p.brain.load(&s);
            p.names = s.names;
            p.ready = true;
        }
        let (w, hh) = p.size;
        if w < 20 || hh < 20 {
            return;
        }
        let info = BITMAPINFO { biSize: 40, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp);
            GdiFlush();
            p.paint(dc, std::slice::from_raw_parts_mut(bits as *mut u32, w as usize * hh as usize), w, hh);
            GdiFlush();
            BitBlt(target, 0, 0, w, hh, dc, 0, 0, 0x00CC_0020);
            SelectObject(dc, old);
        }
        DeleteObject(bmp);
        DeleteDC(dc);
    });
}

unsafe extern "system" fn window(h: H, m: u32, w: usize, l: isize) -> isize {
    let (x, y) = super::point(l);
    match m {
        0x0F => {
            let mut p: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut p);
            draw(dc);
            EndPaint(h, &p);
            return 0;
        }
        0x0317 | 0x0318 => {
            draw(w as H);
            return 0;
        }
        0x14 => return 1,
        0x0113 => {
            if IsIconic(GetParent(h)) == 0 {
                InvalidateRect(h, null(), 0);
            }
            return 0;
        }
        0x0200 => {
            pane(|p| {
                if let Some((fx, fy, far)) = p.drag {
                    p.brain.yaw += (x - fx) as f32 * 0.007 / p.dpi;
                    p.brain.pitch = (p.brain.pitch + (y - fy) as f32 * 0.005 / p.dpi).clamp(-1.2, 1.2);
                    p.drag = Some((x, y, far + (x - fx).abs() + (y - fy).abs()));
                    return;
                }
                let b = p.brain_box();
                p.over = if y >= b.1 && y < b.3 { p.brain.under(x as f32, y as f32, 9.0 * p.dpi) } else { None };
                p.hot = p.hit(x, y);
                let hand = p.over.is_some() || p.hot > 0 && (p.hot < ROWS || p.found.get(p.hot - ROWS).is_some_and(|f| !f.2.is_empty()));
                SetCursor(LoadCursorW(null_mut(), if hand { 32649 } else { 32512 } as *const u16));
            });
            TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: 2, hwndTrack: h, dwHoverTime: 0 });
            return 0;
        }
        0x02A3 => {
            pane(|p| (p.over, p.hot) = (None, 0));
            return 0;
        }
        0x0201 => {
            let what = pane(|p| {
                let b = p.brain_box();
                if y >= b.1 && y < b.3 {
                    p.drag = Some((x, y, 0));
                    SetCapture(h);
                }
                p.hit(x, y)
            }).unwrap_or(0);
            let main = GetParent(h);
            match what {
                PAUSE => {
                    with(|b| b.crawl_pause());
                }
                FOLLOW => {
                    let on = pane(|p| !p.follow).unwrap_or(false);
                    with(|b| b.crawl_follow(on));
                }
                // Not from inside its own message.
                SHUT => {
                    PostMessageW(main, super::MSG_CRAWL, 0, 0);
                }
                n if n >= ROWS => {
                    if let Some(u) = pane(|p| p.found.get(n - ROWS).map(|f| f.2.clone())).flatten().filter(|u| u.starts_with("http")) {
                        with(|b| b.open(&u));
                    }
                }
                _ => {}
            }
            return 0;
        }
        0x0202 => {
            pane(|p| {
                if let Some((_, _, far)) = p.drag.take() {
                    ReleaseCapture();
                    if (far as f32) < 7.0 * p.dpi {
                        let n = p.brain.under(x as f32, y as f32, 9.0 * p.dpi);
                        p.brain.chosen = if n == p.brain.chosen { None } else { n };
                        p.brain.turning = p.brain.chosen.is_none();
                    }
                }
            });
            return 0;
        }
        0x0203 => {
            let to = pane(|p| p.brain.under(x as f32, y as f32, 9.0 * p.dpi).map(|i| p.brain.nodes[i].url.clone())).flatten();
            if let Some(u) = to.filter(|u| u.starts_with("http")) {
                with(|b| b.open(&u));
            }
            return 0;
        }
        0x020A => {
            let d = (w >> 16) as i16 as f32 / 120.0;
            pane(|p| p.brain.zoom = (p.brain.zoom * 1.15f32.powf(d)).clamp(0.6, 4.0));
            return 0;
        }
        0x0215 => {
            pane(|p| p.drag = None);
        }
        0x02 => {
            OPEN.store(0, SeqCst);
            KillTimer(h, 1);
            KillTimer(GetParent(h), super::TIMER_CRAWL);
            P.with(|p| if let Ok(mut p) = p.try_borrow_mut() { *p = None; });
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

/// `pwb snap pane:<address> <out.bmp>`: press everything in the pane, then try it narrow, beside the Claude panel and
/// across a switch to private. Says what happened; returns how long to wait before the next step.
pub fn try_step(main: H, n: u32) -> Option<u32> {
    let say = |what: &str, good: bool| println!("{} {what}", if good { "ok  " } else { "FAIL" });
    let point = |x: i32, y: i32| ((y as isize) << 16) | (x as isize & 0xFFFF);
    let press = |x: i32, y: i32| unsafe {
        for m in [0x0200, 0x0201, 0x0202] {
            SendMessageW(hwnd(), m, 0, point(x, y));
        }
    };
    let mid = |r: Px| ((r.0 + r.2) / 2, (r.1 + r.3) / 2);
    let button = |b: usize| pane(|p| p.button(b)).map(mid).unwrap_or((0, 0));
    let walk = |f: &dyn Fn(&Walk) -> bool| with(|b| b.crawl.as_ref().map_or(false, |c| f(&c.walk))).unwrap_or(false);
    let here = || with(|b| b.here()).unwrap_or_default();
    // A point on the brain with nothing in front of it, and its address.
    let dot = || pane(|p| {
        let b = p.brain_box();
        (b.1..b.3).step_by(4).flat_map(|y| (b.0..b.2).step_by(4).map(move |x| (x, y))).find_map(|(x, y)| p.brain.under(x as f32, y as f32, 5.0 * p.dpi).filter(|i| p.brain.nodes[*i].url.starts_with("http") && Some(*i) != p.brain.here).map(|i| (x, y, p.brain.nodes[i].url.clone())))
    }).flatten();
    let size = |w: f32, h: f32| unsafe {
        let k = with(|b| b.dpi).unwrap_or(1.0);
        SetWindowPos(main, null_mut(), 0, 0, (w * k) as i32, (h * k) as i32, 0x16);
    };
    let wide = |h: H| unsafe {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        r.right
    };
    thread_local!(static WAS: RefCell<(String, usize)> = const { RefCell::new((String::new(), 0)) });
    match n {
        0 => {
            say("the pane is open and the spider has marked something", !hwnd().is_null() && walk(&|w| w.done().0 > 0));
            let (x, y) = button(PAUSE);
            press(x, y);
            say("Pause stops it", walk(&|w| w.paused));
            WAS.with(|w| w.borrow_mut().1 = with(|b| b.crawl.as_ref().map_or(0, |c| c.walk.done().0)).unwrap_or(0));
            Some(1500)
        }
        1 => {
            let was = WAS.with(|w| w.borrow().1);
            say("paused, it marks nothing more", walk(&|w| w.done().0 == was));
            let (x, y) = button(PAUSE);
            press(x, y);
            say("pressed again, it goes on", walk(&|w| !w.paused));
            let z = pane(|p| p.brain.zoom).unwrap_or(0.0);
            unsafe { SendMessageW(hwnd(), 0x020A, 240 << 16, 0) };
            say("the wheel zooms", pane(|p| p.brain.zoom > z).unwrap_or(false));
            unsafe { SendMessageW(hwnd(), 0x020A, (-240i32 as u32 as usize) << 16, 0) };
            let yaw = pane(|p| p.brain.yaw).unwrap_or(0.0);
            let (x, y) = pane(|p| mid(p.brain_box())).unwrap_or((0, 0));
            for (m, dx) in [(0x0201, 0), (0x0200, 60), (0x0202, 60)] {
                unsafe { SendMessageW(hwnd(), m, 0, point(x + dx, y)) };
            }
            say("a drag turns the brain and picks nothing", pane(|p| (p.brain.yaw - yaw).abs() > 0.05 && p.brain.chosen.is_none() && p.drag.is_none()).unwrap_or(false));
            match dot() {
                Some((x, y, _)) => {
                    press(x, y);
                    say("a click picks a point", pane(|p| p.brain.chosen.is_some()).unwrap_or(false));
                    press(x, y);
                }
                None => say("a click picks a point (none in sight)", false),
            }
            let row = pane(|p| p.found.iter().position(|f| f.2.starts_with("http")).map(|i| (mid(p.row(i)), p.found[i].2.clone()))).flatten();
            WAS.with(|w| w.borrow_mut().0 = here());
            match row {
                Some(((x, y), to)) => {
                    press(x, y);
                    println!("     row to {to}");
                }
                None => say("a row leads somewhere (none did)", false),
            }
            Some(6000)
        }
        2 => {
            let was = WAS.with(|w| w.borrow().0.clone());
            say(&format!("a row opens its page: {}", here()), here() != was && here().starts_with("http"));
            let (loading, typing) = with(|b| (b.loading, b.typing.is_some())).unwrap_or((true, false));
            let on = with(|b| b.crawl.as_ref().map_or(String::new(), |c| c.walk.here.clone())).unwrap_or_default();
            say(&format!("and the spider is let out there (on {on}; loading {loading}, typing {typing})"), crawl::key(&on) == crawl::key(&here()));
            let at = here();
            if let Some((x, y, to)) = dot() {
                for m in [0x0201, 0x0202, 0x0203, 0x0202] {
                    unsafe { SendMessageW(hwnd(), m, 0, point(x, y)) };
                }
                println!("     point to {to}, from {at}");
                WAS.with(|w| w.borrow_mut().0 = to);
            } else {
                say("a double click opens a point (none in sight)", false);
            }
            Some(6000)
        }
        3 => {
            let to = WAS.with(|w| w.borrow().0.clone());
            say(&format!("a double click opens a point: {}", here()), crawl::key(&here()) == crawl::key(&to));
            size(700.0, 700.0);
            Some(1500)
        }
        4 => {
            let (page, side) = (with(|b| b.size.0).unwrap_or(0), wide(hwnd()));
            say(&format!("in a narrow window the page keeps the room: page {page}, pane {side}"), side == 0 && page == wide(main));
            size(1000.0, 800.0);
            Some(1500)
        }
        5 => {
            let (page, side) = (with(|b| b.size.0).unwrap_or(0), wide(hwnd()));
            say(&format!("wider, the pane is back: page {page}, pane {side}"), side > 0 && page + side == wide(main));
            size(1600.0, 900.0);
            unsafe { PostMessageW(main, super::MSG_PANEL, 1, 0) };
            Some(2500)
        }
        6 => {
            let (page, side, talk) = (with(|b| b.size.0).unwrap_or(0), wide(hwnd()), wide(panel::hwnd()));
            say(&format!("beside the Claude panel: page {page}, pane {side}, panel {talk}"), side > 0 && talk > 0 && page + side + talk == wide(main));
            size(1000.0, 800.0);
            Some(1500)
        }
        7 => {
            let (page, side, talk) = (with(|b| b.size.0).unwrap_or(0), wide(hwnd()), wide(panel::hwnd()));
            say(&format!("with both in a narrower window: page {page}, pane {side}, panel {talk}"), talk > 0 && page + side + talk == wide(main) && page > 300);
            unsafe { PostMessageW(main, super::MSG_PANEL, 0, 0) };
            size(1200.0, 820.0);
            Some(1500)
        }
        8 => {
            with(|b| b.flip_private());
            Some(2500)
        }
        9 => {
            say("a switch to private puts the spider away", private::on() && hwnd().is_null() && with(|b| b.crawl.is_none()).unwrap_or(false));
            unsafe { PostMessageW(main, super::MSG_CRAWL, 0, 0) };
            Some(2500)
        }
        10 => {
            say("in private it opens without the shelf", !hwnd().is_null() && pane(|p| [Part::Kept, Part::Read, Part::Walked].iter().all(|k| p.brain.count(*k) == 0)).unwrap_or(false));
            with(|b| b.flip_private());
            Some(2500)
        }
        11 => {
            say("back from private it is put away again", !private::on() && hwnd().is_null());
            unsafe { PostMessageW(main, super::MSG_CRAWL, 0, 0) };
            Some(7000)
        }
        12 => {
            let (x, y) = button(SHUT);
            say("it opens again", !hwnd().is_null() && walk(&|w| w.done().0 > 0));
            press(x, y);
            Some(800)
        }
        13 => {
            say("its cross closes it", hwnd().is_null() && with(|b| b.crawl.is_none() && b.size.0 == wide(main)).unwrap_or(false));
            None
        }
        _ => None,
    }
}
