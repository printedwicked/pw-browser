//! A graphics context for one 3D canvas, on a window nobody sees.

use super::ffi::*;
use super::shelf;
use crate::gpu::Device;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

struct Card { hwnd: H, dc: H, context: H }

/// Make one for the calling thread, which must be the one to use it.
pub fn card() -> Option<Box<dyn Device>> {
    // SAFETY: plain window and context calls; whatever was made is ended by `Drop`, also when a later step fails.
    unsafe {
        // Under HWND_MESSAGE, so it never hears (or holds up) what is sent to every window.
        let hwnd = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), 0x8000_0000, 0, 0, 1, 1, -3isize as H, null_mut(), GetModuleHandleW(null()), null());
        let mut c = Card { hwnd, dc: GetDC(hwnd), context: null_mut() };
        // Draw to window, OpenGL; 32 bits a pixel.
        let p = PIXELFORMATDESCRIPTOR { nSize: 40, nVersion: 1, dwFlags: 0x24, cColorBits: 32, ..Default::default() };
        let n = ChoosePixelFormat(c.dc, &p);
        if n == 0 || SetPixelFormat(c.dc, n, &p) == 0 {
            return none("no pixel format");
        }
        // An old-style context, only to ask for a new one.
        c.context = wglCreateContext(c.dc);
        if c.context.is_null() || !c.current() {
            return none("no context");
        }
        let f = wglGetProcAddress(c"wglCreateContextAttribsARB".as_ptr() as *const u8);
        if (f as usize).wrapping_add(1) <= 4 {
            return none("the driver is too old");
        }
        let make: unsafe extern "system" fn(H, H, *const i32) -> H = std::mem::transmute(f);
        // OpenGL ES if the driver has it, or full OpenGL; either way reading outside a buffer must be harmless (4).
        for (major, minor, profile) in [(3, 2, 4), (3, 1, 4), (3, 0, 4), (4, 6, 1), (4, 5, 1), (4, 3, 1)] {
            let new = make(c.dc, null_mut(), [0x2091, major, 0x2092, minor, 0x2094, 4, 0x9126, profile, 0x8256, 0x8252, 0].as_ptr());
            if !new.is_null() {
                wglMakeCurrent(null_mut(), null_mut());
                wglDeleteContext(std::mem::replace(&mut c.context, new));
                return if c.current() { Some(Box::new(c)) } else { none("the new context doesn't answer") };
            }
        }
        none("the driver can't promise safe drawing")
    }
}
fn none(why: &str) -> Option<Box<dyn Device>> {
    if shelf::QUIET.load(std::sync::atomic::Ordering::SeqCst) {
        eprintln!("3d: {why}");
    }
    None
}

impl Device for Card {
    fn proc(&self, name: &str) -> *const c_void {
        let n: Vec<u8> = name.bytes().chain([0]).collect();
        // SAFETY: a name ended by a zero; the oldest calls are only in the library itself.
        unsafe {
            let p = wglGetProcAddress(n.as_ptr());
            // Drivers also say "no" with 1, 2, 3 or -1.
            if (p as usize).wrapping_add(1) > 4 { p } else { GetProcAddress(GetModuleHandleW(wide("opengl32.dll").as_ptr()), n.as_ptr()) }
        }
    }
    fn current(&self) -> bool {
        // SAFETY: both are ours and alive.
        unsafe { wglGetCurrentContext() == self.context || wglMakeCurrent(self.dc, self.context) != 0 }
    }
}
impl Drop for Card {
    fn drop(&mut self) {
        // SAFETY: made by `card`, on this thread, and ended once.
        unsafe {
            if !self.context.is_null() {
                if wglGetCurrentContext() == self.context {
                    wglMakeCurrent(null_mut(), null_mut());
                }
                wglDeleteContext(self.context);
            }
            ReleaseDC(self.hwnd, self.dc);
            DestroyWindow(self.hwnd);
        }
    }
}
