//! Read text aloud into a sound file with a Windows voice.

use super::ffi::*;
use std::ptr::{null, null_mut};

const VOICE: GUID = GUID(0x96749377, 0x3391, 0x11D2, [0x9E, 0xE3, 0x00, 0xC0, 0x4F, 0x79, 0x73, 0x96]);
const IVOICE: GUID = GUID(0x6C44DF74, 0x72B9, 0x4992, [0xA1, 0xEC, 0xEF, 0x99, 0x6E, 0x04, 0x22, 0xD4]);
const STREAM: GUID = GUID(0x715D9C59, 0x4442, 0x11D2, [0x96, 0x05, 0x00, 0xC0, 0x4F, 0x8E, 0xE6, 0x28]);
const ISTREAM: GUID = GUID(0x12E3CCA9, 0x7518, 0x44C5, [0xA5, 0xE7, 0xBA, 0x5A, 0x79, 0xCB, 0x92, 0x9E]);
const WAVE: GUID = GUID(0xC31ADBAE, 0x527F, 0x4FF5, [0xA2, 0x30, 0xF6, 0x2B, 0xB6, 0x1F, 0xF7, 0x0C]);

#[repr(C, packed)]
struct Format(u16, u16, u32, u32, u16, u16, u16);

pub fn to_file(text: &str, wav: &std::path::Path) -> Result<(), String> {
    type Bind = unsafe extern "system" fn(H, *const u16, u32, *const GUID, *const Format, u64) -> i32;
    type SetOut = unsafe extern "system" fn(H, H, i32) -> i32;
    type Speak = unsafe extern "system" fn(H, *const u16, u32, *mut u32) -> i32;
    type Close = unsafe extern "system" fn(H) -> i32;
    unsafe {
        CoInitializeEx(null(), 0);
        let (mut v, mut s) = (null_mut(), null_mut());
        // 22 kHz, 16 bit, one channel.
        let f = Format(1, 1, 22050, 44100, 2, 16, 0);
        let ok = CoCreateInstance(&VOICE, null_mut(), 1, &IVOICE, &mut v) >= 0
            && CoCreateInstance(&STREAM, null_mut(), 1, &ISTREAM, &mut s) >= 0
            && method::<Bind>(s, 17)(s, wide(&wav.display().to_string()).as_ptr(), 3, &WAVE, &f, 0) >= 0
            && method::<SetOut>(v, 13)(v, s, 1) >= 0
            // 16: the text is only text, never markup.
            && method::<Speak>(v, 20)(v, wide(text).as_ptr(), 16, null_mut()) >= 0
            && method::<Close>(s, 18)(s) >= 0;
        release(v);
        release(s);
        if ok { Ok(()) } else { Err("the Windows voice didn't work here".into()) }
    }
}
