//! A video's length and a strip of stills from it, through Windows' own decoder.

use super::ffi::*;
use crate::raster::{self, Bitmap};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(v: u32, f: u32) -> i32;
    fn MFCreateAttributes(out: *mut H, n: u32) -> i32;
    fn MFCreateMediaType(out: *mut H) -> i32;
}
#[link(name = "mfreadwrite")]
extern "system" {
    fn MFCreateSourceReaderFromURL(u: *const u16, a: H, out: *mut H) -> i32;
}

const fn kind(a: u32) -> GUID {
    GUID(a, 0, 0x10, [0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71])
}
const MAJOR: GUID = GUID(0x48eba18e, 0xf8c9, 0x4687, [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f]);
const SUB: GUID = GUID(0xf7e34c9a, 0x42e8, 0x4714, [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5]);
const CONVERT: GUID = GUID(0xfb394f3d, 0xccf1, 0x42ee, [0xbb, 0xb3, 0xf9, 0xb8, 0x45, 0xd5, 0x68, 0x1d]);
const SIZE: GUID = GUID(0x1652c33d, 0xd6b2, 0x4012, [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d]);
const STRIDE: GUID = GUID(0x644b4e48, 0x1e02, 0x4516, [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6]);
const LENGTH: GUID = GUID(0x6c990d33, 0xbb8e, 0x477a, [0x85, 0x98, 0x0d, 0x5d, 0x96, 0xfc, 0xd8, 0x8a]);
const SHOWN: GUID = GUID(0xd7388766, 0x18fe, 0x48c6, [0xa1, 0x77, 0xee, 0x89, 0x48, 0x67, 0xc8, 0xc4]);
const NONE: GUID = GUID(0, 0, 0, [0; 8]);
const PICTURE: u32 = 0xFFFF_FFFC;

#[repr(C)]
struct Variant {
    vt: u16,
    pad: [u16; 3],
    v: i64,
    more: i64,
}

type SetNum = unsafe extern "system" fn(H, *const GUID, u32) -> i32;
type SetId = unsafe extern "system" fn(H, *const GUID, *const GUID) -> i32;

/// Seconds long, and `n` stills side by side.
pub fn strip(file: &std::path::Path, n: usize) -> Option<(u64, Bitmap)> {
    look(&file.display().to_string(), n, 150, None)
}

/// One frame of a film on a page, `at` of the way in (0 to 1), no higher than `most`.
pub fn still(film: &str, page: &str, at: f64, most: usize) -> Option<Bitmap> {
    if film.split(['?', '#']).next()?.to_ascii_lowercase().ends_with(".m3u8") {
        return piece(film, page, at, most);
    }
    look(&super::relay::address(film, page)?, 1, most, Some(at)).map(|x| x.1)
}

/// A stream comes in pieces: fetch the one that far in, and look at its middle.
fn piece(film: &str, page: &str, at: f64, most: usize) -> Option<Bitmap> {
    use crate::site::{playlist, Playlist};
    let get = |u: &str| super::net::exchange("GET", u, "", b"", Some(page), super::grab::off(page), &mut String::new()).ok().filter(|r| r.status < 300);
    let mut address = film.to_string();
    for _ in 0..3 {
        let r = get(&address)?;
        match playlist(&String::from_utf8_lossy(&r.body), &r.url) {
            Playlist::Best(u) => address = u,
            Playlist::No(_) => return None,
            Playlist::Pieces(p, end) => {
                let one = &p[((p.len() as f64 * at) as usize).clamp((end == "mp4" && p.len() > 1) as usize, p.len() - 1)];
                // The first piece of an MP4 stream is what the others are read by.
                let mut body = if end == "mp4" { get(&p[0])?.body } else { vec![] };
                body.extend(get(one)?.body);
                let f = std::env::temp_dir().join(format!("pwb-{}-{:?}.{end}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
                std::fs::write(&f, body).ok()?;
                let b = look(&f.display().to_string(), 1, most, Some(0.0));
                let _ = std::fs::remove_file(f);
                return b.map(|b| b.1);
            }
        }
    }
    None
}

fn look(from: &str, n: usize, high: usize, at: Option<f64>) -> Option<(u64, Bitmap)> {
    unsafe {
        CoInitializeEx(null(), 0);
        if MFStartup(0x0002_0070, 1) < 0 {
            return None;
        }
        let (mut a, mut r, mut t) = (null_mut(), null_mut(), null_mut());
        let mut out = None;
        MFCreateAttributes(&mut a, 1);
        method::<SetNum>(a, 21)(a, &CONVERT, 1);
        if MFCreateSourceReaderFromURL(wide(from).as_ptr(), a, &mut r) >= 0 && MFCreateMediaType(&mut t) >= 0 {
            method::<SetId>(t, 24)(t, &MAJOR, &kind(0x7364_6976));
            method::<SetId>(t, 24)(t, &SUB, &kind(22));
            let set = method::<unsafe extern "system" fn(H, u32, *const u32, H) -> i32>(r, 7)(r, PICTURE, null(), t);
            let mut len = Variant { vt: 0, pad: [0; 3], v: 0, more: 0 };
            method::<unsafe extern "system" fn(H, u32, *const GUID, *mut Variant) -> i32>(r, 12)(r, u32::MAX, &LENGTH, &mut len);
            if set >= 0 {
                if let Some((w, h, step, shown)) = layout(r) {
                    out = Some((len.v.max(0) as u64 / 10_000_000, stills(r, w, h, step, shown, len.v, n, high, at)));
                }
            }
        }
        for o in [t, r, a] {
            release(o);
        }
        out
    }
}

/// How frames come: width, height, bytes from one row to the next, and how much of that is picture: the rest is padding.
#[allow(clippy::type_complexity)]
unsafe fn layout(r: H) -> Option<(usize, usize, i32, (usize, usize))> {
    let mut now = null_mut();
    if method::<unsafe extern "system" fn(H, u32, *mut H) -> i32>(r, 6)(r, PICTURE, &mut now) < 0 {
        return None;
    }
    let (mut size, mut step) = (0u64, 0u32);
    method::<unsafe extern "system" fn(H, *const GUID, *mut u64) -> i32>(now, 8)(now, &SIZE, &mut size);
    method::<unsafe extern "system" fn(H, *const GUID, *mut u32) -> i32>(now, 7)(now, &STRIDE, &mut step);
    // Where it starts (two numbers of four bytes), then its width and height.
    let (mut area, mut got) = ([0u32; 4], 0u32);
    let some = method::<unsafe extern "system" fn(H, *const GUID, *mut u32, u32, *mut u32) -> i32>(now, 15)(now, &SHOWN, area.as_mut_ptr(), 16, &mut got) >= 0 && got == 16;
    release(now);
    let (w, h) = ((size >> 32) as usize, (size & 0xFFFF_FFFF) as usize);
    (w > 0 && h > 0 && w * h < 60_000_000).then(|| {
        let part = if some && area[0] == 0 && area[1] == 0 { (area[2] as usize, area[3] as usize) } else { (w, h) };
        (w, h, step as i32, (part.0.clamp(1, w), part.1.clamp(1, h)))
    })
}

#[allow(clippy::too_many_arguments)]
unsafe fn stills(r: H, mut w: usize, mut h: usize, mut step: i32, mut shown: (usize, usize), len: i64, n: usize, high: usize, at: Option<f64>) -> Bitmap {
    let sh = if at.is_some() { high.min(shown.1) } else { high };
    let wide = sh * shown.0 / shown.1;
    let sw = if at.is_some() { wide.max(1) } else { wide.clamp(60, 270) };
    let mut all = Bitmap { w: sw * n + 4 * (n - 1), h: sh, px: vec![0xFF10_1014; (sw * n + 4 * (n - 1)) * sh], art: None };
    for i in 0..n {
        let to = Variant { vt: 20, pad: [0; 3], v: at.map_or(len / n as i64 * i as i64 + len / (n as i64 * 2), |k| (len as f64 * k) as i64), more: 0 };
        if to.v > 0 {
            method::<unsafe extern "system" fn(H, *const GUID, *const Variant) -> i32>(r, 8)(r, &NONE, &to);
        }
        let mut s: H = null_mut();
        // A few empty reads are normal just after a jump.
        for _ in 0..40 {
            let (mut which, mut flags, mut time) = (0u32, 0u32, 0i64);
            let ok = method::<unsafe extern "system" fn(H, u32, u32, *mut u32, *mut u32, *mut i64, *mut H) -> i32>(r, 9)(r, PICTURE, 0, &mut which, &mut flags, &mut time, &mut s);
            // Only now does the decoder know how it really lays out its frames.
            if flags & 0x20 != 0 {
                if let Some(n) = layout(r) {
                    (w, h, step, shown) = n;
                }
            }
            // Failed, or at the end.
            if ok < 0 || !s.is_null() || flags & 3 != 0 {
                break;
            }
        }
        if s.is_null() {
            continue;
        }
        let mut b: H = null_mut();
        if method::<unsafe extern "system" fn(H, *mut H) -> i32>(s, 41)(s, &mut b) >= 0 {
            let (mut p, mut most, mut have): (*mut c_void, u32, u32) = (null_mut(), 0, 0);
            if method::<unsafe extern "system" fn(H, *mut *mut c_void, *mut u32, *mut u32) -> i32>(b, 3)(b, &mut p, &mut most, &mut have) >= 0 {
                let row = if step == 0 { w * 4 } else { step.unsigned_abs() as usize };
                if row >= w * 4 && have as usize >= row * (h - 1) + w * 4 {
                    let mut full = Bitmap { w, h, px: Vec::with_capacity(w * h), art: None };
                    for y in 0..h {
                        let y = if step < 0 { h - 1 - y } else { y };
                        let line = std::slice::from_raw_parts((p as *const u8).add(y * row), w * 4);
                        full.px.extend(line.chunks_exact(4).map(|c| 0xFF00_0000 | (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32));
                    }
                    if shown != (w, h) {
                        full = Bitmap { w: shown.0, h: shown.1, px: full.px.chunks_exact(w).take(shown.1).flat_map(|r| &r[..shown.0]).copied().collect(), art: None };
                    }
                    let small = raster::scale(&full, sw, sh);
                    for y in 0..sh {
                        let at = y * all.w + i * (sw + 4);
                        all.px[at..at + sw].copy_from_slice(&small.px[y * sw..(y + 1) * sw]);
                    }
                }
                method::<unsafe extern "system" fn(H) -> i32>(b, 4)(b);
            }
            release(b);
        }
        release(s);
    }
    all
}
