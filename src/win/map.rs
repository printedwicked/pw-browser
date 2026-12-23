//! The site map: a site as a tree, any number of layers up and down. Drag branches into the box and make a ZIM of them.

use super::ffi::*;
use super::{bench, grab};
use crate::site::{self, Found};
use crate::url;
use std::cell::RefCell;
use std::collections::HashMap;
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

struct Node {
    page: Option<Found>,
    item: H,
    kids: Vec<usize>,
}

#[derive(Default)]
struct Feed {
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
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide(&format!("Site map - {name}")).as_ptr(), 0x02CF_0000, i32::MIN, i32::MIN, (980.0 * dpi) as i32, (700.0 * dpi) as i32, null_mut(), null_mut(), inst, null());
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
        S.with(|s| {
            *s.borrow_mut() = Some(State { start: start.into(), dpi, font: null_mut(), nodes: vec![], at: HashMap::new(), chosen: vec![], feed: Arc::default(), stop: Arc::default(), count: 0, drag: None, made: None })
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
        for id in TREE..=SHOW {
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
    let (top, foot) = (k(78.0), hh - k(88.0));
    at(L_TREE, g, k(54.0), col, k(22.0));
    at(TREE, g, top, col, foot - top);
    at(ADD, 2 * g + col, top + (foot - top) / 2 - k(40.0), mid, k(32.0));
    at(OUT, 2 * g + col, top + (foot - top) / 2 + k(4.0), mid, k(32.0));
    at(L_BOX, 3 * g + col + mid, k(54.0), col, k(22.0));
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
        s.feed = Arc::new(Mutex::new(Feed { walking: true, note: "Walking the site...".into(), ..Feed::default() }));
        s.stop = Arc::default();
        (s.start.clone(), s.feed.clone(), s.stop.clone())
    }) else {
        return;
    };
    put(h, GO, "Stop");
    std::thread::spawn(move || {
        site::map(&start, &grab::reach(reach.0, reach.1, &start), &|u| if stop.load(SeqCst) { None } else { grab::got(u, &start) }, &mut |f| {
            if let Ok(mut d) = feed.lock() {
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
    let (was, had) = st(|s| (s.made.clone(), s.chosen.len())).unwrap_or_default();
    if made.is_some() && made != was {
        st(|s| s.made = made);
        arrange(h, false);
    }
    thread_local!(static LAST: RefCell<(String, bool, bool)> = const { RefCell::new((String::new(), false, false)) });
    let now = (note, walking, folding);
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
            *(l as *mut POINT).add(3) = POINT { x: 700, y: 440 };
            return 0;
        }
        0x0113 => {
            refresh(h);
            return 0;
        }
        // The tree says a drag began, or a double click
        0x4E => {
            let n = &*(l as *const NMTREE);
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
