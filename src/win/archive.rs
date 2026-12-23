//! The Save button: hand the page's address to PW Archive (VPN only), which fetches it and keeps one self-contained copy.
//!
//! The passphrase is typed into a box here, sent once to the archive's own sign-in, and never stored or logged. What is
//! kept is the archive's session, encrypted by Windows for this user account.

use super::ffi::*;
use super::net;
use super::{icon, with, wire};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::Mutex;

/// The archive's address; a test in a store of its own may name another.
pub fn home() -> String {
    std::env::var("PWB_HOME").and_then(|_| std::env::var("PWB_ARCHIVE")).unwrap_or_else(|_| "http://100.64.0.5:8390".into())
}
pub const OFF: u32 = net::NO_COOKIES | net::NO_REDIRECTS;

/// He closed the passphrase box: don't ask again until the browser is next opened.
pub static DECLINED: AtomicBool = AtomicBool::new(false);
pub static ASKING: AtomicIsize = AtomicIsize::new(0);
static WANTED: Mutex<Option<(String, String)>> = Mutex::new(None);

pub enum Outcome {
    Said(String),
    NeedKey,
}

pub fn want(url: String, title: String) {
    if let Ok(mut w) = WANTED.lock() {
        *w = Some((url, title));
    }
}

/// Ask the archive for a copy of this page. With a passphrase, sign in first.
pub fn save(url: &str, title: &str, mode: &str, key: Option<&str>) -> Outcome {
    if let Some(k) = key {
        match sign_in(k) {
            Ok(true) => {}
            Ok(false) => return Outcome::Said("The archive says that isn't the passphrase. Press Save to try again.".into()),
            Err(e) => return Outcome::Said(e),
        }
    }
    let Some(session) = kept() else { return Outcome::NeedKey };
    let body = format!("{{\"url\":{},\"title\":{},\"mode\":{}}}", quote(url), quote(title), quote(mode));
    let head = format!("Content-Type: application/json\r\nX-PW-Archive: 1\r\nCookie: pwa={session}\r\n");
    match net::exchange("POST", &format!("{}/api/fold", home()), &head, body.as_bytes(), None, OFF, &mut String::new()) {
        Ok(r) if r.status == 200 && !String::from_utf8_lossy(&r.body).contains("\"refused\"") => Outcome::Said("PW Archive has it and is making its copy now.".into()),
        Ok(r) if r.status == 401 && key.is_none() => Outcome::NeedKey,
        Ok(r) if r.status == 403 || r.status == 200 => Outcome::Said("PW Archive won't save that address.".into()),
        Ok(r) => Outcome::Said(format!("PW Archive couldn't save it (status {}).", r.status)),
        Err(_) => Outcome::Said(unreachable()),
    }
}

fn unreachable() -> String {
    "Couldn't reach PW Archive. Check the VPN is on, and that the archive is unlocked (100.64.0.5:8392).".into()
}

pub fn sign_in(key: &str) -> Result<bool, String> {
    let body = format!("{{\"key\":{}}}", quote(key));
    let r = net::exchange("POST", &format!("{}/login", home()), "Content-Type: application/json\r\n", body.as_bytes(), None, OFF, &mut String::new()).map_err(|_| unreachable())?;
    let cookie = r.head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case("set-cookie").then(|| v.trim().strip_prefix("pwa=")).flatten().map(|v| v.split(';').next().unwrap_or("").to_string())
    });
    match cookie.filter(|c| r.status == 303 && !c.is_empty()) {
        Some(c) => {
            keep(&c);
            Ok(true)
        }
        None => Ok(false),
    }
}

/// A JSON string.
pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                o.push('\\');
                o.push(c)
            }
            c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn file() -> Option<std::path::PathBuf> {
    Some(wire::path()?.join("archive-session"))
}

pub fn sealed(data: &[u8], open: bool) -> Option<Vec<u8>> {
    let input = BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        // 1: never show a prompt.
        let ok = if open { CryptUnprotectData(&input, null_mut(), null(), null(), null(), 1, &mut out) } else { CryptProtectData(&input, null(), null(), null(), null(), 1, &mut out) };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

pub fn kept() -> Option<String> {
    let s = String::from_utf8(sealed(&std::fs::read(file()?).ok()?, true)?).ok()?;
    s.bytes().all(|b| b.is_ascii_graphic()).then_some(s)
}

fn keep(session: &str) {
    if let (Some(f), Some(s)) = (file(), sealed(session.as_bytes(), false)) {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, s);
    }
}

// ---- the passphrase box

pub fn ask(main: H) {
    unsafe {
        let old = ASKING.load(SeqCst) as H;
        if !old.is_null() {
            SetForegroundWindow(old);
            return;
        }
        let inst = GetModuleHandleW(null());
        let class = wide("pwb-ask");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 3,
            lpfnWndProc: window,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: icon(),
            hCursor: LoadCursorW(null_mut(), 32512 as *const u16),
            hbrBackground: 16 as H,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        });
        let dpi = GetDpiForWindow(main) as f32 / 96.0;
        let k = |v: f32| (v * dpi) as i32;
        let mut area = RECT::default();
        SystemParametersInfoW(0x30, 0, &mut area as *mut RECT as _, 0);
        let (w, h) = (k(440.0), k(180.0));
        let hwnd = CreateWindowExW(1, class.as_ptr(), wide("Sign in to PW Archive").as_ptr(), 0x00C8_0000, (area.left + area.right - w) / 2, (area.top + area.bottom - h) / 2, w, h, main, null_mut(), inst, null());
        if hwnd.is_null() {
            return;
        }
        let mut l: LOGFONTW = std::mem::zeroed();
        l.lfHeight = -k(14.0);
        l.lfWeight = 400;
        l.lfQuality = 5;
        l.lfCharSet = 1;
        for (d, c) in l.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *d = c;
        }
        let font = CreateFontIndirectW(&l);
        let make = |class: &str, text: &str, style: u32, ex: u32, id: usize, r: [f32; 4]| {
            let c = CreateWindowExW(ex, wide(class).as_ptr(), wide(text).as_ptr(), 0x5000_0000 | style, k(r[0]), k(r[1]), k(r[2]), k(r[3]), hwnd, id as H, inst, null());
            SendMessageW(c, 0x30, font as usize, 1);
            c
        };
        make("STATIC", "Archive passphrase. You only do this once in a while.", 0, 0, 5, [16.0, 14.0, 400.0, 22.0]);
        // Password dots
        let edit = make("EDIT", "", 0x0001_0000 | 0x0080 | 0x0020, 0x200, 3, [16.0, 42.0, 392.0, 28.0]);
        make("BUTTON", if WANTED.lock().is_ok_and(|w| w.is_none()) { "Sign in" } else { "Save the page" }, 0x0001_0001, 0, 1, [196.0, 86.0, 122.0, 34.0]);
        make("BUTTON", "Cancel", 0x0001_0000, 0, 2, [326.0, 86.0, 82.0, 34.0]);
        ASKING.store(hwnd as isize, SeqCst);
        ShowWindow(hwnd, 1);
        SetFocus(edit);
    }
}

unsafe extern "system" fn window(h: H, m: u32, w: usize, l: isize) -> isize {
    match m {
        0x0111 => {
            match w & 0xFFFF {
                1 => {
                    let e = GetDlgItem(h, 3);
                    let mut t = vec![0u16; GetWindowTextLengthW(e) as usize + 1];
                    let n = GetWindowTextW(e, t.as_mut_ptr(), t.len() as i32);
                    let key = String::from_utf16_lossy(&t[..n as usize]);
                    if key.is_empty() {
                        return 0;
                    }
                    DestroyWindow(h);
                    if let Some((url, title)) = WANTED.lock().ok().and_then(|mut w| w.take()) {
                        with(|b| {
                            b.say("Saving to PW Archive...".into());
                            b.archive_as(url, title, Some(key), "page")
                        });
                    } else {
                        // Asked for by private mode, for its locker.
                        let main = with(|b| b.hwnd as usize).unwrap_or(0);
                        std::thread::spawn(move || {
                            super::private::signed_in(sign_in(&key));
                            PostMessageW(main as H, super::MSG_STATUS, 0, 0)
                        });
                    }
                }
                2 => {
                    if let Ok(mut w) = WANTED.lock() {
                        *w = None;
                    }
                    DECLINED.store(true, SeqCst);
                    DestroyWindow(h);
                }
                _ => {}
            }
            return 0;
        }
        0x02 => {
            ASKING.store(0, SeqCst);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
