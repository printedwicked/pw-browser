//! The video player: a window of its own with buttons, over Windows' media player.

use super::ffi::*;
use super::text::Gdi;
use super::{net, relay};
use crate::color::Rgba;
use crate::layout::{Font, Metrics};
use crate::raster::{Canvas, Px};
use crate::site::clock;
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::sync::Arc;

#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(v: u32, f: u32) -> i32;
    fn MFCreateAttributes(out: *mut H, n: u32) -> i32;
    fn MFCreateDXGIDeviceManager(token: *mut u32, out: *mut H) -> i32;
}
#[link(name = "d3d11")]
extern "system" {
    fn D3D11CreateDevice(adapter: H, kind: u32, software: H, flags: u32, levels: *const u32, n: u32, sdk: u32, device: *mut H, level: *mut u32, context: *mut H) -> i32;
}
#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
}
const ENGINES: GUID = GUID(0xb44392da, 0x499b, 0x446b, [0xa4, 0xcb, 0x00, 0x5f, 0xea, 0xd0, 0xe6, 0xd5]);
const IENGINES: GUID = GUID(0x4d645ace, 0x26aa, 0x4688, [0x9b, 0xe1, 0xdf, 0x35, 0x16, 0x99, 0x0b, 0x93]);
const IENGINE_EX: GUID = GUID(0x83015ead, 0xb1e6, 0x40d0, [0xa9, 0x8a, 0x37, 0x14, 0x5f, 0xfe, 0x1a, 0xd1]);
const INOTIFY: GUID = GUID(0xfee7c112, 0xe776, 0x42b5, [0x9b, 0xbf, 0x00, 0x48, 0x52, 0x4e, 0x2b, 0xd5]);
const IUNKNOWN: GUID = GUID(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const CALLBACK: GUID = GUID(0xc60381b8, 0x83a4, 0x41f8, [0xa3, 0xd0, 0xde, 0x05, 0x07, 0x68, 0x49, 0xa9]);
const WINDOW: GUID = GUID(0xd988879b, 0x67c9, 0x4d92, [0xba, 0xa7, 0x6e, 0xad, 0xd4, 0x46, 0x03, 0x9d]);

const GRAPHICS: GUID = GUID(0x065702da, 0x1094, 0x486d, [0x86, 0x17, 0xee, 0x7c, 0xc4, 0xee, 0x46, 0x48]);
const ITHREADS: GUID = GUID(0x9b7e4e00, 0x342c, 0x4106, [0xa1, 0x9f, 0x4f, 0x27, 0x04, 0xf6, 0x89, 0xf0]);

const EVENT: u32 = 0x8101;
const BAR: f32 = 92.0;
const BG: Rgba = Rgba(28, 25, 21, 255);
const INK: Rgba = Rgba(233, 223, 207, 255);
const DIM: Rgba = Rgba(150, 140, 126, 255);
const BRASS: Rgba = Rgba(217, 179, 106, 255);
const SPEEDS: [f32; 6] = [1.0, 1.25, 1.5, 2.0, 0.5, 0.75];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    None,
    Play,
    Back,
    Ahead,
    Mute,
    Loud,
    Speed,
    Save,
    Page,
    Full,
    Seek,
}

struct State {
    main: H,
    film: H,
    player: H,
    dpi: f32,
    url: String,
    page: String,
    title: String,
    /// Seconds.
    at: f64,
    len: f64,
    /// 0 nothing yet, 1 stopped, 2 playing, 3 paused.
    state: i32,
    ended: bool,
    loud: f32,
    mute: bool,
    speed: usize,
    hot: Act,
    drag: Act,
    /// Said in place of the picture.
    word: String,
    /// Style and place to go back to from full screen.
    full: Option<(isize, RECT)>,
    /// Ticks since the mouse last moved.
    still: u32,
}

pub static OPEN: AtomicIsize = AtomicIsize::new(0);
thread_local!(static S: RefCell<Option<State>> = const { RefCell::new(None) });

fn st<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    S.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

// ---- hearing from the engine

#[repr(C)]
struct Ear(*const [*const c_void; 4]);
fn is(a: &GUID, b: &GUID) -> bool {
    (a.0, a.1, a.2, a.3) == (b.0, b.1, b.2, b.3)
}
unsafe extern "system" fn same(me: H, what: *const GUID, out: *mut H) -> i32 {
    let ok = is(&*what, &INOTIFY) || is(&*what, &IUNKNOWN);
    *out = if ok { me } else { null_mut() };
    if ok { 0 } else { 0x8000_4002u32 as i32 }
}
unsafe extern "system" fn count(_: H) -> u32 {
    1
}
/// Comes on threads of the engine's own.
unsafe extern "system" fn heard(_: H, event: u32, a: usize, b: u32) -> i32 {
    // Time ticking by isn't news.
    if event != 18 {
        PostMessageW(OPEN.load(SeqCst) as H, EVENT, event as usize, if event == 5 { (b as isize) << 8 | a as isize & 255 } else { 0 });
    }
    0
}
struct Table([*const c_void; 4]);
// SAFETY: four functions that touch nothing but the message queue, and a pointer to them; never freed.
unsafe impl Sync for Table {}
unsafe impl Sync for Ear {}
static TABLE: Table = Table([same as *const c_void, count as *const c_void, count as *const c_void, heard as *const c_void]);
static EAR: Ear = Ear(&TABLE.0);

// ---- telling it what to do

type Plain = unsafe extern "system" fn(H) -> i32;

impl State {
    fn alive(&self) -> bool {
        !self.player.is_null()
    }
    unsafe fn call(&self, slot: usize) {
        if self.alive() {
            method::<Plain>(self.player, slot)(self.player);
        }
    }
    /// A moment in seconds; nothing while it isn't known.
    unsafe fn time(&self, slot: usize) -> f64 {
        let t = if self.alive() { method::<unsafe extern "system" fn(H) -> f64>(self.player, slot)(self.player) } else { 0.0 };
        if t.is_finite() { t.max(0.0) } else { 0.0 }
    }
    unsafe fn set(&self, slot: usize, v: f64) {
        if self.alive() {
            method::<unsafe extern "system" fn(H, f64) -> i32>(self.player, slot)(self.player, v);
        }
    }
    /// Fit the picture to its window.
    unsafe fn fit(&self) {
        let mut ex = null_mut();
        if self.alive() && method::<unsafe extern "system" fn(H, *const GUID, *mut H) -> i32>(self.player, 0)(self.player, &IENGINE_EX, &mut ex) >= 0 {
            let mut r = RECT::default();
            GetClientRect(self.film, &mut r);
            let black = 0xFF00_0000u32;
            method::<unsafe extern "system" fn(H, *const c_void, *const RECT, *const u32) -> i32>(ex, 47)(ex, null(), &r, &black);
            release(ex);
        }
    }
    unsafe fn seek(&mut self, to: f64) {
        let to = to.clamp(0.0, (self.len - 0.2).max(0.0));
        self.at = to;
        self.ended = false;
        self.set(17, to);
    }
    unsafe fn sound(&self) {
        if self.alive() {
            self.set(37, (self.loud * self.loud) as f64);
            method::<unsafe extern "system" fn(H, i32) -> i32>(self.player, 35)(self.player, self.mute as i32);
        }
    }
    unsafe fn toggle(&mut self) {
        if self.state == 2 && !self.ended {
            self.call(33);
        } else {
            if self.ended {
                self.seek(0.0);
            }
            self.call(32);
        }
    }

    /// Where everything on the bar is, left to right.
    fn places(&self, w: i32, h: i32) -> Vec<(Act, Px)> {
        let k = |v: f32| (v * self.dpi).round() as i32;
        let top = h - k(BAR);
        let (y, s) = (top + k(42.0), k(38.0));
        let mut out = vec![(Act::Seek, Px(k(16.0), top + k(8.0), w - k(16.0), top + k(34.0)))];
        let mut x = k(12.0);
        for (a, cw) in [(Act::Back, 38.0), (Act::Play, 52.0), (Act::Ahead, 38.0), (Act::Mute, 38.0), (Act::Loud, 92.0)] {
            out.push((a, Px(x, y, x + k(cw), y + s)));
            x += k(cw + 6.0);
        }
        let mut x = w - k(12.0);
        for (a, cw) in [(Act::Full, 38.0), (Act::Save, 62.0), (Act::Page, 106.0), (Act::Speed, 56.0)] {
            x -= k(cw);
            out.push((a, Px(x, y, x + k(cw), y + s)));
            x -= k(6.0);
        }
        out
    }
}

/// Open a film, in the player that's already there if there is one.
pub fn open(main: H, film: &str, page: &str, title: &str, quiet: bool) {
    unsafe {
        let mut h = OPEN.load(SeqCst) as H;
        if h.is_null() {
            h = make(main, quiet);
        }
        if h.is_null() {
            return;
        }
        let old = st(|s| {
            let old = std::mem::replace(&mut s.player, null_mut());
            (s.url, s.page, s.title) = (film.into(), page.into(), title.into());
            (s.at, s.len, s.state, s.ended, s.speed) = (0.0, 0.0, 0, false, 0);
            s.mute |= quiet;
            s.word = "Opening...".into();
            (old, s.film)
        });
        let Some((old, area)) = old else { return };
        done(old);
        SetWindowTextW(h, wide(&format!("{title} - pwb player")).as_ptr());
        let (r, p) = relay::address(film, page).map_or((-1, null_mut()), |u| engine(&u, area));
        st(|s| {
            if r < 0 {
                s.word = failed(r);
            } else {
                s.player = p;
                s.sound();
            }
        });
        InvalidateRect(area, null(), 0);
        InvalidateRect(h, null(), 0);
        if !quiet {
            ShowWindow(h, 9);
            SetForegroundWindow(h);
            SetFocus(h);
        }
    }
}

/// The graphics card, for decoding and for sizing the picture; without it both fall to the processor, and look it.
unsafe fn graphics() -> H {
    static G: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *G.get_or_init(|| {
        let (mut device, mut m, mut threads, mut token) = (null_mut(), null_mut(), null_mut(), 0);
        // A real card, with video, and drawing that mixes with windows.
        if D3D11CreateDevice(null_mut(), 1, null_mut(), 0x820, null(), 0, 7, &mut device, null_mut(), null_mut()) < 0 {
            return 0;
        }
        if method::<unsafe extern "system" fn(H, *const GUID, *mut H) -> i32>(device, 0)(device, &ITHREADS, &mut threads) >= 0 {
            method::<unsafe extern "system" fn(H, i32) -> i32>(threads, 5)(threads, 1);
            release(threads);
        }
        if MFCreateDXGIDeviceManager(&mut token, &mut m) >= 0 && method::<unsafe extern "system" fn(H, H, u32) -> i32>(m, 7)(m, device, token) < 0 {
            release(m);
            m = null_mut();
        }
        release(device);
        m as usize
    }) as H
}

/// Windows' media engine, drawing in this window, on its way to playing this address.
unsafe fn engine(address: &str, area: H) -> (i32, H) {
    let (mut all, mut a, mut p) = (null_mut(), null_mut(), null_mut());
    let mut r = MFStartup(0x0002_0070, 0);
    if r >= 0 {
        r = CoCreateInstance(&ENGINES, null_mut(), 1, &IENGINES, &mut all);
    }
    if r >= 0 {
        r = MFCreateAttributes(&mut a, 3);
    }
    if r >= 0 {
        method::<unsafe extern "system" fn(H, *const GUID, *const Ear) -> i32>(a, 27)(a, &CALLBACK, &EAR);
        method::<unsafe extern "system" fn(H, *const GUID, u64) -> i32>(a, 22)(a, &WINDOW, area as u64);
        let g = graphics();
        if !g.is_null() {
            method::<unsafe extern "system" fn(H, *const GUID, H) -> i32>(a, 27)(a, &GRAPHICS, g);
        }
        r = method::<unsafe extern "system" fn(H, u32, H, *mut H) -> i32>(all, 3)(all, 0, a, &mut p);
    }
    if r >= 0 {
        method::<unsafe extern "system" fn(H, i32) -> i32>(p, 29)(p, 1);
        let s = SysAllocString(wide(address).as_ptr());
        r = method::<unsafe extern "system" fn(H, *const u16) -> i32>(p, 6)(p, s);
        SysFreeString(s);
    }
    release(a);
    release(all);
    if r < 0 {
        done(p);
        p = null_mut();
    }
    (r, p)
}

fn failed(r: i32) -> String {
    let why = match r as u32 {
        0xC00D_36C4 | 0xC00D_5212 | 0xC00D_36B4 => "Windows doesn't have what it takes to play this kind of video.",
        0xC00D_001A | 0x8007_0002 | 0xC00D_2EE7 | 0xC00D_0035 => "The site wouldn't hand over this video.",
        _ => "This video wouldn't play.",
    };
    format!("{why}  Press Save to keep a copy, or Page to see where it came from.  ({:08X})", r as u32)
}

unsafe fn done(p: H) {
    if !p.is_null() {
        method::<Plain>(p, 42)(p);
        release(p);
    }
}

unsafe fn make(main: H, quiet: bool) -> H {
    let inst = GetModuleHandleW(null());
    for (name, run, back) in [("pwb-player", window as WndProc, null_mut()), ("pwb-film", film_window as WndProc, null_mut())] {
        let class = wide(name);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // Redraw on resize; hear double clicks.
            style: 3 | 8,
            lpfnWndProc: run,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: super::icon(),
            hCursor: LoadCursorW(null_mut(), 32512 as *const u16),
            hbrBackground: back,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        });
    }
    let dpi = if main.is_null() { GetDpiForSystem() } else { GetDpiForWindow(main) } as f32 / 96.0;
    // Children are left out when the bar is painted.
    let h = CreateWindowExW(0, wide("pwb-player").as_ptr(), wide("pwb player").as_ptr(), 0x02CF_0000, i32::MIN, i32::MIN, (960.0 * dpi) as i32, (680.0 * dpi) as i32, null_mut(), null_mut(), inst, null());
    if h.is_null() {
        return h;
    }
    let film = CreateWindowExW(0, wide("pwb-film").as_ptr(), null(), 0x5000_0000, 0, 0, 10, 10, h, null_mut(), inst, null());
    S.with(|s| {
        *s.borrow_mut() = Some(State {
            main,
            film,
            player: null_mut(),
            dpi,
            url: String::new(),
            page: String::new(),
            title: String::new(),
            at: 0.0,
            len: 0.0,
            state: 0,
            ended: false,
            loud: 0.8,
            mute: false,
            speed: 0,
            hot: Act::None,
            drag: Act::None,
            word: String::new(),
            full: None,
            still: 0,
        })
    });
    OPEN.store(h as isize, SeqCst);
    arrange(h);
    SetTimer(h, 1, 200, null());
    ShowWindow(h, if quiet { 4 } else { 1 });
    h
}

unsafe fn arrange(h: H) {
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let Some((film, bar)) = st(|s| (s.film, if s.full.is_some() && s.still > 12 { 0 } else { (BAR * s.dpi).round() as i32 })) else { return };
    SetWindowPos(film, null_mut(), 0, 0, r.right, (r.bottom - bar).max(1), 0x14);
    st(|s| s.fit());
    InvalidateRect(h, null(), 0);
}

unsafe fn fullscreen(h: H) {
    let Some(was) = st(|s| s.full.take()) else { return };
    match was {
        Some((style, r)) => {
            SetWindowLongPtrW(h, -16, style);
            SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, 0x24);
        }
        None => {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r);
            let style = GetWindowLongPtrW(h, -16);
            let mut m = [40u32, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            GetMonitorInfoW(MonitorFromWindow(h, 2), m.as_mut_ptr());
            let m = m.map(|v| v as i32);
            st(|s| (s.full, s.still) = (Some((style, r)), 0));
            // Without its frame, over the whole screen.
            SetWindowLongPtrW(h, -16, style & !0x00CF_0000);
            SetWindowPos(h, null_mut(), m[1], m[2], m[3] - m[1], m[4] - m[2], 0x24);
        }
    }
    arrange(h);
}

unsafe fn act(h: H, a: Act) {
    match a {
        Act::Full => return fullscreen(h),
        Act::Save | Act::Page => {
            let Some((main, url, page, title)) = st(|s| (s.main, s.url.clone(), s.page.clone(), s.title.clone())) else { return };
            super::with(|b| if a == Act::Save { b.take_from(vec![url], page, title) } else { b.show_film(&page, &url) });
            if a == Act::Page {
                st(|s| if s.state == 2 { s.call(33) });
                ShowWindow(main, 9);
                SetForegroundWindow(main);
            }
        }
        _ => {
            st(|s| match a {
                Act::Play => s.toggle(),
                Act::Back => s.seek(s.at - 10.0),
                Act::Ahead => s.seek(s.at + 30.0),
                Act::Mute => {
                    s.mute = !s.mute;
                    s.sound();
                }
                Act::Speed => {
                    s.speed = (s.speed + 1) % SPEEDS.len();
                    s.set(24, SPEEDS[s.speed] as f64);
                }
                _ => {}
            });
        }
    }
    InvalidateRect(h, null(), 0);
}

/// The mouse is on a slider.
unsafe fn slide(h: H, x: i32, let_go: bool) {
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    st(|s| {
        let Some(p) = s.places(r.right, r.bottom).into_iter().find(|p| p.0 == s.drag).map(|p| p.1) else { return };
        let pad = (10.0 * s.dpi) as i32;
        let pad = if s.drag == Act::Loud { pad } else { 0 };
        let k = ((x - p.0 - pad) as f32 / (p.2 - p.0 - 2 * pad).max(1) as f32).clamp(0.0, 1.0);
        if s.drag == Act::Loud {
            (s.loud, s.mute) = (k, false);
            s.sound();
        } else if let_go {
            s.seek(k as f64 * s.len);
        } else {
            s.at = k as f64 * s.len;
        }
    });
    InvalidateRect(h, null(), 0);
}

unsafe fn key(h: H, k: usize) -> bool {
    match k {
        0x20 | 0x4B => act(h, Act::Play),
        0x25 | 0x4A => act(h, Act::Back),
        0x27 | 0x4C => act(h, Act::Ahead),
        0x26 | 0x28 => {
            st(|s| {
                (s.loud, s.mute) = ((s.loud + if k == 0x26 { 0.1 } else { -0.1 }).clamp(0.0, 1.0), false);
                s.sound();
            });
            InvalidateRect(h, null(), 0);
        }
        0x4D => act(h, Act::Mute),
        0x53 => act(h, Act::Save),
        0x46 | 0x7A => act(h, Act::Full),
        0x1B if st(|s| s.full.is_some()) == Some(true) => act(h, Act::Full),
        0x1B => {
            PostMessageW(h, 0x10, 0, 0);
        }
        _ => return false,
    }
    true
}

unsafe fn paint(h: H, target: H) {
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    st(|s| {
        let (w, bar) = (r.right, (BAR * s.dpi).round() as i32);
        let top = r.bottom - bar;
        if w <= 0 || bar <= 0 {
            return;
        }
        let info = BITMAPINFO { biSize: 40, biWidth: w, biHeight: -bar, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let (dc, mut bits) = (CreateCompatibleDC(null_mut()), null_mut());
        let bmp = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
        if bits.is_null() {
            DeleteDC(dc);
            return;
        }
        let old = SelectObject(dc, bmp);
        {
            let mut c = Canvas { w, h: bar, px: std::slice::from_raw_parts_mut(bits as *mut u32, (w * bar) as usize) };
            let all = Px(0, 0, w, bar);
            c.fill(all, all, BG, 0.0);
            let k = |v: f32| (v * s.dpi).round() as i32;
            let mut gdi = Gdi::new(s.dpi, Arc::default());
            let icons = Font { family: "Segoe Fluent Icons, Segoe MDL2 Assets".into(), size10: 170, weight: 400, italic: false, space10: 0 };
            let words = Font { family: "Segoe UI".into(), size10: 130, weight: 600, italic: false, space10: 0 };
            let small = Font { family: "Segoe UI".into(), size10: 130, weight: 400, italic: false, space10: 0 };
            let text = |gdi: &mut Gdi, t: &str, f: &Font, color: Rgba, x: i32, p: Px| {
                GdiFlush();
                let (up, down) = gdi.vertical(f);
                let y = (p.1 + p.3) / 2 - ((up + down) * s.dpi / 2.0) as i32;
                gdi.draw(dc, t, f, color, x, y, RECT { left: p.0, top: p.1, right: p.2, bottom: p.3 });
                GdiFlush();
            };
            let (mut left, mut right) = (0, w);
            for (a, p) in s.places(w, r.bottom) {
                let p = Px(p.0, p.1 - top, p.2, p.3 - top);
                let hot = s.hot == a || s.drag == a;
                let track = |c: &mut Canvas, p: Px, at: f32| {
                    let (y, t) = ((p.1 + p.3) / 2, k(if hot { 3.0 } else { 2.0 }));
                    let x = p.0 + ((p.2 - p.0) as f32 * at.clamp(0.0, 1.0)) as i32;
                    c.fill(Px(p.0, y - t, p.2, y + t), all, Rgba(74, 66, 56, 255), t as f32);
                    c.fill(Px(p.0, y - t, x, y + t), all, BRASS, t as f32);
                    let d = k(if hot { 8.0 } else { 6.0 });
                    c.fill(Px(x - d, y - d, x + d, y + d), all, BRASS, d as f32);
                };
                if a == Act::Seek {
                    track(&mut c, p, if s.len > 0.0 { (s.at / s.len) as f32 } else { 0.0 });
                    continue;
                }
                if a == Act::Loud {
                    track(&mut c, Px(p.0 + k(10.0), p.1, p.2 - k(10.0), p.3), if s.mute { 0.0 } else { s.loud });
                    left = p.2;
                    continue;
                }
                let main = a == Act::Play;
                if main {
                    c.fill(p, all, if hot { Rgba(236, 202, 136, 255) } else { BRASS }, s.dpi * 8.0);
                } else if hot {
                    c.fill(p, all, Rgba(255, 255, 255, 30), s.dpi * 6.0);
                }
                let (t, f) = match a {
                    Act::Play => (if s.state == 2 && !s.ended { "\u{E769}" } else { "\u{E768}" }.to_string(), &icons),
                    Act::Back => ("\u{ED3C}".into(), &icons),
                    Act::Ahead => ("\u{ED3D}".into(), &icons),
                    Act::Mute => (if s.mute || s.loud == 0.0 { "\u{E74F}" } else { "\u{E767}" }.into(), &icons),
                    Act::Full => (if s.full.is_some() { "\u{E73F}" } else { "\u{E740}" }.into(), &icons),
                    Act::Speed => (format!("{}x", SPEEDS[s.speed]), &words),
                    Act::Save => ("Save".into(), &words),
                    _ => ("Go to page".into(), &words),
                };
                let tw = (gdi.width(&t, f) * s.dpi) as i32;
                text(&mut gdi, &t, f, if main { BG } else if f == &words { BRASS } else { INK }, (p.0 + p.2 - tw) / 2, p);
                if a == Act::Speed {
                    right = p.0;
                }
            }
            // The time after the volume; the traffic before the speed.
            let row = Px(0, k(42.0), w, k(80.0));
            let t = format!("{} / {}", clock(s.at as u64), if s.len > 0.0 { clock(s.len as u64) } else { "-:--".into() });
            let tw = (gdi.width(&t, &small) * s.dpi) as i32;
            if left + tw + k(20.0) < right {
                text(&mut gdi, &t, &small, INK, left + k(10.0), row);
                let m = net::meter();
                let mw = (gdi.width(&m, &small) * s.dpi) as i32;
                if !m.is_empty() && left + tw + mw + k(44.0) < right {
                    text(&mut gdi, &m, &small, DIM, right - mw - k(14.0), row);
                }
            }
        }
        GdiFlush();
        BitBlt(target, 0, top, w, bar, dc, 0, 0, 0x00CC_0020);
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    });
}

/// The picture itself.
unsafe extern "system" fn film_window(h: H, m: u32, w: usize, l: isize) -> isize {
    let up = GetParent(h);
    match m {
        0x14 => return 1,
        0x0F => {
            let mut p = std::mem::zeroed::<PAINTSTRUCT>();
            let dc = BeginPaint(h, &mut p);
            let (player, word, dpi) = st(|s| (s.player, s.word.clone(), s.dpi)).unwrap_or((null_mut(), String::new(), 1.0));
            if word.is_empty() && !player.is_null() {
                st(|s| s.fit());
            } else {
                let mut r = RECT::default();
                GetClientRect(h, &mut r);
                let b = CreateSolidBrush(0);
                FillRect(dc, &r, b);
                DeleteObject(b);
                let mut gdi = Gdi::new(dpi, Arc::default());
                let f = Font { family: "Segoe UI".into(), size10: 150, weight: 400, italic: false, space10: 0 };
                // One sentence to a line.
                for (i, t) in word.split("  ").enumerate() {
                    let tw = (gdi.width(t, &f) * dpi) as i32;
                    gdi.draw(dc, t, &f, INK, ((r.right - tw) / 2).max(8), r.bottom / 2 + ((i as f32 * 26.0 - 26.0) * dpi) as i32, r);
                }
            }
            EndPaint(h, &p);
            return 0;
        }
        0x0201 => {
            SetFocus(up);
            return 0;
        }
        0x0202 => {
            act(up, Act::Play);
            return 0;
        }
        // The second click of a double click: undo the pause its first one made.
        0x0203 => {
            act(up, Act::Full);
            return 0;
        }
        0x0200 => {
            woken(up, l);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

/// The mouse moved: in full screen, that brings the bar back.
unsafe fn woken(h: H, l: isize) {
    thread_local!(static LAST: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });
    // Windows also sends a move when only the window under the mouse changed.
    if LAST.with(|x| x.replace(l)) != l && st(|s| std::mem::replace(&mut s.still, 0) > 12 && s.full.is_some()) == Some(true) {
        arrange(h);
    }
}

unsafe extern "system" fn window(h: H, m: u32, w: usize, l: isize) -> isize {
    let point = || ((l & 0xFFFF) as i16 as i32, (l >> 16 & 0xFFFF) as i16 as i32);
    let under = |x: i32, y: i32| {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        st(|s| s.places(r.right, r.bottom).into_iter().find(|(_, p)| x >= p.0 && x < p.2 && y >= p.1 && y < p.3).map(|p| p.0)).flatten().unwrap_or(Act::None)
    };
    match m {
        0x05 if w != 1 => arrange(h),
        0x02E0 => {
            st(|s| s.dpi = (w & 0xFFFF) as f32 / 96.0);
            let r = &*(l as *const RECT);
            SetWindowPos(h, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, 0x14);
            arrange(h);
        }
        0x24 => {
            *(l as *mut POINT).add(3) = POINT { x: 620, y: 360 };
            return 0;
        }
        0x14 => return 1,
        0x0F => {
            let mut p = std::mem::zeroed::<PAINTSTRUCT>();
            let dc = BeginPaint(h, &mut p);
            paint(h, dc);
            EndPaint(h, &p);
            return 0;
        }
        0x0113 => {
            let hide = st(|s| {
                s.still += 1;
                if s.alive() {
                    let ask = |slot| method::<unsafe extern "system" fn(H) -> i32>(s.player, slot)(s.player) & 0xFFFF;
                    let (ready, paused, ended) = (ask(14), ask(20), ask(27));
                    s.state = if ready == 0 { 0 } else if paused != 0 { 3 } else { 2 };
                    s.ended = ended != 0;
                    if s.drag != Act::Seek && ready > 0 {
                        s.at = s.time(16);
                    }
                    s.len = s.time(19);
                }
                s.full.is_some() && s.still == 13 && s.state == 2
            });
            if hide == Some(true) {
                arrange(h);
            }
            InvalidateRect(h, null(), 0);
            return 0;
        }
        EVENT => {
            let area = st(|s| {
                match w {
                    // It knows the film's shape, or has its first picture.
                    10 | 13 | 1009 => {
                        s.word.clear();
                        s.sound();
                        s.set(24, SPEEDS[s.speed] as f64);
                        s.fit();
                    }
                    5 => {
                        let (kind, code) = (l & 255, (l >> 8) as i32);
                        s.word = failed(if code == 0 && kind == 4 { 0xC00D_36C4u32 as i32 } else { code });
                    }
                    _ => {}
                }
                s.film
            });
            if let Some(a) = area {
                InvalidateRect(a, null(), 0);
            }
            return 0;
        }
        0x0200 => {
            let (x, y) = point();
            woken(h, l);
            if st(|s| s.drag != Act::None) == Some(true) {
                slide(h, x, false);
            } else {
                let a = under(x, y);
                if st(|s| std::mem::replace(&mut s.hot, a) != a) == Some(true) {
                    InvalidateRect(h, null(), 0);
                }
            }
            return 0;
        }
        0x0201 | 0x0203 => {
            SetFocus(h);
            let (x, y) = point();
            match under(x, y) {
                a @ (Act::Seek | Act::Loud) => {
                    st(|s| s.drag = a);
                    SetCapture(h);
                    slide(h, x, false);
                }
                Act::None => {}
                a => act(h, a),
            }
            return 0;
        }
        0x0202 => {
            if st(|s| s.drag != Act::None) == Some(true) {
                slide(h, point().0, true);
                st(|s| s.drag = Act::None);
                ReleaseCapture();
            }
            return 0;
        }
        0x020A => {
            key(h, if (w >> 16) as i16 > 0 { 0x26 } else { 0x28 });
            return 0;
        }
        0x0100 if key(h, w) => return 0,
        0x02 => {
            OPEN.store(0, SeqCst);
            KillTimer(h, 1);
            // Taken out first: shutting it down runs messages.
            let p = S.with(|s| s.borrow_mut().take()).map(|s| s.player);
            done(p.unwrap_or(null_mut()));
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

/// For `pwb film`: seconds in, seconds long, state, and anything said in place of the picture.
pub fn report() -> (f64, f64, i32, String) {
    st(|s| (s.at, s.len, s.state, s.word.clone())).unwrap_or_default()
}

/// For `pwb film`: press a button by its place on the bar, the way a mouse would.
pub fn press(name: &str) {
    unsafe {
        let h = OPEN.load(SeqCst) as H;
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let spot = st(|s| s.places(r.right, r.bottom).into_iter().find(|p| format!("{:?}", p.0) == name)).flatten();
        if let Some((a, p)) = spot {
            // Sliders: two thirds along.
            let x = if a == Act::Seek { p.0 + (p.2 - p.0) * 2 / 3 } else { (p.0 + p.2) / 2 };
            let l = ((p.1 + p.3) / 2 << 16 | x) as isize;
            SendMessageW(h, 0x0201, 1, l);
            SendMessageW(h, 0x0202, 0, l);
        }
    }
}
