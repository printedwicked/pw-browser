//! Films inside a page: one of Windows' media engines for each, its frames handed over as pictures, so the page's own
//! buttons and words can lie on top. A script may give it an address, or feed it piece by piece (Media Source).

use super::ffi::*;
use super::relay;
use crate::raster::Bitmap;
use crate::web::{Ask, Player};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(v: u32, f: u32) -> i32;
    fn MFCreateAttributes(out: *mut H, n: u32) -> i32;
    fn MFCreateAsyncResult(object: H, callback: H, state: H, out: *mut H) -> i32;
    fn MFInvokeCallback(r: H) -> i32;
}
#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
}

const ENGINES: GUID = GUID(0xb44392da, 0x499b, 0x446b, [0xa4, 0xcb, 0x00, 0x5f, 0xea, 0xd0, 0xe6, 0xd5]);
const IENGINES: GUID = GUID(0xc56156c6, 0xea5b, 0x48a5, [0x9d, 0xf8, 0xfb, 0xe0, 0x35, 0xd0, 0x92, 0x9e]);
const CALLBACK: GUID = GUID(0xc60381b8, 0x83a4, 0x41f8, [0xa3, 0xd0, 0xde, 0x05, 0x07, 0x68, 0x49, 0xa9]);
const EXTENSION: GUID = GUID(0x3109fd46, 0x060d, 0x4b62, [0x8d, 0xcf, 0xfa, 0xff, 0x81, 0x13, 0x18, 0xd2]);
const FORMAT: GUID = GUID(0x5066893c, 0x8cf9, 0x42bc, [0x8b, 0x8a, 0x47, 0x22, 0x12, 0xe5, 0x27, 0x26]);
const FEED_CALLBACK: GUID = GUID(0x9063a7c0, 0x42c5, 0x4ffd, [0xa8, 0xa8, 0x6f, 0xcf, 0x9e, 0xa3, 0xd0, 0x0c]);
const IUNKNOWN: GUID = GUID(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const INOTIFY: GUID = GUID(0xfee7c112, 0xe776, 0x42b5, [0x9b, 0xbf, 0x00, 0x48, 0x52, 0x4e, 0x2b, 0xd5]);
const IEXTENSION: GUID = GUID(0x2f69d622, 0x20b5, 0x41e9, [0xaf, 0xdf, 0x89, 0xce, 0xd1, 0xdd, 0xa0, 0x4e]);
const IFEED_NOTIFY: GUID = GUID(0xa7901327, 0x05dd, 0x4469, [0xa7, 0xb7, 0x0e, 0x01, 0x97, 0x9e, 0x36, 0x1d]);
const IPART_NOTIFY: GUID = GUID(0x87e47623, 0x2ceb, 0x45d6, [0x9b, 0x88, 0xd8, 0x52, 0x0c, 0x4d, 0xcb, 0xbc]);
const IMODE: GUID = GUID(0x19666fb4, 0xbabe, 0x4c55, [0xbc, 0x03, 0x0a, 0x07, 0x4d, 0xa3, 0x7e, 0x2a]);
const PICTURES: GUID = GUID(0xcacaf262, 0x9370, 0x4615, [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a]);
const IPICTURES: GUID = GUID(0xec5ec8a9, 0xc395, 0x4314, [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70]);
const BGRA: GUID = GUID(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0f]);

type Plain = unsafe extern "system" fn(H) -> i32;
type Num = unsafe extern "system" fn(H) -> f64;
type SetNum = unsafe extern "system" fn(H, f64) -> i32;
type SetInt = unsafe extern "system" fn(H, i32) -> i32;
type Words = unsafe extern "system" fn(H, *const u16) -> i32;
type Pair = unsafe extern "system" fn(H, *mut u32, *mut u32) -> i32;
type SetObject = unsafe extern "system" fn(H, *const GUID, *const Told) -> i32;

// ---- what the engine calls back

/// One object handed to Windows. It counts who holds it and frees itself.
#[repr(C)]
struct Told {
    table: *const *const c_void,
    refs: AtomicU32,
    kind: GUID,
    tx: Sender<Ask>,
    node: usize,
    serial: u32,
    /// Added to the number of what happened.
    base: u32,
    /// Which turn at appending this is, so news of one that was called off isn't taken for the next one's.
    turn: Arc<AtomicU32>,
    /// The feed, for the object that gives it to the engine.
    feed: usize,
}
struct Table<const N: usize>([*const c_void; N]);
// SAFETY: tables of functions, never written to.
unsafe impl<const N: usize> Sync for Table<N> {}
static HEARS: Table<4> = Table([same as _, hold as _, let_go as _, heard as _]);
static FINDS: Table<7> = Table([same as _, hold as _, let_go as _, can as _, begin as _, nothing as _, end as _]);
static FED: Table<6> = Table([same as _, hold as _, let_go as _, news::<1> as _, news::<2> as _, news::<3> as _]);
static PART: Table<8> = Table([same as _, hold as _, let_go as _, news::<0> as _, news::<1> as _, news::<2> as _, news::<3> as _, news::<4> as _]);

unsafe extern "system" fn same(me: H, what: *const GUID, out: *mut H) -> i32 {
    let (a, b) = (&*what, &(*(me as *const Told)).kind);
    let is = |a: &GUID, b: &GUID| (a.0, a.1, a.2, a.3) == (b.0, b.1, b.2, b.3);
    if is(a, b) || is(a, &IUNKNOWN) {
        hold(me);
        *out = me;
        0
    } else {
        *out = null_mut();
        0x8000_4002u32 as i32
    }
}
unsafe extern "system" fn hold(me: H) -> u32 {
    (*(me as *const Told)).refs.fetch_add(1, SeqCst) + 1
}
unsafe extern "system" fn let_go(me: H) -> u32 {
    let left = (*(me as *const Told)).refs.fetch_sub(1, SeqCst) - 1;
    if left == 0 {
        let t = Box::from_raw(me as *mut Told);
        release(t.feed as H);
    }
    left
}
impl Told {
    fn say(&self, what: u32, x: f64) {
        let _ = self.tx.send(Ask::Media(self.node, self.serial, what, x));
    }
}
unsafe extern "system" fn heard(me: H, event: u32, a: usize, _: u32) -> i32 {
    (*(me as *const Told)).say(event, a as f64);
    0
}
/// The feed and its parts say only that something happened.
unsafe extern "system" fn news<const N: u32>(me: H) {
    let t = &*(me as *const Told);
    t.say(t.base + N, t.turn.load(SeqCst) as f64);
}
unsafe extern "system" fn can(_: H, _: i32, _: *const u16, out: *mut i32) -> i32 {
    *out = 2;
    0
}
/// The engine wants what's at the address: the feed itself is that.
unsafe extern "system" fn begin(me: H, _: *const u16, _: H, kind: i32, cookie: *mut H, callback: H, state: H) -> i32 {
    if !cookie.is_null() {
        *cookie = null_mut();
    }
    if kind != 0 {
        return 0x8000_4001u32 as i32;
    }
    let mut r = null_mut();
    let e = MFCreateAsyncResult((*(me as *const Told)).feed as H, callback, state, &mut r);
    let e = if e >= 0 { MFInvokeCallback(r) } else { e };
    release(r);
    e
}
unsafe extern "system" fn nothing(_: H, _: H) -> i32 {
    0
}
unsafe extern "system" fn end(_: H, r: H, out: *mut H) -> i32 {
    method::<unsafe extern "system" fn(H, *mut H) -> i32>(r, 6)(r, out)
}

unsafe fn add_ref(o: H) {
    method::<unsafe extern "system" fn(H) -> u32>(o, 1)(o);
}
/// Something of Windows' that wants a string of its own kind.
unsafe fn with_words<R>(t: &str, f: impl FnOnce(*const u16) -> R) -> R {
    let s = SysAllocString(wide(t).as_ptr());
    let r = f(s);
    SysFreeString(s);
    r
}

unsafe fn factory() -> H {
    let mut f = null_mut();
    CoInitializeEx(null(), 0);
    if MFStartup(0x0002_0070, 0) >= 0 {
        CoCreateInstance(&ENGINES, null_mut(), 1, &IENGINES, &mut f);
    }
    f
}

/// Can a page feed this kind in? Kept, since players ask about dozens.
pub fn playable(kind: &str) -> bool {
    static FEED: Mutex<Option<usize>> = Mutex::new(None);
    let Ok(mut feed) = FEED.lock() else { return false };
    unsafe {
        let f = *feed.get_or_insert_with(|| {
            let (all, mut a, mut feed) = (factory(), null_mut(), null_mut());
            if !all.is_null() && MFCreateAttributes(&mut a, 1) >= 0 {
                // It is only made for someone who listens, so nobody does.
                let (tx, _) = std::sync::mpsc::channel();
                let t = Box::into_raw(Box::new(Told { table: FED.0.as_ptr(), refs: AtomicU32::new(1), kind: IFEED_NOTIFY, tx, node: 0, serial: 0, base: 2000, turn: Arc::default(), feed: 0 }));
                method::<SetObject>(a, 27)(a, &FEED_CALLBACK, t);
                let_go(t as H);
                method::<unsafe extern "system" fn(H, u32, H, *mut H) -> i32>(all, 6)(all, 0, a, &mut feed);
            }
            release(a);
            release(all);
            feed as usize
        }) as H;
        !f.is_null() && with_words(kind, |k| method::<Words>(f, 11)(f, k)) != 0
    }
}

struct Part {
    buffer: H,
    turn: Arc<AtomicU32>,
}
pub struct Film {
    engine: H,
    feed: H,
    parts: Vec<Part>,
    tx: Sender<Ask>,
    node: usize,
    serial: u32,
    stop: Arc<AtomicBool>,
    pump: Option<std::thread::JoinHandle<()>>,
    /// How large it's shown, in the screen's pixels: width above, height below.
    room: Arc<AtomicU64>,
    seen: Arc<AtomicBool>,
    last: Arc<Mutex<Option<Arc<Bitmap>>>>,
    scale: f32,
}

/// Where frames go: to the window, unless it's still busy with the one before.
pub type Show = Box<dyn Fn(Arc<Bitmap>, Arc<AtomicBool>) + Send>;

pub fn film(node: usize, serial: u32, address: Option<&str>, page: &str, scale: f32, tx: Sender<Ask>, show: Show) -> Option<Film> {
    unsafe {
        let all = factory();
        if all.is_null() {
            return None;
        }
        let told = |table: *const *const c_void, kind, base, feed: H| {
            Box::into_raw(Box::new(Told { table, refs: AtomicU32::new(1), kind, tx: tx.clone(), node, serial, base, turn: Arc::default(), feed: feed as usize }))
        };
        let give = |a: H, k: &GUID, t: *mut Told| {
            method::<SetObject>(a, 27)(a, k, t);
            let_go(t as H);
        };
        let (mut a, mut feed, mut engine) = (null_mut(), null_mut(), null_mut());
        let mut ok = true;
        if address.is_none() {
            ok = MFCreateAttributes(&mut a, 1) >= 0;
            if ok {
                give(a, &FEED_CALLBACK, told(FED.0.as_ptr(), IFEED_NOTIFY, 2000, null_mut()));
                ok = method::<unsafe extern "system" fn(H, u32, H, *mut H) -> i32>(all, 6)(all, 0, a, &mut feed) >= 0;
            }
            release(a);
            a = null_mut();
        }
        if ok && MFCreateAttributes(&mut a, 3) >= 0 {
            give(a, &CALLBACK, told(HEARS.0.as_ptr(), INOTIFY, 0, null_mut()));
            // Frames as plain pixels, for this browser to place.
            method::<unsafe extern "system" fn(H, *const GUID, u32) -> i32>(a, 21)(a, &FORMAT, 87);
            if !feed.is_null() {
                add_ref(feed);
                give(a, &EXTENSION, told(FINDS.0.as_ptr(), IEXTENSION, 0, feed));
            }
            method::<unsafe extern "system" fn(H, u32, H, *mut H) -> i32>(all, 3)(all, 0, a, &mut engine);
        }
        release(a);
        release(all);
        if engine.is_null() {
            release(feed);
            return None;
        }
        let mut f = Film { engine, feed, parts: vec![], tx: tx.clone(), node, serial, stop: Arc::default(), pump: None, room: Arc::default(), seen: Arc::new(AtomicBool::new(true)), last: Arc::default(), scale };
        let at = match address {
            Some(u) => relay::address(u, page)?,
            None => "mse://pwb/feed".into(),
        };
        if with_words(&at, |s| method::<Words>(engine, 6)(engine, s)) < 0 {
            return None;
        }
        add_ref(engine);
        let (e, stop, room, seen, last) = (AtomicUsize::new(engine as usize), f.stop.clone(), f.room.clone(), f.seen.clone(), f.last.clone());
        f.pump = std::thread::Builder::new().name("film".into()).spawn(move || pump(e.into_inner() as H, &stop, &room, &seen, &last, show)).ok();
        Some(f)
    }
}

/// Take each frame as it falls due.
unsafe fn pump(engine: H, stop: &AtomicBool, room: &AtomicU64, seen: &AtomicBool, last: &Mutex<Option<Arc<Bitmap>>>, show: Show) {
    CoInitializeEx(null(), 0);
    let mut makes = null_mut();
    CoCreateInstance(&PICTURES, null_mut(), 1, &IPICTURES, &mut makes);
    let (mut target, mut size, mut any, mut was) = (null_mut(), (0u32, 0u32), false, 0u64);
    let free = Arc::new(AtomicBool::new(true));
    while !stop.load(SeqCst) && !makes.is_null() {
        let still = method::<Plain>(engine, 20)(engine) != 0;
        std::thread::sleep(Duration::from_millis(if still { 25 } else { 6 }));
        if !free.load(SeqCst) || !seen.load(SeqCst) {
            continue;
        }
        let mut at = 0i64;
        let fresh = method::<unsafe extern "system" fn(H, *mut i64) -> i32>(engine, 44)(engine, &mut at) == 0;
        any |= fresh;
        let shown = room.load(SeqCst);
        // Shown at another size while it stands still: the same frame again, sharp.
        if !fresh && !(any && shown != was) {
            continue;
        }
        was = shown;
        let (mut w, mut h) = (0u32, 0u32);
        method::<Pair>(engine, 40)(engine, &mut w, &mut h);
        if w == 0 || h == 0 {
            continue;
        }
        let want = fit((w, h), ((shown >> 32) as u32, shown as u32));
        if want != size {
            release(target);
            target = null_mut();
            size = want;
            method::<unsafe extern "system" fn(H, u32, u32, *const GUID, u32, *mut H) -> i32>(makes, 17)(makes, want.0, want.1, &BGRA, 2, &mut target);
        }
        if target.is_null() {
            continue;
        }
        let to = RECT { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 };
        if method::<unsafe extern "system" fn(H, H, *const f32, *const RECT, *const u32) -> i32>(engine, 43)(engine, target, null(), &to, null()) < 0 {
            continue;
        }
        let mut px = vec![0u32; size.0 as usize * size.1 as usize];
        if method::<unsafe extern "system" fn(H, *const RECT, u32, u32, *mut u8) -> i32>(target, 7)(target, null(), size.0 * 4, (px.len() * 4) as u32, px.as_mut_ptr() as _) < 0 {
            continue;
        }
        px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
        let b = Arc::new(Bitmap { w: size.0 as usize, h: size.1 as usize, px, art: None });
        if let Ok(mut l) = last.lock() {
            *l = Some(b.clone());
        }
        free.store(false, SeqCst);
        show(b, free.clone());
    }
    release(target);
    release(makes);
    release(engine);
}

/// As large as it's shown, but nothing silly; a film nobody has placed yet keeps its own size.
fn fit(own: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let (w, h) = (own.0 as f32, own.1 as f32);
    let k = if room.0 > 0 && room.1 > 0 { (room.0 as f32 / w).min(room.1 as f32 / h) } else { 1.0 };
    let k = k.min(2560.0 / w).min(1600.0 / h);
    (((w * k).round() as u32).max(2), ((h * k).round() as u32).max(2))
}

unsafe fn ranges(o: H, slot: usize) -> Vec<(f64, f64)> {
    let mut r = null_mut();
    if o.is_null() || method::<unsafe extern "system" fn(H, *mut H) -> i32>(o, slot)(o, &mut r) < 0 || r.is_null() {
        return vec![];
    }
    let n = method::<Plain>(r, 3)(r).clamp(0, 1000) as u32;
    let side = |slot, i| {
        let mut v = 0.0;
        method::<unsafe extern "system" fn(H, u32, *mut f64) -> i32>(r, slot)(r, i, &mut v);
        v
    };
    let out = (0..n).map(|i| (side(4, i), side(5, i))).collect();
    release(r);
    out
}

impl Film {
    /// A new turn at a part: news from before it no longer counts.
    fn turn(&self, i: usize) -> f64 {
        self.parts[i].turn.fetch_add(1, SeqCst) as f64 + 1.0
    }
    fn part(&self, i: f64) -> Option<H> {
        self.parts.get(i as usize).map(|p| p.buffer).filter(|b| !b.is_null())
    }
}

impl Player for Film {
    fn call(&mut self, what: &str, x: f64, y: f64, z: f64) -> f64 {
        unsafe {
            let (e, f) = (self.engine, self.feed);
            let yes = |slot| (method::<Plain>(e, slot)(e) != 0) as i32 as f64;
            let num = |slot| method::<Num>(e, slot)(e);
            let mut size = (0u32, 0u32);
            match what {
                "play" => method::<Plain>(e, 32)(e) as f64,
                "pause" => method::<Plain>(e, 33)(e) as f64,
                "paused" => yes(20),
                "ended" => yes(27),
                "seeking" => yes(15),
                "ready" => (method::<Plain>(e, 14)(e) & 0xFFFF) as f64,
                "network" => (method::<Plain>(e, 8)(e) & 0xFFFF) as f64,
                "time" => num(16),
                "seek" => method::<SetNum>(e, 17)(e, x) as f64,
                "length" => num(19),
                "rate" => method::<SetNum>(e, 24)(e, x) as f64,
                "loud" => method::<SetNum>(e, 37)(e, x.clamp(0.0, 1.0)) as f64,
                "mute" => method::<SetInt>(e, 35)(e, x as i32) as f64,
                "loop" => method::<SetInt>(e, 31)(e, x as i32) as f64,
                "width" | "height" => {
                    method::<Pair>(e, 40)(e, &mut size.0, &mut size.1);
                    (if what == "width" { size.0 } else { size.1 }) as f64
                }
                "room" => {
                    self.room.store(((x as f32 * self.scale).round() as u64) << 32 | (y as f32 * self.scale).round() as u64, SeqCst);
                    0.0
                }
                "seen" => {
                    self.seen.store(x != 0.0, SeqCst);
                    0.0
                }
                _ if f.is_null() => -1.0,
                "feed length" => method::<Num>(f, 6)(f),
                "set length" => method::<SetNum>(f, 7)(f, x) as f64,
                "finish" => method::<SetInt>(f, 10)(f, x as i32) as f64,
                _ => {
                    let Some(b) = self.part(x) else { return -1.0 };
                    match what {
                        "stop" => {
                            let t = self.turn(x as usize);
                            method::<Plain>(b, 13)(b);
                            t
                        }
                        "remove" => {
                            let t = self.turn(x as usize);
                            if method::<unsafe extern "system" fn(H, f64, f64) -> i32>(b, 14)(b, y, z) < 0 { 0.0 } else { t }
                        }
                        "drop" => {
                            self.turn(x as usize);
                            method::<unsafe extern "system" fn(H, H) -> i32>(f, 9)(f, b);
                            release(b);
                            self.parts[x as usize].buffer = null_mut();
                            0.0
                        }
                        "shift" => method::<SetNum>(b, 6)(b, y) as f64,
                        "from" => method::<SetNum>(b, 8)(b, y) as f64,
                        "to" => method::<SetNum>(b, 10)(b, y) as f64,
                        "shifted" => method::<Num>(b, 5)(b),
                        "order" => {
                            let mut m = null_mut();
                            if method::<unsafe extern "system" fn(H, *const GUID, *mut H) -> i32>(b, 0)(b, &IMODE, &mut m) >= 0 {
                                method::<SetInt>(m, 4)(m, y as i32);
                                release(m);
                            }
                            0.0
                        }
                        _ => -1.0,
                    }
                }
            }
        }
    }
    fn ranges(&self, which: i32) -> Vec<(f64, f64)> {
        unsafe {
            match which {
                -1 => ranges(self.engine, 11),
                -2 => ranges(self.engine, 26),
                -3 => ranges(self.engine, 25),
                i => self.part(i as f64).map_or(vec![], |b| ranges(b, 4)),
            }
        }
    }
    fn add(&mut self, kind: &str) -> i32 {
        if self.feed.is_null() {
            return -1;
        }
        let turn = Arc::new(AtomicU32::new(0));
        unsafe {
            let t = Box::into_raw(Box::new(Told { table: PART.0.as_ptr(), refs: AtomicU32::new(1), kind: IPART_NOTIFY, tx: self.tx.clone(), node: self.node, serial: self.serial, base: 3000 + self.parts.len() as u32 * 10, turn: turn.clone(), feed: 0 }));
            let mut buffer = null_mut();
            let r = with_words(kind, |k| method::<unsafe extern "system" fn(H, *const u16, *mut Told, *mut H) -> i32>(self.feed, 8)(self.feed, k, t, &mut buffer));
            let_go(t as H);
            if r < 0 || buffer.is_null() {
                return -1;
            }
            self.parts.push(Part { buffer, turn });
        }
        self.parts.len() as i32 - 1
    }
    fn append(&mut self, i: usize, data: &[u8]) -> f64 {
        let Some(b) = self.part(i as f64) else { return 0.0 };
        let t = self.turn(i);
        if unsafe { method::<unsafe extern "system" fn(H, *const u8, u32) -> i32>(b, 11)(b, data.as_ptr(), data.len() as u32) } < 0 { 0.0 } else { t }
    }
    fn frame(&self) -> Option<Arc<Bitmap>> {
        self.last.lock().ok()?.clone()
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        if let Some(p) = self.pump.take() {
            let _ = p.join();
        }
        unsafe {
            method::<Plain>(self.engine, 42)(self.engine);
            self.parts.iter().for_each(|p| release(p.buffer));
            release(self.engine);
            release(self.feed);
        }
    }
}
