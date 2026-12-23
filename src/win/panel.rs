//! The side panel: talk to Claude about the page that's open. Lives on the right of the browser window.

use super::ffi::*;
use super::{brain, private, with};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};

const TALK: i32 = 40;
const TYPE: i32 = 41;
const SEND: i32 = 42;
const KEEP: i32 = 43;
const LOOK: i32 = 44;
const DRIVE: i32 = 45;
const SETUP: i32 = 46;
const HEAD: i32 = 47;

pub const WIDTH: f32 = 380.0;
pub static OPEN: AtomicIsize = AtomicIsize::new(0);

thread_local!(static FONTS: RefCell<Vec<H>> = const { RefCell::new(vec![]) });

pub fn hwnd() -> H {
    OPEN.load(SeqCst) as H
}

/// Show the panel, or put it away.
pub fn toggle(main: H, focus: bool) {
    unsafe {
        if !hwnd().is_null() {
            DestroyWindow(hwnd());
            with(|b| b.resized());
            SetFocus(main);
            return;
        }
        let inst = GetModuleHandleW(null());
        let class = wide("pwb-panel");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 3,
            lpfnWndProc: window,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), 32512 as *const u16),
            hbrBackground: 16 as H,
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: null_mut(),
        });
        let h = CreateWindowExW(0, class.as_ptr(), null(), 0x4200_0000, 0, 0, 10, 10, main, null_mut(), inst, null());
        if h.is_null() {
            return;
        }
        let make = |class: &str, text: &str, style: u32, ex: u32, id: i32| {
            CreateWindowExW(ex, wide(class).as_ptr(), wide(text).as_ptr(), 0x5000_0000 | style, 0, 0, 10, 10, h, id as usize as H, inst, null())
        };
        make("STATIC", "Claude", 0, 0, HEAD);
        make("EDIT", "", 0x0020_0000 | 0x0004 | 0x0800 | 0x0040, 0x200, TALK);
        make("EDIT", "", 0x0001_0000 | 0x0020_0000 | 0x0004 | 0x0040 | 0x1000, 0x200, TYPE);
        make("BUTTON", "Send", 0x0001_0000, 0, SEND);
        make("BUTTON", "Keep page", 0x0001_0000, 0, KEEP);
        make("BUTTON", "Original look", 0x0001_0000, 0, LOOK);
        make("BUTTON", drive_words(), 0x0001_0003, 0, DRIVE);
        make("BUTTON", "Set up Claude", 0x0001_0000, 0, SETUP);
        SendMessageW(GetDlgItem(h, TALK), 0xC5, 4 << 20, 0);
        OPEN.store(h as isize, SeqCst);
        with(|b| b.resized());
        with(|b| {
            put(TALK, &b.chat_text());
            SendMessageW(GetDlgItem(h, DRIVE), 0xF1, b.may_drive() as usize, 0);
        });
        end();
        ShowWindow(h, 5);
        if focus {
            SetFocus(GetDlgItem(h, TYPE));
        }
    }
}

unsafe fn put(id: i32, s: &str) {
    SetWindowTextW(GetDlgItem(hwnd(), id), wide(&s.replace("\r\n", "\n").replace('\n', "\r\n")).as_ptr());
}

unsafe fn end() {
    let t = GetDlgItem(hwnd(), TALK);
    SendMessageW(t, 0xB1, usize::MAX >> 1, -1);
    SendMessageW(t, 0xB1, 1 << 30, 1 << 30);
    SendMessageW(t, 0xB7, 0, 0);
}

/// Show the conversation as it stands. `busy` while Claude is thinking.
pub fn refresh(text: &str, busy: bool) {
    if hwnd().is_null() {
        return;
    }
    unsafe {
        put(TALK, text);
        end();
        EnableWindow(GetDlgItem(hwnd(), SEND), !busy as i32);
        ShowWindow(GetDlgItem(hwnd(), SETUP), if brain::ready() && !text.contains("needs you to sign in") { 0 } else { 5 });
    }
}

fn drive_words() -> &'static str {
    if private::on() { "Let Claude drive in private mode (it sees these pages)" } else { "Let Claude drive from your other chats" }
}

/// Private mode has a tick of its own.
pub fn label_drive(on: bool) {
    if !hwnd().is_null() {
        unsafe {
            put(DRIVE, drive_words());
            SendMessageW(GetDlgItem(hwnd(), DRIVE), 0xF1, on as usize, 0);
        }
    }
}

pub fn label_look(text: &str) {
    if !hwnd().is_null() {
        unsafe { put(LOOK, text) };
    }
}

/// Fit the panel to the right edge of the window.
pub fn place(right: i32, height: i32, dpi: f32) -> i32 {
    let h = hwnd();
    if h.is_null() {
        return 0;
    }
    let k = |v: f32| (v * dpi).round() as i32;
    let w = k(WIDTH).min(right / 2);
    unsafe {
        let make = |px: f32, weight: i32| {
            let mut l: LOGFONTW = std::mem::zeroed();
            l.lfHeight = -k(px);
            l.lfWeight = weight;
            l.lfQuality = 5;
            l.lfCharSet = 1;
            for (d, c) in l.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
                *d = c;
            }
            CreateFontIndirectW(&l)
        };
        let fonts = vec![make(14.0, 400), make(15.0, 400), make(18.0, 600)];
        let at = |id: i32, f: usize, x: i32, y: i32, cw: i32, ch: i32| {
            let c = GetDlgItem(h, id);
            SendMessageW(c, 0x30, fonts[f] as usize, 1);
            SetWindowPos(c, null_mut(), x, y, cw.max(1), ch.max(1), 0x14);
        };
        SetWindowPos(h, null_mut(), right - w, 0, w, height, 0x14);
        let (g, inner) = (k(10.0), w - 2 * k(10.0));
        let foot = height - k(40.0);
        let typed = foot - k(38.0) - k(84.0);
        at(HEAD, 2, g, k(10.0), inner - k(130.0), k(28.0));
        at(SETUP, 0, w - g - k(122.0), k(8.0), k(122.0), k(30.0));
        at(TALK, 1, g, k(46.0), inner, typed - k(46.0) - k(8.0));
        at(TYPE, 1, g, typed, inner, k(78.0));
        at(SEND, 0, w - g - k(76.0), foot - k(38.0), k(76.0), k(32.0));
        at(KEEP, 0, g, foot - k(38.0), k(96.0), k(32.0));
        at(LOOK, 0, g + k(104.0), foot - k(38.0), k(112.0), k(32.0));
        at(DRIVE, 0, g, foot + k(4.0), inner, k(28.0));
        FONTS.with(|f| {
            for old in f.replace(fonts) {
                DeleteObject(old);
            }
        });
        InvalidateRect(h, null(), 1);
    }
    w
}

/// Enter sends and Esc closes, before the text box sees them. True when the message was used.
pub unsafe fn takes(m: &MSG) -> bool {
    let h = hwnd();
    if h.is_null() || m.message != 0x0100 || m.hwnd != GetDlgItem(h, TYPE) {
        return false;
    }
    match m.w {
        0x0D if GetKeyState(0x10) >= 0 => {
            PostMessageW(h, 0x0111, SEND as usize, 0);
            true
        }
        0x1B => {
            PostMessageW(h, 0x0010, 0, 0);
            true
        }
        _ => false,
    }
}

unsafe extern "system" fn window(h: H, m: u32, w: usize, l: isize) -> isize {
    match m {
        0x0111 => {
            match ((w & 0xFFFF) as i32, w >> 16) {
                (SEND, 0) => {
                    let e = GetDlgItem(h, TYPE);
                    if with(|b| b.thinking).unwrap_or(true) {
                        return 0;
                    }
                    let mut t = vec![0u16; GetWindowTextLengthW(e) as usize + 1];
                    let n = GetWindowTextW(e, t.as_mut_ptr(), t.len() as i32);
                    let said = String::from_utf16_lossy(&t[..n as usize]).replace("\r\n", "\n").trim().to_string();
                    if !said.is_empty() {
                        put(TYPE, "");
                        with(|b| b.tell(&said));
                    }
                }
                (KEEP, 0) => {
                    with(|b| b.keep_and_archive());
                }
                (LOOK, 0) => {
                    with(|b| b.flip_look());
                }
                (DRIVE, 0) => {
                    let on = SendMessageW(GetDlgItem(h, DRIVE), 0xF0, 0, 0) == 1;
                    with(|b| {
                        if private::on() { b.driven_here = on } else { b.driven = on }
                        b.redraw()
                    });
                }
                (SETUP, 0) => {
                    if let Err(e) = brain::set_up() {
                        with(|b| b.say(e));
                    }
                }
                _ => {}
            }
            return 0;
        }
        0x0010 => {
            let main = with(|b| b.hwnd).unwrap_or(null_mut());
            toggle(main, false);
            return 0;
        }
        0x02 => {
            OPEN.store(0, SeqCst);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
