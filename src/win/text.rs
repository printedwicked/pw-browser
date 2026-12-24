//! Fonts and text through GDI.

use super::ffi::*;
use super::{net, private};
use crate::color::Rgba;
use crate::font;
use crate::layout::{Font, Metrics};
use std::collections::{HashMap, HashSet};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Families installed on this computer, lower case.
fn installed() -> &'static HashSet<String> {
    static S: OnceLock<HashSet<String>> = OnceLock::new();
    S.get_or_init(|| unsafe {
        unsafe extern "system" fn each(f: *const LOGFONTW, _: *const std::ffi::c_void, _: u32, l: isize) -> i32 {
            let name = &(*f).lfFaceName;
            let n = name.iter().position(|c| *c == 0).unwrap_or(32);
            (*(l as *mut HashSet<String>)).insert(String::from_utf16_lossy(&name[..n]).to_lowercase());
            1
        }
        let mut set = HashSet::new();
        let dc = CreateCompatibleDC(null_mut());
        let mut f: LOGFONTW = std::mem::zeroed();
        f.lfCharSet = 1;
        EnumFontFamiliesExW(dc, &f, each, &mut set as *mut _ as isize, 0);
        DeleteDC(dc);
        set
    })
}

/// The installed font a family name leads to, if there is one.
fn local(name: &str) -> Option<String> {
    let low = name.to_lowercase();
    let generic = match low.as_str() {
        "serif" | "ui-serif" | "times" => "Times New Roman",
        "sans-serif" | "helvetica" | "helvetica neue" => "Arial",
        "monospace" | "ui-monospace" | "sfmono-regular" | "menlo" | "monaco" => "Consolas",
        "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" => "Segoe UI",
        "cursive" => "Segoe Script",
        _ => "",
    };
    if !generic.is_empty() {
        return Some(generic.into());
    }
    (!low.is_empty() && installed().contains(&low)).then(|| name.into())
}

// ---- fonts that pages bring

/// One face from a page, as Windows now knows it.
#[derive(Clone)]
struct Brought {
    weight: u16,
    italic: bool,
    name: String,
    covers: Arc<Vec<(u32, u32)>>,
}
type Made = Option<(String, Arc<Vec<(u32, u32)>>)>;
/// By site and family: one site's fonts are never used on another's pages, or in the browser's own windows.
static BROUGHT: RwLock<Option<HashMap<(String, String), Vec<Brought>>>> = RwLock::new(None);
/// By address and weight, so a font is fetched and made once.
static MADE: Mutex<Option<HashMap<(String, u16), Made>>> = Mutex::new(None);
const MOST_FACES: usize = 24;

/// Whose page this is, for keeping fonts apart.
pub fn site(address: &str) -> String {
    crate::url::split(address).map_or("file".into(), |u| u.1.to_lowercase())
}

/// Fetch the fonts a page's style sheets name. True if there's something new to draw with.
pub fn bring(page: &str, base: &str, css: &str) -> bool {
    let mut jobs: Vec<(font::Face, u16)> = vec![];
    for f in font::faces(css) {
        let (lo, hi) = f.weight;
        let mut w: Vec<u16> = [400, 500, 600, 700, 900].into_iter().filter(|w| (lo..=hi).contains(w)).collect();
        if w.is_empty() || lo == hi {
            w = vec![lo];
        }
        jobs.extend(w.into_iter().map(|w| (f.clone(), w)));
    }
    jobs.truncate(MOST_FACES);
    let mine = site(page);
    let was = private::on();
    // Each file once, though it may hold several weights.
    let mut files: Vec<&Vec<String>> = vec![];
    for (f, _) in &jobs {
        if !files.contains(&&f.src) {
            files.push(&f.src);
        }
    }
    let mut new = false;
    std::thread::scope(|s| {
        let work: Vec<_> = files
            .into_iter()
            .map(|src| {
                let want: Vec<&(font::Face, u16)> = jobs.iter().filter(|j| &j.0.src == src).collect();
                s.spawn(move || {
                    let known = |w: u16| MADE.lock().ok()?.as_ref()?.get(&(src[0].clone(), w)).cloned();
                    let mut raw: Option<Vec<u8>> = None;
                    let mut out = vec![];
                    for (f, w) in want {
                        let made = known(*w).unwrap_or_else(|| {
                            if raw.is_none() {
                                raw = Some(src.iter().take(3).filter(|_| was == private::on()).find_map(|u| {
                                    let r = net::fetch(&crate::url::join(base, u), Some(page)).ok().filter(|r| r.status < 400 && r.body.len() < 8 << 20)?;
                                    unpack(r.body)
                                }).unwrap_or_default());
                            }
                            let made = raw.as_ref().and_then(|b| install(b, &src[0], *w));
                            if let Ok(mut m) = MADE.lock() {
                                m.get_or_insert_default().insert((src[0].clone(), *w), made.clone());
                            }
                            made
                        });
                        if let Some((name, covers)) = made {
                            out.push((f.family.clone(), Brought { weight: *w, italic: f.italic, name, covers }));
                        }
                    }
                    out
                })
            })
            .collect();
        for (family, b) in work.into_iter().filter_map(|w| w.join().ok()).flatten() {
            let Ok(mut all) = BROUGHT.write() else { continue };
            let list = all.get_or_insert_default().entry((mine.clone(), family)).or_default();
            if !list.iter().any(|x| (x.weight, x.italic) == (b.weight, b.italic)) {
                list.push(b);
                new = true;
            }
        }
    });
    new
}

/// The plain font inside a WOFF or WOFF2, which Windows' DirectWrite knows how to open.
fn unpack(b: Vec<u8>) -> Option<Vec<u8>> {
    let kind = match b.get(..4)? {
        b"wOFF" => 1u32,
        b"wOF2" => 2,
        _ => return Some(b),
    };
    const FACTORY5: GUID = GUID(0x958db99a, 0xbe2a, 0x4f09, [0xaf, 0x7d, 0x65, 0x18, 0x98, 0x03, 0xd1, 0xd3]);
    unsafe {
        let (mut f, mut s) = (null_mut(), null_mut());
        let mut out = None;
        // SAFETY: slots and arguments as dwrite_3.h has them; the bytes outlive both calls.
        if DWriteCreateFactory(1, &FACTORY5, &mut f) >= 0 && method::<unsafe extern "system" fn(H, u32, *const u8, u32, *mut H) -> i32>(f, 47)(f, kind, b.as_ptr(), b.len() as u32, &mut s) >= 0 {
            let mut n = 0u64;
            let (mut p, mut held): (*const u8, H) = (std::ptr::null(), null_mut());
            if method::<unsafe extern "system" fn(H, *mut u64) -> i32>(s, 5)(s, &mut n) >= 0
                && n < 64 << 20
                && method::<unsafe extern "system" fn(H, *mut *const u8, u64, u64, *mut H) -> i32>(s, 3)(s, &mut p, 0, n, &mut held) >= 0
            {
                out = Some(std::slice::from_raw_parts(p, n as usize).to_vec());
                method::<unsafe extern "system" fn(H, H)>(s, 4)(s, held);
            }
        }
        release(s);
        release(f);
        out
    }
}

/// Hand one weight of a font to Windows, for this program only and until it closes, under a name nothing else has.
fn install(b: &[u8], from: &str, weight: u16) -> Made {
    let mut h = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&(from, weight), &mut h);
    let name = format!("pwb {:016x}", std::hash::Hasher::finish(&h));
    let f = std::panic::catch_unwind(|| font::plain(b, weight, &name)).ok().flatten()?;
    let mut n = 0u32;
    // SAFETY: a whole font in memory, which Windows copies.
    let ok = unsafe { !AddFontMemResourceEx(f.as_ptr() as _, f.len() as u32, null_mut(), &mut n).is_null() } && n > 0;
    ok.then(|| (name, Arc::new(font::covered(&f))))
}

/// One font to draw with. A page's own font lists the characters it has; what it lacks goes to the next.
#[derive(Clone)]
struct Cut {
    h: H,
    up: f32,
    down: f32,
    covers: Option<Arc<Vec<(u32, u32)>>>,
}

pub struct Gdi {
    pub dc: H,
    /// Screen pixels per CSS pixel.
    pub scale: f32,
    fonts: HashMap<Font, Vec<Cut>>,
    /// Whose fonts may be used; empty for the browser's own windows.
    site: String,
    pub sizes: Arc<HashMap<String, (f32, f32)>>,
}

impl Gdi {
    pub fn new(scale: f32, sizes: Arc<HashMap<String, (f32, f32)>>) -> Self {
        Gdi::on("", scale, sizes)
    }
    /// For a page, with the fonts its site brought.
    pub fn on(site: &str, scale: f32, sizes: Arc<HashMap<String, (f32, f32)>>) -> Self {
        Gdi { dc: unsafe { CreateCompatibleDC(null_mut()) }, scale, fonts: HashMap::new(), site: site.into(), sizes }
    }

    fn cuts(&mut self, f: &Font) -> Vec<Cut> {
        if let Some(v) = self.fonts.get(f) {
            return v.clone();
        }
        let mut out: Vec<Cut> = vec![];
        let mut last = None;
        for name in f.family.split(',') {
            let n = crate::css::plain(name.trim().trim_matches(['"', '\'']).trim());
            let n = n.as_str();
            let own = (!self.site.is_empty()).then(|| BROUGHT.read().ok()?.as_ref()?.get(&(self.site.clone(), n.to_lowercase())).cloned()).flatten();
            if let Some(own) = own {
                // An upright face can be slanted by Windows, but a slanted one is the last choice for upright words.
                let some: Vec<&Brought> = if own.iter().any(|b| b.italic == f.italic) { own.iter().filter(|b| b.italic == f.italic).collect() } else { own.iter().collect() };
                let weights: Vec<u16> = some.iter().map(|b| b.weight).collect();
                if let Some(b) = font::nearest(&weights, f.weight).map(|i| some[i]) {
                    // Thickened only when bold is wanted and the page brought nothing near it.
                    let bold = f.weight >= 600 && b.weight < 600;
                    out.push(self.cut(f, &b.name, if bold { 700 } else { 400 }, f.italic && !b.italic, Some(b.covers.clone())));
                }
            } else if let Some(n) = local(n) {
                last = Some(n);
                break;
            }
        }
        let last = last.unwrap_or_else(|| if f.family.trim().is_empty() { "Times New Roman".into() } else { "Segoe UI".into() });
        out.push(self.cut(f, &last, f.weight, f.italic, None));
        self.fonts.insert(f.clone(), out.clone());
        out
    }

    fn cut(&self, f: &Font, name: &str, weight: u16, italic: bool, covers: Option<Arc<Vec<(u32, u32)>>>) -> Cut {
        unsafe {
            let mut l: LOGFONTW = std::mem::zeroed();
            l.lfHeight = -((f.size10 as f32 / 10.0 * self.scale).round().max(1.0) as i32);
            l.lfWeight = weight as i32;
            l.lfItalic = italic as u8;
            l.lfCharSet = 1;
            l.lfQuality = 5;
            for (d, s) in l.lfFaceName.iter_mut().take(31).zip(name.encode_utf16()) {
                *d = s;
            }
            let h = CreateFontIndirectW(&l);
            let old = SelectObject(self.dc, h);
            let mut t: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(self.dc, &mut t);
            SelectObject(self.dc, old);
            Cut { h, up: t.tmAscent as f32 / self.scale, down: t.tmDescent as f32 / self.scale, covers }
        }
    }

    /// Text in stretches that one font can draw, and which font.
    fn runs<'a>(cuts: &[Cut], text: &'a str) -> Vec<(usize, &'a str)> {
        if cuts.len() == 1 {
            return vec![(0, text)];
        }
        let has = |c: &Cut, ch: char| c.covers.as_ref().is_none_or(|v| { let ch = ch as u32; let i = v.partition_point(|r| r.1 < ch); v.get(i).is_some_and(|r| r.0 <= ch) });
        let (mut out, mut from, mut now) = (vec![], 0, usize::MAX);
        for (i, ch) in text.char_indices() {
            // Marks that join onto a letter stay with it.
            let which = if now != usize::MAX && matches!(ch, '\u{200c}'..='\u{200d}' | '\u{fe00}'..='\u{fe0f}') { now } else { cuts.iter().position(|c| has(c, ch)).unwrap_or(cuts.len() - 1) };
            if which != now {
                if i > from {
                    out.push((now, &text[from..i]));
                }
                (from, now) = (i, which);
            }
        }
        if from < text.len() {
            out.push((now, &text[from..]));
        }
        out
    }

    /// Extra room after each letter, in screen pixels.
    fn space(&self, f: &Font) -> i32 {
        (f.space10 as f32 / 10.0 * self.scale).round() as i32
    }

    /// Words as a mask, for a page's canvas: width, height, how far down the baseline is, and a byte a pixel.
    pub fn mask(&mut self, text: &str, f: &Font) -> Option<(usize, usize, f32, Vec<u8>)> {
        let (w, (up, down)) = (self.width(text, f), self.vertical(f));
        // Room at the sides for letters that lean out.
        let pad = (up * 0.3).ceil() as i32 + 2;
        let (w, h) = (w.ceil() as i32 + 2 * pad, (up + down).ceil() as i32 + 2);
        if text.is_empty() || w as i64 * h as i64 > 40_000_000 {
            return None;
        }
        unsafe {
            let info = BITMAPINFO { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
            let mut bits = null_mut();
            let dc = CreateCompatibleDC(null_mut());
            let bmp = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
            if bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            self.draw(dc, text, f, Rgba(255, 255, 255, 255), pad, 0, RECT { left: 0, top: 0, right: w, bottom: h });
            GdiFlush();
            let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
            let out = px.iter().map(|p| (((p & 255) + (p >> 8 & 255) + (p >> 16 & 255)) / 3) as u8).collect();
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            Some((w as usize, h as usize, up, out)).map(|m| (m.0, m.1, m.2, m.3))
        }
    }

    /// Draw on `dc` with the text's top left at (x, y) in screen pixels.
    pub fn draw(&mut self, dc: H, text: &str, f: &Font, c: Rgba, x: i32, y: i32, clip: RECT) {
        let cuts = self.cuts(f);
        let extra = self.space(f);
        let mut x = x;
        unsafe {
            SetBkMode(dc, 1);
            SetTextColor(dc, c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16);
            SetTextCharacterExtra(dc, extra);
            let runs = Gdi::runs(&cuts, text);
            for (i, (n, t)) in runs.iter().enumerate() {
                let w: Vec<u16> = t.encode_utf16().take(8000).collect();
                let old = SelectObject(dc, cuts[*n].h);
                // On one line, whatever each font's height.
                let y = y + ((cuts[0].up - cuts[*n].up) * self.scale).round() as i32;
                ExtTextOutW(dc, x, y, 4, &clip, w.as_ptr(), w.len() as u32, std::ptr::null());
                if i + 1 < runs.len() {
                    let mut z = SIZE::default();
                    GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut z);
                    x += z.cx;
                }
                SelectObject(dc, old);
            }
            SetTextCharacterExtra(dc, 0);
        }
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            for f in self.fonts.values().flatten() {
                DeleteObject(f.h);
            }
            DeleteDC(self.dc);
        }
    }
}

impl Metrics for Gdi {
    fn draws(&mut self, c: char, f: &Font) -> bool {
        self.cuts(f).iter().filter_map(|x| x.covers.as_ref()).any(|v| v.iter().any(|r| (r.0..=r.1).contains(&(c as u32))))
    }
    fn width(&mut self, text: &str, f: &Font) -> f32 {
        let cuts = self.cuts(f);
        let (mut z, mut total) = (SIZE::default(), 0);
        unsafe {
            SetTextCharacterExtra(self.dc, self.space(f));
            for (n, t) in Gdi::runs(&cuts, text) {
                let w: Vec<u16> = t.encode_utf16().collect();
                let old = SelectObject(self.dc, cuts[n].h);
                for part in w.chunks(8000) {
                    GetTextExtentPoint32W(self.dc, part.as_ptr(), part.len() as i32, &mut z);
                    total += z.cx;
                }
                SelectObject(self.dc, old);
            }
            SetTextCharacterExtra(self.dc, 0);
        }
        total as f32 / self.scale
    }
    fn vertical(&mut self, f: &Font) -> (f32, f32) {
        let v = &self.cuts(f)[0];
        (v.up, v.down)
    }
    fn image(&self, src: &str) -> Option<(f32, f32)> {
        self.sizes.get(src).copied()
    }
}
