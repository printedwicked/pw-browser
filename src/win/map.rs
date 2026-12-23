//! The site map: a site as a tree, any number of layers up and down. Drag branches into the box and make a ZIM of them.

use super::ffi::*;
use super::{bench, frames, grab, net, player};
use crate::raster::{self, Bitmap};
use crate::site::{self, Found};
use crate::url;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

const TREE: i32 = 60;
const BOX: i32 = 61;
const UP: i32 = 62;
const DOWN: i32 = 63;
const GO: i32 = 64;
const ADD: i32 = 65;
const OUT: i32 = 66;
const FILMS: i32 = 67;
const MAKE: i32 = 68;
const NOTE: i32 = 69;
const L_UP: i32 = 70;
const L_DOWN: i32 = 71;
const L_TREE: i32 = 72;
const L_BOX: i32 = 73;
const SHOW: i32 = 74;
const L_FILMS: i32 = 75;
const REEL: i32 = 76;
const VIEW: i32 = 77;
const PLAY: i32 = 78;
const TAKE: i32 = 79;
const GOTO: i32 = 80;

/// Films shorter than this aren't listed.
const LONG: f64 = 90.0;
/// A thumbnail's height in the small, medium and extra large views, in CSS pixels; all are 16 by 9.
const HIGH: [f32; 3] = [90.0, 150.0, 260.0];
/// How they're kept, and how many.
const KEEP: usize = 360;
const MOST: usize = 400;

struct Node {
    page: Option<Found>,
    item: H,
    kids: Vec<usize>,
}

#[derive(Clone)]
struct Film {
    url: String,
    page: String,
    title: String,
    size: site::Measure,
}

#[derive(Default)]
struct Feed {
    films: Vec<Film>,
    /// Looked at so far: too short, and those that wouldn't say. And still to look at.
    short: usize,
    unsaid: usize,
    line: VecDeque<(String, String, String)>,
    busy: usize,
    /// Pictures wanted, by film, and pictures made.
    want: VecDeque<usize>,
    stills: Vec<(usize, Option<Bitmap>)>,
    drawing: usize,
    pages: Vec<Found>,
    note: String,
    walking: bool,
    folding: bool,
    made: Option<String>,
}

struct State {
    start: String,
    dpi: f32,
    font: H,
    nodes: Vec<Node>,
    at: HashMap<String, usize>,
    chosen: Vec<Found>,
    feed: Arc<Mutex<Feed>>,
    stop: Arc<AtomicBool>,
    count: usize,
    drag: Option<usize>,
    made: Option<String>,
    main: H,
    films: Vec<Film>,
    stills: Vec<Option<Bitmap>>,
    /// Which film each row is.
    rows: Vec<usize>,
    /// The column it's sorted by, and whether the largest comes first.
    sort: (i32, bool),
    /// 0: rows; 1 to 3: thumbnails.
    view: usize,
    reel: H,
}

pub static OPEN: AtomicIsize = AtomicIsize::new(0);
thread_local!(static S: RefCell<Option<State>> = const { RefCell::new(None) });

fn st<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    S.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

unsafe fn put(h: H, id: i32, s: &str) {
    SetWindowTextW(GetDlgItem(h, id), wide(s).as_ptr());
}

/// Open the map on this page's site and start walking it.
pub fn open(main: H, start: &str, quiet: bool) {
    unsafe {
        let old = OPEN.load(SeqCst) as H;
        if !old.is_null() {
            DestroyWindow(old);
        }
        InitCommonControls();
        let inst = GetModuleHandleW(null());
        let class = wide("pwb-map");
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
        let name = url::split(start).map_or("", |x| x.1);
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide(&format!("Site map - {name}")).as_ptr(), 0x02CF_0000, i32::MIN, i32::MIN, (1040.0 * dpi) as i32, (840.0 * dpi) as i32, null_mut(), null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        let make = |class: &str, text: &str, style: u32, ex: u32, id: i32| {
            CreateWindowExW(ex, wide(class).as_ptr(), wide(text).as_ptr(), 0x5000_0000 | style, 0, 0, 10, 10, hwnd, id as usize as H, inst, null())
        };
        let tab = 0x0001_0000;
        make("STATIC", "Layers up", 0, 0, L_UP);
        let up = make("COMBOBOX", "", tab | 0x0020_0003, 0, UP);
        make("STATIC", "Layers down", 0, 0, L_DOWN);
        let down = make("COMBOBOX", "", tab | 0x0020_0003, 0, DOWN);
        for t in ["This folder", "1", "2", "3", "4", "Whole site"] {
            SendMessageW(up, 0x143, 0, wide(t).as_ptr() as isize);
        }
        for t in ["This page", "1", "2", "3", "4", "5", "No limit"] {
            SendMessageW(down, 0x143, 0, wide(t).as_ptr() as isize);
        }
        SendMessageW(up, 0x14E, 5, 0);
        SendMessageW(down, 0x14E, 2, 0);
        make("BUTTON", "Map it", tab, 0, GO);
        make("STATIC", "Drag a page or a whole branch from here...", 0, 0, L_TREE);
        make("STATIC", "...into here", 0, 0, L_BOX);
        make("SysTreeView32", "", tab | 0x0027, 0x200, TREE);
        make("LISTBOX", "", tab | 0x0020_0000 | 0x0800 | 0x0100 | 0x0001, 0x200, BOX);
        make("BUTTON", "Add >", tab, 0, ADD);
        make("BUTTON", "Take out", tab, 0, OUT);
        make("BUTTON", "Videos too", tab | 3, 0, FILMS);
        make("BUTTON", "Make ZIM", tab, 0, MAKE);
        make("BUTTON", "Show the file", tab, 0, SHOW);
        make("STATIC", "", 0, 0, NOTE);
        make("STATIC", "Videos", 0, 0, L_FILMS);
        // Rows with columns, one chosen at a time, the choice kept when it loses the keyboard.
        let reel = make("SysListView32", "", tab | 0x010D, 0x200, REEL);
        SendMessageW(reel, 0x1036, 0x20, 0x20);
        for (i, (name, w)) in [("Video", 400.0), ("Length", 90.0), ("Size", 100.0), ("Page", 360.0)].into_iter().enumerate() {
            let mut t = wide(name);
            let c = LVCOLUMN { mask: 0xF, fmt: if i == 1 || i == 2 { 1 } else { 0 }, cx: (w * dpi) as i32, text: t.as_mut_ptr(), text_max: 0, sub: i as i32, image: 0, order: 0 };
            SendMessageW(reel, 0x1061, i, &c as *const LVCOLUMN as isize);
        }
        let how = make("COMBOBOX", "", tab | 0x0020_0003, 0, VIEW);
        for t in ["Details", "Small pictures", "Medium pictures", "XL pictures"] {
            SendMessageW(how, 0x143, 0, wide(t).as_ptr() as isize);
        }
        SendMessageW(how, 0x14E, 0, 0);
        make("BUTTON", "Play", tab, 0, PLAY);
        make("BUTTON", "Save", tab, 0, TAKE);
        make("BUTTON", "Go to page", tab, 0, GOTO);
        S.with(|s| {
            *s.borrow_mut() = Some(State { start: start.into(), dpi, font: null_mut(), nodes: vec![], at: HashMap::new(), chosen: vec![], feed: Arc::default(), stop: Arc::default(), count: 0, drag: None, made: None, main, films: vec![], stills: vec![], rows: vec![], sort: (1, true), view: 0, reel: null_mut() })
        });
        OPEN.store(hwnd as isize, SeqCst);
        arrange(hwnd, true);
        walk(hwnd);
        SetTimer(hwnd, 1, 300, null());
        ShowWindow(hwnd, if quiet { 4 } else { 1 });
    }
}

unsafe fn arrange(h: H, fonts: bool) {
    let Some(dpi) = st(|s| s.dpi) else { return };
    let k = |v: f32| (v * dpi).round() as i32;
    if fonts {
        let mut l: LOGFONTW = std::mem::zeroed();
        l.lfHeight = -k(14.0);
        l.lfWeight = 400;
        l.lfQuality = 5;
        l.lfCharSet = 1;
        for (d, c) in l.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *d = c;
        }
        let f = CreateFontIndirectW(&l);
        for id in TREE..=GOTO {
            SendMessageW(GetDlgItem(h, id), 0x30, f as usize, 1);
        }
        if let Some(old) = st(|s| std::mem::replace(&mut s.font, f)).filter(|o| !o.is_null()) {
            DeleteObject(old);
        }
    }
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let (w, hh, g) = (r.right, r.bottom, k(12.0));
    let at = |id: i32, x: i32, y: i32, cw: i32, ch: i32| {
        SetWindowPos(GetDlgItem(h, id), null_mut(), x, y, cw.max(1), ch.max(1), 0x14);
    };
    at(L_UP, g, k(17.0), k(70.0), k(22.0));
    at(UP, g + k(72.0), k(12.0), k(110.0), k(220.0));
    at(L_DOWN, k(214.0), k(17.0), k(84.0), k(22.0));
    at(DOWN, k(300.0), k(12.0), k(100.0), k(240.0));
    at(GO, k(414.0), k(10.0), k(100.0), k(32.0));
    let mid = k(90.0);
    let col = (w - 4 * g - mid) / 2;
    // Films on top, and more room for them when there are any.
    let foot = hh - k(88.0);
    let any = st(|s| !s.films.is_empty()).unwrap_or(false);
    let reel = if any { ((foot - k(88.0)) * if st(|s| s.view > 0) == Some(true) { 62 } else { 46 } / 100).max(k(80.0)) } else { k(64.0) };
    let mut x = w - g;
    for (id, cw, ch) in [(VIEW, 140.0, 240.0), (GOTO, 104.0, 28.0), (TAKE, 70.0, 28.0), (PLAY, 70.0, 28.0)] {
        x -= k(cw);
        at(id, x, k(52.0), k(cw), k(ch));
        x -= k(8.0);
    }
    at(L_FILMS, g, k(58.0), x - g, k(22.0));
    at(REEL, g, k(86.0), w - 2 * g, reel);
    let top = k(86.0) + reel + k(34.0);
    at(L_TREE, g, top - k(24.0), col, k(22.0));
    at(TREE, g, top, col, foot - top);
    at(ADD, 2 * g + col, top + (foot - top) / 2 - k(40.0), mid, k(32.0));
    at(OUT, 2 * g + col, top + (foot - top) / 2 + k(4.0), mid, k(32.0));
    at(L_BOX, 3 * g + col + mid, top - k(24.0), col, k(22.0));
    at(BOX, 3 * g + col + mid, top, col, foot - top);
    at(MAKE, w - g - k(130.0), foot + k(10.0), k(130.0), k(36.0));
    at(FILMS, w - g - k(250.0), foot + k(14.0), k(110.0), k(28.0));
    at(SHOW, g, foot + k(10.0), k(120.0), k(36.0));
    at(NOTE, g, hh - k(30.0), w - 2 * g, k(24.0));
    ShowWindow(GetDlgItem(h, SHOW), st(|s| s.made.is_some()).unwrap_or(false) as i32 * 5);
}

unsafe fn walk(h: H) {
    let pick = |id: i32| SendMessageW(GetDlgItem(h, id), 0x147, 0, 0).max(0) as usize;
    let (up, down) = (pick(UP), pick(DOWN));
    let reach = (if up == 5 { None } else { Some(up) }, if down == 6 { None } else { Some(down) });
    SendMessageW(GetDlgItem(h, TREE), 0x1101, 0, -0x10000);
    let Some((start, feed, stop)) = st(|s| {
        s.nodes.clear();
        s.at.clear();
        s.count = 0;
        s.films.clear();
        s.stills.clear();
        s.rows.clear();
        s.feed = Arc::new(Mutex::new(Feed { walking: true, note: "Walking the site...".into(), ..Feed::default() }));
        s.stop = Arc::default();
        (s.start.clone(), s.feed.clone(), s.stop.clone())
    }) else {
        return;
    };
    put(h, GO, "Stop");
    fill(h);
    arrange(h, false);
    gauge(&feed, &stop);
    std::thread::spawn(move || {
        let mut seen = std::collections::HashSet::new();
        site::map(&start, &grab::reach(reach.0, reach.1, &start), &|u| if stop.load(SeqCst) { None } else { grab::got(u, &start) }, &mut |f| {
            if let Ok(mut d) = feed.lock() {
                for v in &f.videos {
                    if seen.insert(v.split(['?', '#']).next().unwrap_or("").to_string()) {
                        d.line.push_back((v.clone(), f.url.clone(), f.title.clone()));
                    }
                }
                d.pages.push(f);
                d.note = format!("Walking the site... {} pages so far", d.pages.len());
            }
            !stop.load(SeqCst)
        });
        if let Ok(mut d) = feed.lock() {
            d.walking = false;
            d.note = match d.pages.len() {
                0 => "No pages found. The site may be built from scripts, or closed to visitors like this one.".into(),
                n => format!("{n} pages. Drag what you want to the right."),
            };
        }
    });
}

/// The node for a path, made along with any folders above it.
unsafe fn node(h: H, s: &mut State, key: &str, label: &str) -> usize {
    if let Some(&i) = s.at.get(key) {
        return i;
    }
    let trimmed = key.trim_end_matches('/');
    let cut = trimmed.rfind(['/', '?']);
    let parent = match cut {
        Some(c) if !key.is_empty() => {
            let up = &trimmed[..c];
            Some(node(h, s, up, if up.is_empty() { "" } else { up.rsplit('/').next().unwrap_or(up) }))
        }
        _ => None,
    };
    let i = s.nodes.len();
    let name = if key.is_empty() { url::split(&s.start).map_or("site", |x| x.1).to_string() } else { url::decode(label) };
    let item = insert(h, parent.map_or(-0x10000isize as H, |p| s.nodes[p].item), &name, i);
    s.nodes.push(Node { page: None, item, kids: vec![] });
    s.at.insert(key.into(), i);
    if let Some(p) = parent {
        s.nodes[p].kids.push(i);
        if s.nodes[p].kids.len() == 1 && s.nodes.len() < 40 {
            SendMessageW(GetDlgItem(h, TREE), 0x1102, 2, s.nodes[p].item as isize);
        }
    }
    i
}

unsafe fn insert(h: H, parent: H, name: &str, i: usize) -> H {
    let mut t = wide(name);
    // Last among its siblings; text and number set.
    let x = TVINSERT { parent, after: -0xFFFEisize as H, item: TVITEM { mask: 5, text: t.as_mut_ptr(), param: i as isize, ..TVITEM::default() } };
    SendMessageW(GetDlgItem(h, TREE), 0x1132, 0, &x as *const TVINSERT as isize) as H
}

unsafe fn refresh(h: H) {
    let Some((new, note, walking, folding, made)) = st(|s| {
        let d = s.feed.clone();
        let d = d.lock().ok()?;
        let new: Vec<Found> = d.pages[s.count.min(d.pages.len())..].to_vec();
        s.count = d.pages.len();
        Some((new, d.note.clone(), d.walking, d.folding, d.made.clone()))
    }).flatten() else {
        return;
    };
    if !new.is_empty() {
        SendMessageW(GetDlgItem(h, TREE), 0x0B, 0, 0);
        for f in new {
            let path = url::split(&f.url).map_or("", |x| x.2).trim_end_matches('/').to_string();
            st(|s| {
                let i = node(h, s, &path, path.rsplit(['/', '?']).next().unwrap_or(""));
                let part = url::decode(path.rsplit('/').next().unwrap_or(""));
                let name = if path.is_empty() { url::split(&s.start).map_or("", |x| x.1).to_string() } else { part };
                let mut t = wide(&if f.title.is_empty() { name } else { format!("{name}   {}", crate::memory::cut(&f.title, 60)) });
                let v = TVITEM { mask: 1, item: s.nodes[i].item, text: t.as_mut_ptr(), ..TVITEM::default() };
                SendMessageW(GetDlgItem(h, TREE), 0x113F, 0, &v as *const TVITEM as isize);
                s.nodes[i].page = Some(f);
            });
        }
        SendMessageW(GetDlgItem(h, TREE), 0x0B, 1, 0);
        InvalidateRect(GetDlgItem(h, TREE), null(), 1);
    }
    reel(h);
    let (was, had) = st(|s| (s.made.clone(), s.chosen.len())).unwrap_or_default();
    if made.is_some() && made != was {
        st(|s| s.made = made);
        arrange(h, false);
    }
    thread_local!(static LAST: RefCell<(String, bool, bool)> = const { RefCell::new((String::new(), false, false)) });
    let rate = super::net::meter();
    let now = (if rate.is_empty() { note } else { format!("{note}      {rate}") }, walking, folding);
    if LAST.with(|l| *l.borrow() != now) {
        put(h, NOTE, &now.0);
        put(h, GO, if walking { "Stop" } else { "Map it" });
        put(h, MAKE, if folding { "Stop" } else { "Make ZIM" });
        LAST.with(|l| *l.borrow_mut() = now);
    }
    let _ = had;
}

/// Put a node's pages, and everything under it, in the box.
unsafe fn add(h: H, i: usize) {
    st(|s| {
        let mut stack = vec![i];
        while let Some(n) = stack.pop() {
            let Some(node) = s.nodes.get(n) else { continue };
            stack.extend(node.kids.iter().rev());
            if let Some(p) = node.page.clone().filter(|p| !s.chosen.iter().any(|c| c.url == p.url)) {
                s.chosen.push(p);
            }
        }
    });
    list(h);
}

unsafe fn list(h: H) {
    let b = GetDlgItem(h, BOX);
    let pages = st(|s| s.chosen.clone()).unwrap_or_default();
    SendMessageW(b, 0x0B, 0, 0);
    SendMessageW(b, 0x184, 0, 0);
    for p in &pages {
        let path = url::split(&p.url).map_or("", |x| x.2);
        SendMessageW(b, 0x180, 0, wide(&format!("{}   {}", if path.is_empty() { "/" } else { path }, crate::memory::cut(&p.title, 60))).as_ptr() as isize);
    }
    SendMessageW(b, 0x0B, 1, 0);
    InvalidateRect(b, null(), 1);
    put(h, L_BOX, &if pages.is_empty() { "...into here".to_string() } else { format!("In the ZIM: {} pages", pages.len()) });
}

unsafe fn selected(h: H) -> Option<usize> {
    let item = SendMessageW(GetDlgItem(h, TREE), 0x110A, 9, 0) as H;
    st(|s| s.nodes.iter().position(|n| n.item == item && !item.is_null())).flatten()
}

unsafe fn fold(h: H) {
    let films = SendMessageW(GetDlgItem(h, FILMS), 0xF0, 0, 0) == 1;
    let Some((pages, feed, stop)) = st(|s| {
        s.stop = Arc::default();
        (s.chosen.clone(), s.feed.clone(), s.stop.clone())
    }) else {
        return;
    };
    if pages.is_empty() {
        return put(h, NOTE, "Drag some pages into the box first.");
    }
    if let Ok(mut d) = feed.lock() {
        d.folding = true;
        d.walking = false;
    }
    std::thread::spawn(move || {
        let site = url::split(&pages[0].url).map_or("site", |x| x.1).trim_start_matches("www.").to_string();
        let out = bench::folder("Documents").join(format!("{} {}.zim", bench::tidy_name(&site), super::shelf::today()));
        let say = |s: String| {
            if let Ok(mut d) = feed.lock() {
                d.note = s;
            }
        };
        let r = grab::zim(&pages, films, &out, &mut |a, b| {
            say(format!("Saving... {a} of {b} pages and files"));
            !stop.load(SeqCst)
        });
        if let Ok(mut d) = feed.lock() {
            d.folding = false;
            d.note = match r {
                Ok(m) => {
                    d.made = Some(out.display().to_string());
                    format!("Saved {}: {} pages, {} files, {:.1} MB{}. It opens in Kiwix.", out.display(), m.pages, m.files, m.bytes as f64 / 1048576.0, if m.missed > 0 { format!(" ({} wouldn't load)", m.missed) } else { String::new() })
                }
                Err(e) => e,
            };
        }
    });
}

// ---- films

/// Look at the films found, a few at a time: how long each is, and how large.
fn gauge(feed: &Arc<Mutex<Feed>>, stop: &Arc<AtomicBool>) {
    for _ in 0..4 {
        let (feed, stop) = (feed.clone(), stop.clone());
        std::thread::spawn(move || loop {
            let next = {
                let Ok(mut d) = feed.lock() else { return };
                let n = d.line.pop_front();
                if n.is_none() && !d.walking || stop.load(SeqCst) {
                    d.line.clear();
                    return;
                }
                d.busy += n.is_some() as usize;
                n
            };
            let Some((url, page, title)) = next else {
                std::thread::sleep(std::time::Duration::from_millis(150));
                continue;
            };
            let off = grab::off(&page);
            let size = site::measure(&url, &|u, from, n| net::part(u, &page, off, from, n));
            let Ok(mut d) = feed.lock() else { return };
            d.busy -= 1;
            match size {
                Some(m) if m.secs > LONG => d.films.push(Film { url, page, title, size: m }),
                Some(_) => d.short += 1,
                None => d.unsaid += 1,
            }
        });
    }
}

/// Make the thumbnails asked for.
fn develop(feed: &Arc<Mutex<Feed>>) {
    let Ok(mut d) = feed.lock() else { return };
    while d.drawing < 3 && d.drawing < d.want.len() {
        d.drawing += 1;
        let feed = feed.clone();
        std::thread::spawn(move || loop {
            let (i, f) = {
                let Ok(mut d) = feed.lock() else { return };
                // The window has closed when nobody else holds the list.
                match d.want.pop_front().filter(|_| Arc::strong_count(&feed) > d.drawing) {
                    Some(i) => (i, d.films[i].clone()),
                    None => {
                        d.drawing -= 1;
                        return;
                    }
                }
            };
            // A little way in: many open on black.
            let take = |at: f64| std::panic::catch_unwind(|| frames::still(&f.url, &f.page, at, KEEP)).ok().flatten();
            let light = |b: &Bitmap| b.px.iter().step_by(37).map(|p| (p >> 8 & 255) as usize).sum::<usize>() / (b.px.len() / 37).max(1);
            let pic = take(0.12).map(|b| if light(&b) < 14 { take(0.4).unwrap_or(b) } else { b });
            if let Ok(mut d) = feed.lock() {
                d.stills.push((i, pic));
            }
        });
    }
}

/// Bring in what's new about the films.
unsafe fn reel(h: H) {
    let Some((new, first, stills, line)) = st(|s| {
        let d = s.feed.clone();
        let mut d = d.lock().ok()?;
        let new = d.films[s.films.len().min(d.films.len())..].to_vec();
        let first = s.films.is_empty() && !new.is_empty();
        s.films.extend(new.iter().cloned());
        s.stills.resize_with(s.films.len(), || None);
        let mut line = match s.films.len() {
            0 if d.walking || d.busy > 0 => "Looking for videos over 90 seconds...".to_string(),
            0 => "No videos over 90 seconds".into(),
            n => format!("Videos over 90 seconds: {n}"),
        };
        let more: Vec<String> = [(d.short, "shorter"), (d.unsaid, "with no length given"), (d.line.len() + d.busy, "still to check")].iter().filter(|x| x.0 > 0).map(|x| format!("{} {}", x.0, x.1)).collect();
        if !more.is_empty() {
            line += &format!("   ({})", more.join(", "));
        }
        Some((new.len(), first, std::mem::take(&mut d.stills), line))
    }).flatten() else {
        return;
    };
    thread_local!(static LAST: RefCell<String> = const { RefCell::new(String::new()) });
    if LAST.with(|l| *l.borrow() != line) {
        put(h, L_FILMS, &line);
        LAST.with(|l| *l.borrow_mut() = line);
    }
    if first {
        arrange(h, false);
    }
    let any = !stills.is_empty();
    for (i, p) in stills {
        st(|s| {
            if let Some(x) = s.stills.get_mut(i) {
                *x = p;
            }
        });
        paint(i);
    }
    if new > 0 {
        fill(h);
    } else if any {
        InvalidateRect(GetDlgItem(h, REEL), null(), 0);
    }
}

fn shape(s: &State) -> (i32, i32) {
    let high = (HIGH[s.view.clamp(1, 3) - 1] * s.dpi).round();
    ((high * 16.0 / 9.0).round() as i32, high as i32)
}

/// One film's thumbnail, in the size of the moment: whole, on black.
unsafe fn paint(i: usize) {
    st(|s| {
        if s.view == 0 || s.reel.is_null() {
            return;
        }
        let (w, h) = shape(s);
        let info = BITMAPINFO { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(null_mut(), &info, 0, &mut bits, null_mut(), 0);
        if bits.is_null() {
            return;
        }
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
        px.fill(0xFF1C_1915);
        if let Some(Some(p)) = s.stills.get(i) {
            let f = raster::fitted(raster::Px(0, 0, w, h), p.w, p.h, crate::layout::Fit::Contain, (0.5, 0.5), (0.0, 0.0), 1.0);
            let small = raster::scale(p, (f.2 - f.0).max(1) as usize, (f.3 - f.1).max(1) as usize);
            for y in 0..small.h.min((h - f.1).max(0) as usize) {
                let at = (y as i32 + f.1) as usize * w as usize + f.0 as usize;
                let n = small.w.min(w as usize - f.0 as usize);
                px[at..at + n].copy_from_slice(&small.px[y * small.w..][..n]);
            }
        }
        if ImageList_Replace(s.reel, i as i32, bmp, null_mut()) == 0 {
            ImageList_Add(s.reel, bmp, null_mut());
        }
        DeleteObject(bmp);
    });
}

/// Rows or thumbnails.
pub fn view(n: usize) {
    unsafe {
        let h = OPEN.load(SeqCst) as H;
        let list = GetDlgItem(h, REEL);
        let old = st(|s| {
            s.view = n;
            let (w, hh) = shape(s);
            std::mem::replace(&mut s.reel, if n == 0 { null_mut() } else { ImageList_Create(w, hh, 0x20, 0, 32) })
        });
        SendMessageW(GetDlgItem(h, VIEW), 0x14E, n, 0);
        // Icons, kept in order; or rows.
        SetWindowLongPtrW(list, -16, GetWindowLongPtrW(list, -16) & !3 | (n == 0) as isize);
        let (new, w, dpi) = st(|s| (s.reel, shape(s), s.dpi)).unwrap_or((null_mut(), (1, 1), 1.0));
        let more = |v: f32| (v * dpi) as i32;
        SendMessageW(list, 0x1003, 0, new as isize);
        if n > 0 {
            SendMessageW(list, 0x1035, 0, ((w.1 + more(56.0)) << 16 | (w.0 + more(14.0))) as isize);
        }
        if let Some(o) = old.filter(|o| !o.is_null()) {
            ImageList_Destroy(o);
        }
        arrange(h, false);
        fill(h);
    }
}

/// Write the list out again, in order, keeping the one chosen.
unsafe fn fill(h: H) {
    let list = GetDlgItem(h, REEL);
    let was = chosen(h);
    let Some((rows, view, films, have)) = st(|s| {
        let mut rows: Vec<usize> = (0..s.films.len()).collect();
        let f = &s.films;
        match s.sort.0 {
            1 => rows.sort_by(|a, b| f[*a].size.secs.total_cmp(&f[*b].size.secs)),
            2 => rows.sort_by_key(|a| f[*a].size.bytes),
            3 => rows.sort_by_key(|a| f[*a].page.to_lowercase()),
            _ => rows.sort_by_key(|a| name(&f[*a]).to_lowercase()),
        }
        if s.sort.1 {
            rows.reverse();
        }
        s.rows = rows.clone();
        (rows, s.view, s.films.clone(), s.stills.iter().map(|p| p.is_some()).collect::<Vec<_>>())
    }) else {
        return;
    };
    if view > 0 {
        (0..films.len().min(MOST)).for_each(|i| paint(i));
        if let Some(feed) = st(|s| s.feed.clone()) {
            thread_local!(static ASKED: RefCell<(usize, usize)> = const { RefCell::new((0, 0)) });
            if let Ok(mut d) = feed.lock() {
                // Each is asked for once in this map.
                let me = Arc::as_ptr(&feed) as usize;
                let from = ASKED.with(|a| { let mut a = a.borrow_mut(); if a.0 != me { *a = (me, 0); } std::mem::replace(&mut a.1, films.len()) });
                for i in rows.iter().copied().filter(|i| *i >= from && *i < MOST && !have[*i]) {
                    d.want.push_back(i);
                }
            }
            develop(&feed);
        }
    }
    SendMessageW(list, 0x0B, 0, 0);
    SendMessageW(list, 0x1009, 0, 0);
    for (row, &i) in rows.iter().enumerate() {
        let f = &films[i];
        let size = f.size.bytes.map_or("?".to_string(), |b| format!("{}{}", if f.size.about { "about " } else { "" }, site::weight(b)));
        let long = site::clock(f.size.secs.round() as u64);
        let mut t = wide(&if view == 0 { name(f) } else { format!("{}\n{long}, {size}", crate::memory::cut(&name(f), 40)) });
        let mut v: LVITEM = std::mem::zeroed();
        (v.mask, v.item, v.text, v.image) = (3, row as i32, t.as_mut_ptr(), i as i32);
        if Some(i) == was {
            (v.mask, v.state, v.state_mask) = (11, 3, 3);
        }
        SendMessageW(list, 0x104D, 0, &v as *const LVITEM as isize);
        if view == 0 {
            let page = url::split(&f.page).map_or("", |x| x.2);
            let about = if f.title.is_empty() { page.to_string() } else { format!("{}   {page}", crate::memory::cut(&f.title, 60)) };
            for (sub, t) in [(1, long), (2, size), (3, about)] {
                let mut t = wide(&t);
                let mut v: LVITEM = std::mem::zeroed();
                (v.sub, v.text) = (sub, t.as_mut_ptr());
                SendMessageW(list, 0x1074, row, &v as *const LVITEM as isize);
            }
        }
    }
    if view > 0 {
        SendMessageW(list, 0x1016, 0, 0);
    }
    if let Some(row) = was.and_then(|w| rows.iter().position(|r| *r == w)) {
        SendMessageW(list, 0x1013, row, 0);
    }
    SendMessageW(list, 0x0B, 1, 0);
    InvalidateRect(list, null(), 1);
}

fn name(f: &Film) -> String {
    let n = bench::tidy_name(&f.url);
    // Playlists are all called the same; their page says more.
    if n.ends_with(".m3u8") && !f.title.is_empty() { f.title.clone() } else { n }
}

/// The film picked in the list.
unsafe fn chosen(h: H) -> Option<usize> {
    let row = SendMessageW(GetDlgItem(h, REEL), 0x100C, usize::MAX, 2);
    st(|s| s.rows.get(usize::try_from(row).ok()?).copied()).flatten()
}

unsafe fn film(h: H, what: i32) {
    let Some((main, f)) = chosen(h).and_then(|i| st(|s| Some((s.main, s.films.get(i)?.clone()))).flatten()) else {
        return put(h, NOTE, "Pick a video in the list first.");
    };
    let title = if f.title.is_empty() { name(&f) } else { f.title.clone() };
    match what {
        PLAY => player::open(main, &f.url, &f.page, &title, false),
        TAKE => {
            super::with(|b| b.take_from(vec![f.url], f.page, title));
            put(h, NOTE, "Saving. The browser's own window shows how far along it is.");
        }
        _ => {
            super::with(|b| b.show_film(&f.page, &f.url));
            ShowWindow(main, 5);
            SetForegroundWindow(main);
        }
    }
}

unsafe extern "system" fn window(h: H, m: u32, w: usize, l: isize) -> isize {
    match m {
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
        0x0113 => {
            refresh(h);
            return 0;
        }
        // The tree says a drag began, or a double click
        0x4E => {
            let n = &*(l as *const NMTREE);
            if n.from == REEL as usize {
                match n.code as i32 {
                    // Opened: a double click, or Enter.
                    -114 => film(h, PLAY),
                    // A column's heading.
                    -108 => {
                        let c = (*(l as *const NMLIST)).sub;
                        // Numbers start with the largest, words with A.
                        st(|s| s.sort = (c, if s.sort.0 == c { !s.sort.1 } else { c == 1 || c == 2 }));
                        fill(h);
                    }
                    _ => {}
                }
                return 0;
            }
            if n.from == TREE as usize && n.code == -456i32 as u32 {
                let i = n.new.param as usize;
                st(|s| s.drag = Some(i));
                SendMessageW(GetDlgItem(h, TREE), 0x110B, 9, n.new.item as isize);
                SetCapture(h);
            } else if n.from == TREE as usize && n.code == -3i32 as u32 {
                if let Some(i) = selected(h).filter(|i| st(|s| s.nodes[*i].kids.is_empty()).unwrap_or(false)) {
                    add(h, i);
                }
            }
        }
        0x0200 if st(|s| s.drag.is_some()) == Some(true) => {
            // A hand over the box, "no" elsewhere.
            SetCursor(LoadCursorW(null_mut(), if over_box(h) { 32649 } else { 32648 } as *const u16));
            return 0;
        }
        0x0202 => {
            if let Some(Some(i)) = st(|s| s.drag.take()) {
                ReleaseCapture();
                if over_box(h) {
                    add(h, i);
                }
            }
            return 0;
        }
        0x0111 => {
            let busy = st(|s| s.feed.lock().map(|d| (d.walking, d.folding)).unwrap_or_default()).unwrap_or_default();
            match ((w & 0xFFFF) as i32, w >> 16) {
                (GO, 0) if busy.0 => {
                    st(|s| s.stop.store(true, SeqCst));
                }
                (GO, 0) if !busy.1 => walk(h),
                (VIEW, 1) => view(SendMessageW(GetDlgItem(h, VIEW), 0x147, 0, 0).max(0) as usize),
                (PLAY | TAKE | GOTO, 0) => film(h, (w & 0xFFFF) as i32),
                (ADD, 0) => {
                    if let Some(i) = selected(h) {
                        add(h, i);
                    }
                }
                (OUT, 0) => {
                    let b = GetDlgItem(h, BOX);
                    let gone: Vec<bool> = (0..st(|s| s.chosen.len()).unwrap_or(0)).map(|i| SendMessageW(b, 0x187, i, 0) > 0).collect();
                    st(|s| {
                        let mut i = 0;
                        s.chosen.retain(|_| {
                            i += 1;
                            !gone[i - 1]
                        });
                    });
                    list(h);
                }
                (MAKE, 0) if busy.1 => {
                    st(|s| s.stop.store(true, SeqCst));
                }
                (MAKE, 0) => {
                    st(|s| s.stop.store(true, SeqCst));
                    fold(h);
                }
                (SHOW, 0) => {
                    if let Some(Some(f)) = st(|s| s.made.clone()) {
                        ShellExecuteW(null_mut(), null(), wide("explorer.exe").as_ptr(), wide(&format!("/select,\"{f}\"")).as_ptr(), null(), 1);
                    }
                }
                _ => {}
            }
            return 0;
        }
        0x02 => {
            OPEN.store(0, SeqCst);
            KillTimer(h, 1);
            S.with(|s| {
                if let Some(s) = s.borrow_mut().take() {
                    s.stop.store(true, SeqCst);
                    DeleteObject(s.font);
                    if !s.reel.is_null() {
                        ImageList_Destroy(s.reel);
                    }
                }
            });
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

unsafe fn over_box(h: H) -> bool {
    let mut p = POINT { x: 0, y: 0 };
    let mut r = RECT::default();
    GetCursorPos(&mut p);
    GetWindowRect(GetDlgItem(h, BOX), &mut r);
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
