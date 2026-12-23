//! Fonts and text through GDI.

use super::ffi::*;
use crate::color::Rgba;
use crate::layout::{Font, Metrics};
use std::collections::{HashMap, HashSet};
use std::ptr::null_mut;
use std::sync::{Arc, OnceLock};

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

fn face(list: &str) -> String {
    for name in list.split(',') {
        let n = name.trim().trim_matches(['"', '\'']).trim();
        let low = n.to_lowercase();
        let generic = match low.as_str() {
            "serif" | "ui-serif" | "times" => "Times New Roman",
            "sans-serif" | "helvetica" | "helvetica neue" => "Arial",
            "monospace" | "ui-monospace" | "sfmono-regular" | "menlo" | "monaco" => "Consolas",
            "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" => "Segoe UI",
            "cursive" => "Segoe Script",
            _ => "",
        };
        if !generic.is_empty() {
            return generic.into();
        }
        if !low.is_empty() && installed().contains(&low) {
            return n.into();
        }
    }
    if list.trim().is_empty() { "Times New Roman".into() } else { "Segoe UI".into() }
}

pub struct Gdi {
    pub dc: H,
    /// Screen pixels per CSS pixel.
    pub scale: f32,
    fonts: HashMap<Font, (H, f32, f32)>,
    pub sizes: Arc<HashMap<String, (f32, f32)>>,
}

impl Gdi {
    pub fn new(scale: f32, sizes: Arc<HashMap<String, (f32, f32)>>) -> Self {
        Gdi { dc: unsafe { CreateCompatibleDC(null_mut()) }, scale, fonts: HashMap::new(), sizes }
    }

    fn font(&mut self, f: &Font) -> (H, f32, f32) {
        if let Some(v) = self.fonts.get(f) {
            return *v;
        }
        unsafe {
            let mut l: LOGFONTW = std::mem::zeroed();
            l.lfHeight = -((f.size10 as f32 / 10.0 * self.scale).round().max(1.0) as i32);
            l.lfWeight = f.weight as i32;
            l.lfItalic = f.italic as u8;
            l.lfCharSet = 1;
            l.lfQuality = 5;
            for (d, s) in l.lfFaceName.iter_mut().take(31).zip(face(&f.family).encode_utf16()) {
                *d = s;
            }
            let h = CreateFontIndirectW(&l);
            let old = SelectObject(self.dc, h);
            let mut t: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(self.dc, &mut t);
            SelectObject(self.dc, old);
            let v = (h, t.tmAscent as f32 / self.scale, t.tmDescent as f32 / self.scale);
            self.fonts.insert(f.clone(), v);
            v
        }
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
        let h = self.font(f).0;
        let w: Vec<u16> = text.encode_utf16().take(8000).collect();
        unsafe {
            let old = SelectObject(dc, h);
            SetBkMode(dc, 1);
            SetTextColor(dc, c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16);
            ExtTextOutW(dc, x, y, 4, &clip, w.as_ptr(), w.len() as u32, std::ptr::null());
            SelectObject(dc, old);
        }
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            for f in self.fonts.values() {
                DeleteObject(f.0);
            }
            DeleteDC(self.dc);
        }
    }
}

impl Metrics for Gdi {
    fn width(&mut self, text: &str, f: &Font) -> f32 {
        let h = self.font(f).0;
        let w: Vec<u16> = text.encode_utf16().collect();
        let (mut z, mut total) = (SIZE::default(), 0);
        unsafe {
            let old = SelectObject(self.dc, h);
            for part in w.chunks(8000) {
                GetTextExtentPoint32W(self.dc, part.as_ptr(), part.len() as i32, &mut z);
                total += z.cx;
            }
            SelectObject(self.dc, old);
        }
        total as f32 / self.scale
    }
    fn vertical(&mut self, f: &Font) -> (f32, f32) {
        let v = self.font(f);
        (v.1, v.2)
    }
    fn image(&self, src: &str) -> Option<(f32, f32)> {
        self.sizes.get(src).copied()
    }
}
