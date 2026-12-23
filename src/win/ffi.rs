//! The handful of Windows calls this browser makes, declared by hand.
#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::c_void;

pub type H = *mut c_void;
pub type WndProc = unsafe extern "system" fn(H, u32, usize, isize) -> isize;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct POINT { pub x: i32, pub y: i32 }
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SIZE { pub cx: i32, pub cy: i32 }
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RECT { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }
#[repr(C)]
pub struct MSG { pub hwnd: H, pub message: u32, pub w: usize, pub l: isize, pub time: u32, pub pt: POINT, pub private: u32 }
#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32, pub style: u32, pub lpfnWndProc: WndProc, pub cbClsExtra: i32, pub cbWndExtra: i32, pub hInstance: H, pub hIcon: H,
    pub hCursor: H, pub hbrBackground: H, pub lpszMenuName: *const u16, pub lpszClassName: *const u16, pub hIconSm: H,
}
#[repr(C)]
pub struct PAINTSTRUCT { pub hdc: H, pub fErase: i32, pub rcPaint: RECT, pub fRestore: i32, pub fIncUpdate: i32, pub rgb: [u8; 32] }
#[repr(C)]
#[derive(Default)]
pub struct BITMAPINFO {
    pub biSize: u32, pub biWidth: i32, pub biHeight: i32, pub biPlanes: u16, pub biBitCount: u16, pub biCompression: u32, pub biSizeImage: u32,
    pub biXPelsPerMeter: i32, pub biYPelsPerMeter: i32, pub biClrUsed: u32, pub biClrImportant: u32, pub colors: [u32; 1],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LOGFONTW {
    pub lfHeight: i32, pub lfWidth: i32, pub lfEscapement: i32, pub lfOrientation: i32, pub lfWeight: i32, pub lfItalic: u8, pub lfUnderline: u8,
    pub lfStrikeOut: u8, pub lfCharSet: u8, pub lfOutPrecision: u8, pub lfClipPrecision: u8, pub lfQuality: u8, pub lfPitchAndFamily: u8,
    pub lfFaceName: [u16; 32],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TEXTMETRICW {
    pub tmHeight: i32, pub tmAscent: i32, pub tmDescent: i32, pub tmInternalLeading: i32, pub tmExternalLeading: i32, pub tmAveCharWidth: i32,
    pub tmMaxCharWidth: i32, pub tmWeight: i32, pub tmOverhang: i32, pub tmDigitizedAspectX: i32, pub tmDigitizedAspectY: i32,
    pub chars: [u16; 4], pub bytes: [u8; 5],
}
#[repr(C)]
pub struct GUID(pub u32, pub u16, pub u16, pub [u8; 8]);
#[repr(C)]
pub struct TRACKMOUSEEVENT { pub cbSize: u32, pub dwFlags: u32, pub hwndTrack: H, pub dwHoverTime: u32 }

#[link(name = "user32")]
extern "system" {
    pub fn RegisterClassExW(c: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: H, menu: H, inst: H, param: *const c_void) -> H;
    pub fn DefWindowProcW(h: H, m: u32, w: usize, l: isize) -> isize;
    pub fn CallWindowProcW(p: isize, h: H, m: u32, w: usize, l: isize) -> isize;
    pub fn GetWindowLongPtrW(h: H, i: i32) -> isize;
    pub fn SetWindowLongPtrW(h: H, i: i32, v: isize) -> isize;
    pub fn GetMessageW(m: *mut MSG, h: H, a: u32, b: u32) -> i32;
    pub fn TranslateMessage(m: *const MSG) -> i32;
    pub fn DispatchMessageW(m: *const MSG) -> isize;
    pub fn PostMessageW(h: H, m: u32, w: usize, l: isize) -> i32;
    pub fn SendMessageW(h: H, m: u32, w: usize, l: isize) -> isize;
    pub fn PostQuitMessage(c: i32);
    pub fn BeginPaint(h: H, p: *mut PAINTSTRUCT) -> H;
    pub fn EndPaint(h: H, p: *const PAINTSTRUCT) -> i32;
    pub fn InvalidateRect(h: H, r: *const RECT, erase: i32) -> i32;
    pub fn GetClientRect(h: H, r: *mut RECT) -> i32;
    pub fn SetWindowPos(h: H, after: H, x: i32, y: i32, w: i32, hh: i32, flags: u32) -> i32;
    pub fn ShowWindow(h: H, c: i32) -> i32;
    pub fn LoadCursorW(i: H, n: *const u16) -> H;
    pub fn SetCursor(c: H) -> H;
    pub fn SetFocus(h: H) -> H;
    pub fn SetCapture(h: H) -> H;
    pub fn ReleaseCapture() -> i32;
    pub fn GetKeyState(k: i32) -> i16;
    pub fn GetKeyboardState(s: *mut u8) -> i32;
    pub fn ToUnicode(k: u32, scan: u32, state: *const u8, out: *mut u16, n: i32, flags: u32) -> i32;
    pub fn SetTimer(h: H, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(h: H, id: usize) -> i32;
    pub fn SetWindowTextW(h: H, t: *const u16) -> i32;
    pub fn GetWindowTextW(h: H, t: *mut u16, n: i32) -> i32;
    pub fn GetWindowTextLengthW(h: H) -> i32;
    pub fn GetDpiForWindow(h: H) -> u32;
    pub fn GetDpiForSystem() -> u32;
    pub fn SetProcessDpiAwarenessContext(c: isize) -> i32;
    pub fn PrintWindow(h: H, dc: H, f: u32) -> i32;
    pub fn DestroyWindow(h: H) -> i32;
    pub fn GetDC(h: H) -> H;
    pub fn ReleaseDC(h: H, dc: H) -> i32;
    pub fn GetForegroundWindow() -> H;
    pub fn ClientToScreen(h: H, p: *mut POINT) -> i32;
    pub fn GetParent(h: H) -> H;
    pub fn MonitorFromWindow(h: H, f: u32) -> H;
    pub fn GetMonitorInfoW(m: H, i: *mut u32) -> i32;
    pub fn GetCursorPos(p: *mut POINT) -> i32;
    pub fn GetWindowRect(h: H, r: *mut RECT) -> i32;
    pub fn CreatePopupMenu() -> H;
    pub fn AppendMenuW(m: H, f: u32, id: usize, t: *const u16) -> i32;
    pub fn TrackPopupMenu(m: H, f: u32, x: i32, y: i32, z: i32, h: H, r: *const RECT) -> i32;
    pub fn DestroyMenu(m: H) -> i32;
    pub fn SystemParametersInfoW(a: u32, n: u32, p: *mut c_void, f: u32) -> i32;
    pub fn IsIconic(h: H) -> i32;
    pub fn FindWindowW(class: *const u16, title: *const u16) -> H;
    pub fn SendMessageTimeoutW(h: H, m: u32, w: usize, l: isize, f: u32, ms: u32, out: *mut usize) -> isize;
    pub fn MessageBoxW(h: H, t: *const u16, c: *const u16, f: u32) -> i32;
    pub fn EnableWindow(h: H, on: i32) -> i32;
    pub fn IsDialogMessageW(h: H, m: *mut MSG) -> i32;
    pub fn SetForegroundWindow(h: H) -> i32;
    pub fn GetDlgItem(h: H, id: i32) -> H;
    pub fn FillRect(dc: H, r: *const RECT, b: H) -> i32;
    pub fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> i32;
    pub fn CreateIconFromResourceEx(b: *const u8, n: u32, icon: i32, ver: u32, w: i32, h: i32, f: u32) -> H;
}
#[repr(C)]
#[derive(Default)]
pub struct PIXELFORMATDESCRIPTOR { pub nSize: u16, pub nVersion: u16, pub dwFlags: u32, pub iPixelType: u8, pub cColorBits: u8, pub rest: [u8; 30] }
#[link(name = "opengl32")]
extern "system" {
    pub fn wglCreateContext(dc: H) -> H;
    pub fn wglDeleteContext(c: H) -> i32;
    pub fn wglMakeCurrent(dc: H, c: H) -> i32;
    pub fn wglGetCurrentContext() -> H;
    pub fn wglGetProcAddress(n: *const u8) -> *const c_void;
}
#[link(name = "gdi32")]
extern "system" {
    pub fn ChoosePixelFormat(dc: H, p: *const PIXELFORMATDESCRIPTOR) -> i32;
    pub fn SetPixelFormat(dc: H, n: i32, p: *const PIXELFORMATDESCRIPTOR) -> i32;
    pub fn CreateCompatibleDC(dc: H) -> H;
    pub fn DeleteDC(dc: H) -> i32;
    pub fn CreateDIBSection(dc: H, i: *const BITMAPINFO, u: u32, bits: *mut *mut c_void, s: H, o: u32) -> H;
    pub fn SelectObject(dc: H, o: H) -> H;
    pub fn DeleteObject(o: H) -> i32;
    pub fn CreateFontIndirectW(f: *const LOGFONTW) -> H;
    pub fn GetTextExtentPoint32W(dc: H, s: *const u16, n: i32, z: *mut SIZE) -> i32;
    pub fn GetTextMetricsW(dc: H, t: *mut TEXTMETRICW) -> i32;
    pub fn ExtTextOutW(dc: H, x: i32, y: i32, o: u32, r: *const RECT, s: *const u16, n: u32, dx: *const i32) -> i32;
    pub fn SetTextCharacterExtra(dc: H, n: i32) -> i32;
    pub fn AddFontMemResourceEx(p: *const c_void, n: u32, x: H, got: *mut u32) -> H;
    pub fn SetTextColor(dc: H, c: u32) -> u32;
    pub fn SetBkColor(dc: H, c: u32) -> u32;
    pub fn SetBkMode(dc: H, m: i32) -> i32;
    pub fn CreateSolidBrush(c: u32) -> H;
    pub fn BitBlt(d: H, x: i32, y: i32, w: i32, h: i32, s: H, sx: i32, sy: i32, op: u32) -> i32;
    pub fn GdiFlush() -> i32;
    pub fn EnumFontFamiliesExW(dc: H, f: *const LOGFONTW, p: unsafe extern "system" fn(*const LOGFONTW, *const c_void, u32, isize) -> i32, l: isize, x: u32) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleHandleW(n: *const u16) -> H;
    pub fn GetProcAddress(m: H, n: *const u8) -> *const c_void;
}
#[link(name = "ole32")]
extern "system" {
    pub fn CoInitializeEx(r: *const c_void, f: u32) -> i32;
    pub fn CoCreateInstance(c: *const GUID, o: H, ctx: u32, i: *const GUID, out: *mut H) -> i32;
}
#[link(name = "dwrite")]
extern "system" {
    pub fn DWriteCreateFactory(kind: u32, i: *const GUID, out: *mut H) -> i32;
}
#[link(name = "shlwapi")]
extern "system" {
    pub fn SHCreateMemStream(p: *const u8, n: u32) -> H;
}
#[link(name = "winhttp")]
extern "system" {
    pub fn WinHttpOpen(agent: *const u16, access: u32, proxy: *const u16, bypass: *const u16, flags: u32) -> H;
    pub fn WinHttpConnect(s: H, host: *const u16, port: u16, r: u32) -> H;
    pub fn WinHttpOpenRequest(c: H, verb: *const u16, path: *const u16, ver: *const u16, referrer: *const u16, accept: *const *const u16, flags: u32) -> H;
    pub fn WinHttpSendRequest(r: H, headers: *const u16, n: u32, body: *const c_void, bn: u32, total: u32, ctx: usize) -> i32;
    pub fn WinHttpReceiveResponse(r: H, x: *mut c_void) -> i32;
    pub fn WinHttpQueryHeaders(r: H, level: u32, name: *const u16, buf: *mut c_void, len: *mut u32, index: *mut u32) -> i32;
    pub fn WinHttpQueryOption(r: H, o: u32, buf: *mut c_void, len: *mut u32) -> i32;
    pub fn WinHttpSetOption(r: H, o: u32, buf: *const c_void, len: u32) -> i32;
    pub fn WinHttpSetTimeouts(r: H, a: i32, b: i32, c: i32, d: i32) -> i32;
    pub fn WinHttpReadData(r: H, buf: *mut c_void, n: u32, got: *mut u32) -> i32;
    pub fn WinHttpCloseHandle(h: H) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn GetLastError() -> u32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|c| *c != 0).chain(std::iter::once(0)).collect()
}

/// Call slot `i` of a COM object's method table.
///
/// # Safety
/// `o` must be a live COM object, and `F` the exact signature of that method.
pub unsafe fn method<F: Copy>(o: H, i: usize) -> F {
    let table = *(o as *const *const *const c_void);
    std::mem::transmute_copy::<*const c_void, F>(&*table.add(i))
}

/// # Safety
/// `o` must be null or a COM object this code owns a reference to.
pub unsafe fn release(o: H) {
    if !o.is_null() {
        method::<unsafe extern "system" fn(H) -> u32>(o, 2)(o);
    }
}

#[repr(C)]
pub struct COPYDATASTRUCT {
    pub dwData: usize,
    pub cbData: u32,
    pub lpData: *const c_void,
}

#[repr(C)]
pub struct BLOB {
    pub cbData: u32,
    pub pbData: *mut u8,
}

#[link(name = "crypt32")]
extern "system" {
    pub fn CryptProtectData(a: *const BLOB, name: *const u16, salt: *const BLOB, r: *const c_void, p: *const c_void, f: u32, out: *mut BLOB) -> i32;
    pub fn CryptUnprotectData(a: *const BLOB, name: *mut *mut u16, salt: *const BLOB, r: *const c_void, p: *const c_void, f: u32, out: *mut BLOB) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn LocalFree(p: *mut c_void) -> *mut c_void;
    pub fn GetLocalTime(t: *mut u16);
    pub fn FileTimeToSystemTime(f: *const u64, t: *mut u16) -> i32;
    pub fn SystemTimeToFileTime(t: *const u16, f: *mut u64) -> i32;
    pub fn SystemTimeToTzSpecificLocalTime(z: *const c_void, utc: *const u16, local: *mut u16) -> i32;
    pub fn GetDynamicTimeZoneInformation(z: *mut c_void) -> u32;
}

#[link(name = "comctl32")]
extern "system" {
    pub fn InitCommonControls();
    pub fn ImageList_Create(w: i32, h: i32, f: u32, n: i32, grow: i32) -> H;
    pub fn ImageList_Add(l: H, b: H, mask: H) -> i32;
    pub fn ImageList_Replace(l: H, i: i32, b: H, mask: H) -> i32;
    pub fn ImageList_Destroy(l: H) -> i32;
}

#[repr(C)]
pub struct TVITEM {
    pub mask: u32,
    pub item: H,
    pub state: u32,
    pub state_mask: u32,
    pub text: *mut u16,
    pub text_max: i32,
    pub image: i32,
    pub image_on: i32,
    pub kids: i32,
    pub param: isize,
}
impl Default for TVITEM {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}
#[repr(C)]
pub struct TVINSERT {
    pub parent: H,
    pub after: H,
    pub item: TVITEM,
}
/// A tree's notification.
#[repr(C)]
pub struct NMTREE {
    pub hwnd: H,
    pub from: usize,
    pub code: u32,
    pub action: u32,
    pub old: TVITEM,
    pub new: TVITEM,
    pub at: POINT,
}

#[repr(C)]
pub struct LVCOLUMN {
    pub mask: u32,
    pub fmt: i32,
    pub cx: i32,
    pub text: *mut u16,
    pub text_max: i32,
    pub sub: i32,
    pub image: i32,
    pub order: i32,
}
#[repr(C)]
pub struct LVITEM {
    pub mask: u32,
    pub item: i32,
    pub sub: i32,
    pub state: u32,
    pub state_mask: u32,
    pub text: *mut u16,
    pub text_max: i32,
    pub image: i32,
    pub param: isize,
    pub indent: i32,
}
/// A list's notification.
#[repr(C)]
pub struct NMLIST {
    pub hwnd: H,
    pub from: usize,
    pub code: u32,
    pub item: i32,
    pub sub: i32,
}

#[link(name = "shell32")]
extern "system" {
    pub fn ShellExecuteW(h: H, verb: *const u16, file: *const u16, args: *const u16, dir: *const u16, show: i32) -> H;
}
