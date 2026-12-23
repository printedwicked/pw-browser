//! Windows Hello: a fingerprint, face or PIN before saved sign-ins are used.

use super::ffi::*;
use std::ptr::{null, null_mut};

#[link(name = "runtimeobject")]
extern "system" {
    fn RoInitialize(kind: u32) -> i32;
    fn RoGetActivationFactory(class: H, iid: *const GUID, out: *mut H) -> i32;
    fn WindowsCreateString(s: *const u16, n: u32, out: *mut H) -> i32;
    fn WindowsDeleteString(s: H) -> i32;
}

const STATICS: GUID = GUID(0xAF4F3F91, 0x564C, 0x4DDC, [0xB8, 0xB5, 0x97, 0x34, 0x47, 0x62, 0x7C, 0x65]);
const INTEROP: GUID = GUID(0x39E050C3, 0x4E74, 0x441A, [0x8D, 0xC0, 0xB8, 0x11, 0x04, 0xDF, 0x94, 0x9C]);
const RESULT: GUID = GUID(0xFD596FFD, 0x2318, 0x558F, [0x9D, 0xBE, 0xD2, 0x1D, 0xF4, 0x37, 0x64, 0xA5]);
const INFO: GUID = GUID(0x00000036, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

type Query = unsafe extern "system" fn(H, *const GUID, *mut H) -> i32;
type GetNum = unsafe extern "system" fn(H, *mut i32) -> i32;

unsafe fn text(s: &str) -> H {
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut h = null_mut();
    WindowsCreateString(w.as_ptr(), w.len() as u32, &mut h);
    h
}

unsafe fn factory(iid: &GUID) -> H {
    RoInitialize(1);
    let (class, mut f) = (text("Windows.Security.Credentials.UI.UserConsentVerifier"), null_mut());
    RoGetActivationFactory(class, iid, &mut f);
    WindowsDeleteString(class);
    f
}

/// Wait for an answer that arrives later. None if it never does.
unsafe fn wait(op: H, seconds: u32) -> Option<i32> {
    if op.is_null() {
        return None;
    }
    let (mut info, mut out) = (null_mut(), None);
    if method::<Query>(op, 0)(op, &INFO, &mut info) >= 0 {
        for _ in 0..seconds * 10 {
            let mut state = 0;
            method::<GetNum>(info, 7)(info, &mut state);
            if state == 1 {
                let mut v = -1;
                out = (method::<GetNum>(op, 8)(op, &mut v) >= 0).then_some(v);
            }
            if state != 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        release(info);
    }
    release(op);
    out
}

/// Is Hello set up on this computer?
pub fn ready() -> bool {
    unsafe {
        let f = factory(&STATICS);
        if f.is_null() {
            return false;
        }
        let mut op = null_mut();
        method::<unsafe extern "system" fn(H, *mut H) -> i32>(f, 6)(f, &mut op);
        release(f);
        wait(op, 10) == Some(0)
    }
}

/// Ask, over the browser's window. True only for a clear yes. Call it off the window's thread.
pub fn ask(why: &str) -> bool {
    unsafe {
        let f = factory(&INTEROP);
        if f.is_null() {
            return false;
        }
        let main = FindWindowW(wide("pwb-window").as_ptr(), null());
        let (msg, mut op) = (text(why), null_mut());
        method::<unsafe extern "system" fn(H, H, H, *const GUID, *mut H) -> i32>(f, 6)(f, main, msg, &RESULT, &mut op);
        WindowsDeleteString(msg);
        release(f);
        wait(op, 120) == Some(0)
    }
}
