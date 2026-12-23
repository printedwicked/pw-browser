//! Pages with their scripts running: what the page's thread asks of Windows, and what the window does with its news.

use super::ffi::*;
use super::text::Gdi;
use super::{archive, cookies, net, private, shelf, wire, Browser, News, MSG_CHOOSE, MSG_READY, MSG_TYPE, TIMER_STUCK};
use crate::layout::{self, Font, Metrics};
use crate::raster::Bitmap;
use crate::url;
use crate::web::{self, Ask, Ev, Outside, Req, Resp, Tell};
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The window's side of one running page.
pub struct Live {
    pub id: u64,
    page: web::Handle,
    scale: Arc<AtomicU32>,
    wants: u8,
    /// Nothing more is on its way.
    pub ready: bool,
    /// Things keep moving, so a snapshot can't wait for stillness.
    pub timed: bool,
    /// Something was shown and the page is waiting to hear it.
    owed: bool,
    /// Where the page thinks it is scrolled to, and how large its window is.
    scroll: (f32, f32),
    view: (f32, f32),
    /// Keys and wheel turns the page looks at before the window does.
    waiting: Vec<(u64, Instant, Todo)>,
    /// The last press: what on, when, and where.
    press: Option<(usize, Instant, (i32, i32))>,
    /// The page may open tabs and save files only just after the person did something.
    touched: Option<Instant>,
    errors: u32,
}
#[derive(Clone, Copy)]
pub enum Todo { Key(usize, bool), Wheel(f32), Click(i32, i32) }

static IDS: AtomicU64 = AtomicU64::new(1);
/// Storage that lasts until the browser closes: every site but his own, and everything in private mode.
static BRIEF: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

struct Desk { tx: Mutex<Sender<News>>, hwnd: usize, id: u64, scale: Arc<AtomicU32>, private: bool, site: String }

fn store_file(origin: &str) -> Option<std::path::PathBuf> {
    let name: String = origin.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    Some(wire::path()?.join("storage").join(name))
}

impl Outside for Desk {
    fn metrics(&self, sizes: Arc<HashMap<String, (f32, f32)>>) -> Box<dyn Metrics> { Box::new(Gdi::on(&self.site, f32::from_bits(self.scale.load(SeqCst)), sizes)) }
    fn fetch(&self, r: &Req) -> Result<Resp, String> {
        // Left over from private mode: nothing more goes out.
        if self.private != private::on() { return Err("stopped".into()); }
        let plain = r.method == "GET" && (r.headers.is_empty() || !r.url.starts_with("http"));
        let got = if plain && (r.signed || !r.url.starts_with("http")) { net::fetch(&r.url, Some(&r.page))? } else {
            let open = wire::mine(&r.page) || r.page.starts_with("file:");
            let accept = if r.headers.lines().any(|l| l.to_ascii_lowercase().starts_with("accept:")) { "" } else { "Accept: */*\r\n" };
            net::send(&r.method, url::without_fragment(&r.url), &format!("{accept}Accept-Language: en-US,en;q=0.9\r\n{}", r.headers), &r.body, Some(r.page.as_str()).filter(|_| open), r.signed && cookies::allowed(&r.url, Some(&r.page)), false)?
        };
        let mut headers: Vec<(String, String)> = got.head.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).filter(|h| h.0 != "set-cookie").collect();
        if headers.is_empty() && !got.kind.is_empty() { headers.push(("content-type".into(), got.kind)); }
        Ok(Resp { url: got.url, status: got.status, headers, body: got.body })
    }
    fn picture(&self, bytes: &[u8]) -> Option<Bitmap> { net::decode_image(bytes) }
    fn still(&self, url: &str, page: &str) -> Option<Bitmap> { if self.private != private::on() { return None; } super::frames::still(url, page, 0.0, 1080) }
    fn tell(&self, t: Tell) {
        if self.tx.lock().map_or(false, |s| s.send(News::Live(self.id, t)).is_ok()) { unsafe { PostMessageW(self.hwnd as H, MSG_READY, 0, 0) }; }
    }
    fn cookie(&self, url: &str) -> String { if cookies::allowed(url, None) { cookies::for_script(url) } else { String::new() } }
    fn set_cookie(&self, url: &str, line: &str) { if cookies::allowed(url, None) { cookies::from_script(url, line); } }
    fn stored(&self, origin: &str) -> Option<String> {
        if !self.private && wire::mine(origin) { return String::from_utf8(archive::sealed(&std::fs::read(store_file(origin)?).ok()?, true)?).ok(); }
        BRIEF.lock().ok()?.as_ref()?.get(&format!("{}{origin}", self.private)).cloned()
    }
    fn store(&self, origin: &str, json: &str) {
        if !self.private && wire::mine(origin) {
            let (Some(f), Some(b)) = (store_file(origin), archive::sealed(json.as_bytes(), false)) else { return };
            let _ = std::fs::create_dir_all(f.parent().unwrap_or(&f));
            let t = f.with_extension("new");
            if std::fs::write(&t, b).is_ok() { let _ = std::fs::rename(t, f); }
        } else if self.private == private::on() {
            if let Ok(mut b) = BRIEF.lock() { b.get_or_insert_default().insert(format!("{}{origin}", self.private), json.into()); }
        }
    }
    fn offset(&self) -> fn(f64) -> f64 { minutes }
    fn zone(&self) -> String { zone_name() }
    fn dialog(&self, kind: &str, text: &str, value: &str) -> Option<String> {
        if shelf::QUIET.load(SeqCst) { return None; }
        // Windows has no box to type an answer in, so a question that needs one gets its suggested answer or none.
        let flags = match kind { "alert" => 0x40, "confirm" => 0x21, _ => 0x21 };
        let shown = if kind == "prompt" { format!("{text}\n\nAnswer with: {value}") } else { text.to_string() };
        let ok = unsafe { MessageBoxW(self.hwnd as H, wide(&shown.chars().take(2000).collect::<String>()).as_ptr(), wide("This page says").as_ptr(), flags) } == 1;
        ok.then(|| value.to_string())
    }
    fn player(&self, node: usize, serial: u32, address: Option<&str>, page: &str, tx: Sender<Ask>) -> Option<Box<dyn web::Player>> {
        if self.private != private::on() { return None; }
        let (news, hwnd, id) = (self.tx.lock().ok()?.clone(), self.hwnd, self.id);
        let show = Box::new(move |b, free| { if news.send(News::Live(id, Tell::Frame(node, b, free))).is_ok() { unsafe { PostMessageW(hwnd as H, MSG_READY, 0, 0) }; } });
        let f = super::media::film(node, serial, address, page, f32::from_bits(self.scale.load(SeqCst)), tx, show)?;
        Some(Box::new(f))
    }
    fn playable(&self, kind: &str) -> bool { super::media::playable(kind) }
    fn gpu(&self) -> Option<Box<dyn crate::gpu::Device>> { super::card::card() }
    fn letters(&self, text: &str, font: &Font) -> Option<(usize, usize, f32, Vec<u8>)> { Gdi::on(&self.site, 1.0, Arc::default()).mask(text, font) }
}

/// How far this computer's clock is ahead of UTC at a moment, in minutes.
fn minutes(ms: f64) -> f64 {
    unsafe {
        let (mut utc, mut local) = ([0u16; 8], [0u16; 8]);
        let ticks = ((ms + 11_644_473_600_000.0).max(0.0) * 10_000.0) as u64;
        let (mut there, mut back) = (0u64, 0u64);
        if FileTimeToSystemTime(&ticks, utc.as_mut_ptr()) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), utc.as_ptr(), local.as_mut_ptr()) == 0 || SystemTimeToFileTime(local.as_ptr(), &mut there) == 0 || SystemTimeToFileTime(utc.as_ptr(), &mut back) == 0 { return 0.0; }
        (there as i64 - back as i64) as f64 / 600_000_000.0
    }
}
/// Windows' name for the time zone, as the web spells it.
fn zone_name() -> String {
    let name = unsafe { let mut b = [0u16; 512]; GetDynamicTimeZoneInformation(b.as_mut_ptr() as _); let n = &b[86..214]; String::from_utf16_lossy(&n[..n.iter().position(|c| *c == 0).unwrap_or(0)]) };
    match name.as_str() { "Pacific Standard Time" => "America/Los_Angeles", "Mountain Standard Time" => "America/Denver", "US Mountain Standard Time" => "America/Phoenix", "Central Standard Time" => "America/Chicago", "Eastern Standard Time" => "America/New_York", "Alaskan Standard Time" => "America/Anchorage", "Hawaiian Standard Time" => "Pacific/Honolulu", "GMT Standard Time" => "Europe/London", _ => "UTC" }.into()
}

/// Leaving private mode.
pub fn drop_secret() { super::relay::forget(); if let Ok(mut b) = BRIEF.lock() { if let Some(m) = b.as_mut() { m.retain(|k, _| !k.starts_with("true")); } } }

// ---- scripts off, site by site

fn quiet_file() -> Option<std::path::PathBuf> { Some(wire::path()?.join("scripts-off.txt")) }
fn quiet_sites() -> Vec<String> { quiet_file().and_then(|f| std::fs::read_to_string(f).ok()).map_or(vec![], |t| t.lines().map(str::to_string).collect()) }
pub fn allowed(address: &str) -> bool { let h = crate::jar::host(address); !quiet_sites().contains(&h) }
pub fn flip(address: &str) -> bool {
    let (h, mut l) = (crate::jar::host(address), quiet_sites());
    let on = l.contains(&h);
    if on { l.retain(|x| *x != h) } else { l.push(h) }
    if let Some(f) = quiet_file() { let _ = std::fs::create_dir_all(f.parent().unwrap_or(&f)); let _ = std::fs::write(f, l.join("\n")); }
    on
}

impl Live {
    fn event(&self, e: Ev) { self.page.ask(Ask::Event(e)); }
    fn recent(&self) -> bool { self.touched.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) }
}
fn mods() -> u8 { unsafe { (GetKeyState(0x10) < 0) as u8 | ((GetKeyState(0x11) < 0) as u8) << 1 | ((GetKeyState(0x12) < 0) as u8) << 2 } }
/// A key's name and place, the web's way.
fn named(k: usize) -> (String, String) {
    let fixed = match k { 0x0D => "Enter", 0x1B => "Escape", 0x09 => "Tab", 0x08 => "Backspace", 0x2E => "Delete", 0x2D => "Insert", 0x25 => "ArrowLeft", 0x26 => "ArrowUp", 0x27 => "ArrowRight", 0x28 => "ArrowDown", 0x21 => "PageUp", 0x22 => "PageDown", 0x23 => "End", 0x24 => "Home", 0x10 => "Shift", 0x11 => "Control", 0x12 => "Alt", 0x14 => "CapsLock", _ => "" };
    if !fixed.is_empty() { return (fixed.into(), if matches!(k, 0x10..=0x12) { format!("{fixed}Left") } else { fixed.into() }); }
    if (0x70..0x7C).contains(&k) { let f = format!("F{}", k - 0x6F); return (f.clone(), f); }
    let code = match k as u8 { c @ b'A'..=b'Z' => format!("Key{}", c as char), c @ b'0'..=b'9' => format!("Digit{}", c as char), 0x20 => "Space".into(), 0xBA => "Semicolon".into(), 0xBB => "Equal".into(), 0xBC => "Comma".into(), 0xBD => "Minus".into(), 0xBE => "Period".into(), 0xBF => "Slash".into(), 0xC0 => "Backquote".into(), 0xDB => "BracketLeft".into(), 0xDC => "Backslash".into(), 0xDD => "BracketRight".into(), 0xDE => "Quote".into(), c @ 0x60..=0x69 => format!("Numpad{}", c - 0x60), _ => String::new() };
    let mut out = [0u16; 8];
    let mut held = [0u8; 256];
    let n = unsafe { GetKeyboardState(held.as_mut_ptr()); held[0x11] = 0; held[0x12] = 0; ToUnicode(k as u32, 0, held.as_ptr(), out.as_mut_ptr(), 8, 4) };
    (if n > 0 { String::from_utf16_lossy(&out[..n as usize]) } else { "Unidentified".into() }, code)
}

impl Browser {
    /// Do this page's scripts run?
    pub(super) fn scripted(&self) -> bool { self.page.as_ref().is_some_and(|p| (p.url.starts_with("http") || p.url.starts_with("file:")) && p.base != "about:problem" && allowed(&p.url)) }

    /// Set the page in front going.
    pub(super) fn enliven(&mut self) {
        self.live = None;
        if !self.scripted() { return; }
        let (vp, Some(p)) = (self.viewport(), &self.page) else { return };
        let (id, scale) = (IDS.fetch_add(1, SeqCst), Arc::new(AtomicU32::new(self.scale().to_bits())));
        let desk = Desk { tx: Mutex::new(self.tx.clone()), hwnd: self.hwnd as usize, id, scale: scale.clone(), private: private::on(), site: super::text::site(&p.url) };
        let start = web::Start { url: self.history.get(self.at).map_or(p.url.clone(), |e| e.url.clone()), base: p.base.clone(), dom: p.dom.clone(), sheets: p.sheets.clone(), look: p.look.clone(), view: vp, dark: false };
        let Some(page) = web::start(start, Arc::new(desk)) else { return };
        if let Some(e) = self.history.get_mut(self.at) { e.live = id; }
        self.live = Some(Live { id, page, scale, wants: 0, ready: false, timed: false, owed: false, scroll: (0.0, 0.0), view: (vp.width, vp.height), waiting: vec![], press: None, touched: None, errors: 0 });
    }

    /// After drawing: let the page know it was seen, and where the window now is.
    pub(super) fn after_paint(&mut self, ms: u32) {
        let (scroll, vp) = (self.scroll, self.viewport());
        if let Some(l) = &mut self.live {
            if l.view != (vp.width, vp.height) { l.view = (vp.width, vp.height); l.page.ask(Ask::Size(vp.width, vp.height)); }
            if l.scroll != scroll { l.scroll = scroll; l.page.ask(Ask::Scrolled(scroll.0, scroll.1)); }
            if std::mem::take(&mut l.owed) { l.page.ask(Ask::Painted(ms)); }
        }
    }
    pub(super) fn rescale(&mut self) { let s = self.scale(); if let Some(l) = &mut self.live { if l.scale.swap(s.to_bits(), SeqCst) != s.to_bits() { l.view = (0.0, 0.0); } } }
    pub(super) fn live_fonts(&self) { if let Some(l) = &self.live { l.page.ask(Ask::Fonts); } }
    pub(super) fn live_shown(&self, on: bool) { if let Some(l) = &self.live { l.page.ask(Ask::Shown(on)); } }

    pub(super) fn live_news(&mut self, t: Tell, behind: bool) {
        let Some(l) = &mut self.live else { return };
        match t {
            Tell::Page(s) => {
                let s = *s;
                l.owed = true;
                let Some(p) = &mut self.page else { return };
                p.dom = s.dom;
                if let Some(c) = s.css { p.css = c; }
                let vp = self.viewport();
                if s.for_view == vp { self.styles = Some((vp.width.round() as u32, s.styles)); self.view = Some(s.view); self.moved_on = true; self.clamp(); self.follow_box(); }
                else { self.styles = None; self.relayout(); }
                if behind { self.after_paint(0); }
                if let Some(g) = self.goto.clone() { self.jump(&g); }
            }
            Tell::Picture(k, p) => { self.scaled.retain(|x, _| x.0 != k); self.pictures.insert(k, p); }
            Tell::Canvas(n, p) => { l.owed = true; let k = format!("canvas:{n}"); self.scaled.retain(|x, _| x.0 != k); self.pictures.insert(k, p); if behind { self.after_paint(0); } }
            Tell::Frame(n, p, free) => { free.store(true, SeqCst); let k = format!("canvas:{n}"); self.scaled.retain(|x, _| x.0 != k); self.pictures.insert(k, p); l.timed = true; }
            Tell::Full(on) => { if !behind && (!on || l.recent()) { self.fill_screen(on); } else if on { l.page.ask(Ask::Event(Ev { kind: "unfull", ..Ev::default() })); } }
            Tell::Title(t) => { if let Some(p) = &mut self.page { p.title = t; } if !behind { self.show_title(); } }
            Tell::Go(u, replace) => {
                if self.guarded(&u) { return; }
                if replace { if let Some(e) = self.history.get_mut(self.at) { e.url = u; e.scroll = self.scroll.1; } self.start(); } else { self.open(&u); }
            }
            Tell::NewTab(u) => { if l.recent() && !self.guarded(&u) { if behind { return; } self.new_tab(&u, unsafe { GetKeyState(0x11) } < 0); } }
            Tell::Url(u, replace) => {
                let id = l.id;
                if !replace { self.remember(); self.push(&u); }
                if let Some(e) = self.history.get_mut(self.at) { (e.url, e.live) = (u.clone(), id); }
                if let Some(p) = &mut self.page { p.url = u; }
                if !behind { self.show_address(); }
            }
            Tell::Step(n) => self.step(n),
            Tell::Scroll(x, y) => { self.scroll = (x, y); self.goto = None; l.scroll = (x, y); self.clamp(); }
            Tell::Log(kind, text) => {
                if shelf::QUIET.load(SeqCst) { eprintln!("{kind}: {text}"); }
                l.errors += (kind == "error") as u32;
                // The page's own errors, in the Inspect list on his sites.
                if kind == "error" && l.errors <= 20 && !private::on() { let url = self.here(); if wire::mine(&url) { wire::record(wire::Trade { method: "SCRIPT".into(), url, answer: text, ..Default::default() }); } }
            }
            Tell::Done(id, handled) => {
                let Some(i) = l.waiting.iter().position(|w| w.0 == id) else { return };
                let (_, _, todo) = l.waiting.remove(i);
                if !handled { self.do_now(todo, false); }
            }
            Tell::Focus(n) => { if !behind && self.snap.is_none() && self.typing.map(|t| t.0) != Some(n) { unsafe { PostMessageW(self.hwnd, MSG_TYPE, n, 0) }; } }
            Tell::Blur => { if !behind { self.stop_typing(); } }
            Tell::Choose(n) => { if !behind { unsafe { PostMessageW(self.hwnd, MSG_CHOOSE, n, 0) }; } }
            Tell::Submit(f, by) => self.send_form(f, by),
            Tell::Value(n, t) => { if let Some((m, h)) = self.typing { if m == n && unsafe { super::words_in(h) } != t { unsafe { SetWindowTextW(h, wide(&t.replace('\n', "\r\n")).as_ptr()); SendMessageW(h, 0xB1, usize::MAX >> 1, -1); } } } }
            Tell::Wants(w) => l.wants = w,
            Tell::Save(name, bytes) => { if l.recent() { let s = keep(&name, &bytes); self.say(s); } }
            Tell::Ready => l.ready = true,
        }
    }
    /// Somewhere a web page may not send the browser.
    fn guarded(&self, u: &str) -> bool {
        let low = u.trim().to_ascii_lowercase();
        !(low.starts_with("http://") || low.starts_with("https://") || (low.starts_with("file:") && self.here().starts_with("file:"))) || (web::inside(u) && !web::inside(&self.here()) && !self.here().starts_with("file:") && !self.live.as_ref().is_some_and(|l| l.recent()))
    }
    fn do_now(&mut self, t: Todo, stuck: bool) {
        match t {
            Todo::Key(k, shift) => { self.scroll_key(k, shift); }
            Todo::Wheel(d) => self.scroll_by(0.0, d),
            // The page never got to it: do what the thing clicked would do without a script.
            Todo::Click(x, y) if stuck => if let Some(n) = self.control_at(x, y) { self.press_control(n) } else if let Some(l) = self.link_at(x, y) { self.follow(&l, false) },
            Todo::Click(..) => {}
        }
    }
    /// A timer after each press: is the page still answering?
    pub(super) fn stuck(&mut self) {
        let Some(l) = &mut self.live else { return };
        let late: Vec<Todo> = l.waiting.iter().filter(|w| w.1.elapsed() > Duration::from_millis(1400)).map(|w| w.2).collect();
        l.waiting.retain(|w| w.1.elapsed() <= Duration::from_millis(1400));
        if late.is_empty() { return; }
        self.say("This page's script is busy. Press Esc to stop it.".into());
        for t in late { self.do_now(t, true); }
    }
    pub(super) fn stop_script(&mut self) -> bool { let Some(l) = &mut self.live else { return false }; if l.ready && l.waiting.is_empty() && !self.said.contains("Press Esc") { return false; } l.page.interrupt(); self.say("Stopped the script.".into()); true }

    fn page_point(&self, x: i32, y: i32) -> (f32, f32) { let s = self.scale(); (x as f32 / s, (y - self.top()) as f32 / s) }
    pub(super) fn node_at(&self, x: i32, y: i32) -> Option<usize> {
        if y < self.top() || x >= self.size.0 - self.px(12.0) || self.in_dock(x, y) { return None; }
        let (px, py) = self.page_point(x, y);
        layout::hit(self.view.as_ref()?, &self.styles.as_ref()?.1, px, py, self.scroll)
    }
    /// Would the page show a hand here?
    pub(super) fn handy(&self, x: i32, y: i32) -> bool { self.live.is_some() && self.node_at(x, y).is_some_and(|n| self.styles.as_ref().and_then(|s| s.1.get(n, "cursor")) == Some("pointer")) }
    fn ask_first(&mut self, mut e: Ev, t: Todo) {
        let Some(l) = &mut self.live else { return };
        self.events += 1;
        e.id = self.events;
        l.waiting.push((e.id, Instant::now(), t));
        l.event(e);
        unsafe { SetTimer(self.hwnd, TIMER_STUCK, 1500, std::ptr::null()) };
    }
    pub(super) fn live_move(&mut self, x: i32, y: i32) {
        let down = unsafe { GetKeyState(1) } < 0;
        let Some(l) = &self.live else { return };
        if l.wants & 2 == 0 && !(down && l.press.is_some()) { return; }
        // While something is held it keeps hearing about the mouse, wherever that goes.
        let Some(node) = l.press.as_ref().filter(|_| down).map(|p| p.0).or_else(|| self.node_at(x, y)) else { return };
        let (px, py) = self.page_point(x, y);
        l.event(Ev { kind: "move", node, x: px, y: py, button: down as i32, mods: mods(), ..Ev::default() });
    }
    /// True when the page takes the press.
    pub(super) fn live_down(&mut self, x: i32, y: i32) -> bool {
        if self.live.is_none() { return false; }
        let (Some(node), (px, py)) = (self.node_at(x, y), self.page_point(x, y)) else { return true };
        let Some(l) = &mut self.live else { return false };
        l.touched = Some(Instant::now());
        l.press = Some((node, Instant::now(), (x, y)));
        l.event(Ev { kind: "down", node, x: px, y: py, mods: mods(), ..Ev::default() });
        unsafe { SetCapture(self.hwnd) };
        true
    }
    pub(super) fn live_up(&mut self, x: i32, y: i32) -> bool {
        let (over, (px, py)) = (self.node_at(x, y), self.page_point(x, y));
        let Some(l) = &mut self.live else { return false };
        let Some((from, ..)) = l.press.take() else { return true };
        unsafe { ReleaseCapture() };
        l.touched = Some(Instant::now());
        let ev = |kind, node| Ev { kind, node, x: px, y: py, mods: mods(), ..Ev::default() };
        l.event(ev("up", from));
        // A click lands on what the press and the release have in common.
        let Some(p) = &self.page else { return true };
        let above = |mut n: usize| { let mut v = vec![n]; while let Some(q) = p.dom.nodes.get(n).and_then(|d| d.parent) { v.push(q); n = q; } v };
        let (a, b) = (above(from), over.map_or(vec![], above));
        if let Some(node) = a.into_iter().find(|n| b.contains(n)).filter(|&n| p.dom.is_element(n)) {
            self.ask_first(ev("click", node), Todo::Click(x, y));
            let now = Instant::now();
            if self.clicked.is_some_and(|(t, cx, cy)| now - t < Duration::from_millis(500) && (cx - x).abs() < 5 && (cy - y).abs() < 5) { if let Some(l) = &self.live { l.event(ev("dbl", node)); } }
            self.clicked = Some((now, x, y));
        }
        true
    }
    /// The press turned into carrying a picture to the dock.
    pub(super) fn live_drop(&mut self) {
        if let Some(l) = &mut self.live { if let Some((node, ..)) = l.press.take() { l.event(Ev { kind: "up", node, ..Ev::default() }); } }
    }
    pub(super) fn live_wheel(&mut self, d: f32) -> bool {
        let mut c = POINT { x: 0, y: 0 };
        let mut o = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut c); ClientToScreen(self.hwnd, &mut o); }
        let (x, y) = (c.x - o.x, c.y - o.y);
        let Some(l) = &self.live else { return false };
        // A page that doesn't answer doesn't get to hold up scrolling.
        if l.wants & 4 == 0 || l.waiting.iter().any(|w| w.1.elapsed() > Duration::from_millis(250)) { return false; }
        let Some(node) = self.node_at(x, y) else { return false };
        let (px, py) = self.page_point(x, y);
        self.ask_first(Ev { kind: "wheel", node, x: px, y: py, mods: mods(), value: Some(d.to_string()), ..Ev::default() }, Todo::Wheel(d));
        true
    }
    pub(super) fn live_key(&mut self, k: usize, up: bool, again: bool) -> bool {
        if self.live.as_ref().is_none_or(|l| l.wants & 1 == 0) { return false; }
        let (key, code) = named(k);
        let e = Ev { kind: if up { "keyup" } else { "keydown" }, key, code, button: k as i32, mods: mods() | (again as u8) << 3, ..Ev::default() };
        if up { if let Some(l) = &self.live { l.event(e); } return true; }
        if let Some(l) = &mut self.live { l.touched = Some(Instant::now()); }
        self.ask_first(e, Todo::Key(k, unsafe { GetKeyState(0x10) } < 0));
        true
    }
    /// Something that happened in a box or a list the window lays over the page.
    pub(super) fn tell_page(&mut self, kind: &'static str, node: usize, value: Option<String>, k: usize) -> bool {
        let Some(l) = &mut self.live else { return false };
        l.touched = Some(Instant::now());
        let (key, code) = if k == 0 { Default::default() } else { named(k) };
        l.event(Ev { kind, node, value, x: if kind == "chose" { k as f32 } else { 0.0 }, key: if kind == "chose" { String::new() } else { key }, code, button: k as i32, mods: mods(), ..Ev::default() });
        true
    }
    pub(super) fn same_page(&mut self, url: &str) { if let Some(l) = &self.live { if let Some(e) = self.history.get_mut(self.at) { e.live = l.id; } l.page.ask(Ask::Hash(url.into())); } }
    /// Keep the typing box over its place on the page.
    fn follow_box(&mut self) {
        let Some((n, h)) = self.typing else { return };
        match self.control_box(n) { Some(p) => unsafe { SetWindowPos(h, null_mut(), p.0, p.1, (p.2 - p.0).max(40), (p.3 - p.1).max(18), 0x14); }, None => self.stop_typing() }
    }
}

/// Put a file a page made in Downloads, under a name that isn't taken.
fn keep(name: &str, bytes: &[u8]) -> String {
    let Some(dir) = std::env::var_os("USERPROFILE").map(|h| std::path::PathBuf::from(h).join("Downloads")) else { return "Couldn't find your Downloads folder.".into() };
    let clean: String = name.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).take(120).collect();
    let clean = clean.trim_matches(['.', ' ']);
    let clean = if clean.is_empty() { "download" } else { clean };
    let (stem, ext) = clean.rsplit_once('.').map_or((clean, String::new()), |(a, b)| (a, format!(".{b}")));
    for i in 1..1000 {
        let f = if i == 1 { format!("{stem}{ext}") } else { format!("{stem} ({i}){ext}") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&f)) {
            Ok(mut o) => { use std::io::Write; return if o.write_all(bytes).is_ok() { format!("Saved to Downloads: {f}") } else { "Couldn't save the file.".into() }; }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => break,
        }
    }
    "Couldn't save the file.".into()
}
