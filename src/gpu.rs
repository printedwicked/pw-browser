//! A page's 3D canvas (WebGL), drawn by the graphics card's own OpenGL ES driver.
//!
//! The driver trusts whoever calls it, and a web page can't be trusted, so everything that hands it a pointer or a
//! size is checked here first: uploads are measured, new memory is wiped, and nothing is drawn from a buffer that
//! isn't there. Reading past the end of a buffer that is there is the driver's to stop: a context is only accepted if
//! it promises that.

use crate::raster::Bitmap;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::ptr::{null, null_mut};

/// A graphics context made by the system. Dropping it ends it.
pub trait Device {
    fn proc(&self, name: &str) -> *const c_void;
    /// Direct this thread's drawing here.
    fn current(&self) -> bool;
}

trait Arg { fn of(x: f64) -> Self; }
impl Arg for u32 { fn of(x: f64) -> u32 { x as i64 as u32 } }
impl Arg for i32 { fn of(x: f64) -> i32 { x as i64 as i32 } }
impl Arg for f32 { fn of(x: f64) -> f32 { x as f32 } }
impl Arg for u8 { fn of(x: f64) -> u8 { (x != 0.0) as u8 } }
impl Arg for isize { fn of(x: f64) -> isize { x.max(0.0) as isize } }

type Op = fn(*const c_void, &[f64; 12]) -> f64;
macro_rules! back { ($r:expr,) => {{ $r; 0.0 }}; ($r:expr, $t:ty) => { $r as f64 }; }
macro_rules! ops {
    ($($name:ident($($t:ty),*) $(-> $r:ty)?;)*) => {
        /// Calls that take only numbers, which the driver checks itself.
        pub const OPS: &[(&str, Op)] = &[$((stringify!($name), |p, #[allow(unused_variables)] a| {
            #[allow(unused_mut, unused_variables)]
            let mut i = 0..;
            // SAFETY: `p` is this call's address, or it wouldn't be in the table; the types are the ones OpenGL gives.
            let f: extern "system" fn($($t),*) $(-> $r)? = unsafe { std::mem::transmute(p) };
            back!(f($(<$t as Arg>::of(a[{ let k: usize = i.next().unwrap_or(0); k }])),*), $($r)?)
        }),)*];
    };
}
ops! {
    ActiveTexture(u32); AttachShader(u32, u32); BeginQuery(u32, u32); BeginTransformFeedback(u32); BindBufferBase(u32, u32, u32); BindBufferRange(u32, u32, u32, isize, isize); BindRenderbuffer(u32, u32); BindSampler(u32, u32); BindTexture(u32, u32); BindTransformFeedback(u32, u32);
    BlendColor(f32, f32, f32, f32); BlendEquation(u32); BlendEquationSeparate(u32, u32); BlendFunc(u32, u32); BlendFuncSeparate(u32, u32, u32, u32); BlitFramebuffer(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32); CheckFramebufferStatus(u32) -> u32;
    Clear(u32); ClearBufferfi(u32, i32, f32, i32); ClearColor(f32, f32, f32, f32); ClearDepthf(f32); ClearStencil(i32); ColorMask(u8, u8, u8, u8); CompileShader(u32); CopyBufferSubData(u32, u32, isize, isize, isize); CopyTexImage2D(u32, i32, u32, i32, i32, i32, i32, i32);
    CopyTexSubImage2D(u32, i32, i32, i32, i32, i32, i32, i32); CopyTexSubImage3D(u32, i32, i32, i32, i32, i32, i32, i32, i32); CreateProgram() -> u32; CreateShader(u32) -> u32; CullFace(u32); DeleteProgram(u32); DeleteShader(u32); DepthFunc(u32); DepthMask(u8); DepthRangef(f32, f32); DetachShader(u32, u32); Disable(u32);
    DrawArrays(u32, i32, i32); DrawArraysInstanced(u32, i32, i32, i32); Enable(u32); EndQuery(u32); EndTransformFeedback(); Finish(); Flush(); FramebufferRenderbuffer(u32, u32, u32, u32); FramebufferTexture2D(u32, u32, u32, u32, i32); FramebufferTextureLayer(u32, u32, u32, i32, i32); FrontFace(u32); GenerateMipmap(u32);
    IsEnabled(u32) -> u8; LineWidth(f32); LinkProgram(u32); PauseTransformFeedback(); PolygonOffset(f32, f32); ReadBuffer(u32); ResumeTransformFeedback(); SampleCoverage(f32, u8); SamplerParameterf(u32, u32, f32); SamplerParameteri(u32, u32, i32); Scissor(i32, i32, i32, i32);
    StencilFunc(u32, i32, u32); StencilFuncSeparate(u32, u32, i32, u32); StencilMask(u32); StencilMaskSeparate(u32, u32); StencilOp(u32, u32, u32); StencilOpSeparate(u32, u32, u32, u32); TexParameterf(u32, u32, f32); TexParameteri(u32, u32, i32);
    Uniform1f(i32, f32); Uniform2f(i32, f32, f32); Uniform3f(i32, f32, f32, f32); Uniform4f(i32, f32, f32, f32, f32); Uniform1i(i32, i32); Uniform2i(i32, i32, i32); Uniform3i(i32, i32, i32, i32); Uniform4i(i32, i32, i32, i32, i32); Uniform1ui(i32, u32); Uniform2ui(i32, u32, u32); Uniform3ui(i32, u32, u32, u32); Uniform4ui(i32, u32, u32, u32, u32);
    UniformBlockBinding(u32, u32, u32); UseProgram(u32); ValidateProgram(u32); VertexAttrib4f(u32, f32, f32, f32, f32); VertexAttribI4i(u32, i32, i32, i32, i32); VertexAttribI4ui(u32, u32, u32, u32, u32); VertexAttribDivisor(u32, u32); Viewport(i32, i32, i32, i32);
}
/// Calls that take addresses: only made from the methods below.
macro_rules! direct {
    ($($name:ident: fn($($t:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Direct { $($name: extern "system" fn($($t),*) $(-> $r)?,)* }
        impl Direct {
            fn load(d: &dyn Device) -> Option<Direct> {
                // SAFETY: each address is the named call's, checked not to be empty; the types are the ones OpenGL gives.
                $(#[allow(non_snake_case)] let $name = d.proc(concat!("gl", stringify!($name))); if $name.is_null() { return None; })*
                Some(unsafe { Direct { $($name: std::mem::transmute($name),)* } })
            }
        }
    };
}
type P = *const c_void;
type Out = *mut i32;
direct! {
    GetError: fn() -> u32; GetString: fn(u32) -> *const c_char; GetStringi: fn(u32, u32) -> *const c_char; GetIntegerv: fn(u32, Out); GetFloatv: fn(u32, *mut f32); GetIntegeri_v: fn(u32, u32, Out);
    GenBuffers: fn(i32, *mut u32); GenTextures: fn(i32, *mut u32); GenFramebuffers: fn(i32, *mut u32); GenRenderbuffers: fn(i32, *mut u32); GenVertexArrays: fn(i32, *mut u32); GenSamplers: fn(i32, *mut u32); GenQueries: fn(i32, *mut u32); GenTransformFeedbacks: fn(i32, *mut u32);
    DeleteBuffers: fn(i32, *const u32); DeleteTextures: fn(i32, *const u32); DeleteFramebuffers: fn(i32, *const u32); DeleteRenderbuffers: fn(i32, *const u32); DeleteVertexArrays: fn(i32, *const u32); DeleteSamplers: fn(i32, *const u32); DeleteQueries: fn(i32, *const u32); DeleteTransformFeedbacks: fn(i32, *const u32);
    BindBuffer: fn(u32, u32); BindFramebuffer: fn(u32, u32); BindVertexArray: fn(u32); BindRenderbuffer: fn(u32, u32); FramebufferRenderbuffer: fn(u32, u32, u32, u32); RenderbufferStorageMultisample: fn(u32, i32, u32, i32, i32); BlitFramebuffer: fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);
    BufferData: fn(u32, isize, P, u32); BufferSubData: fn(u32, isize, isize, P); MapBufferRange: fn(u32, isize, isize, u32) -> P; UnmapBuffer: fn(u32) -> u8;
    PixelStorei: fn(u32, i32); TexImage2D: fn(u32, i32, i32, i32, i32, i32, u32, u32, P); TexSubImage2D: fn(u32, i32, i32, i32, i32, i32, u32, u32, P); TexImage3D: fn(u32, i32, i32, i32, i32, i32, i32, u32, u32, P); TexSubImage3D: fn(u32, i32, i32, i32, i32, i32, i32, i32, u32, u32, P); TexStorage2D: fn(u32, i32, u32, i32, i32); TexStorage3D: fn(u32, i32, u32, i32, i32, i32);
    ReadPixels: fn(i32, i32, i32, i32, u32, u32, *mut c_void); VertexAttribPointer: fn(u32, i32, u32, u8, i32, isize); VertexAttribIPointer: fn(u32, i32, u32, i32, isize); EnableVertexAttribArray: fn(u32); DisableVertexAttribArray: fn(u32); DrawElementsInstanced: fn(u32, i32, u32, isize, i32); DrawBuffers: fn(i32, *const u32);
    ShaderSource: fn(u32, i32, *const *const c_char, *const i32); GetShaderInfoLog: fn(u32, i32, Out, *mut u8); GetProgramInfoLog: fn(u32, i32, Out, *mut u8); GetShaderiv: fn(u32, u32, Out); GetProgramiv: fn(u32, u32, Out); GetShaderPrecisionFormat: fn(u32, u32, Out, Out);
    GetUniformLocation: fn(u32, *const c_char) -> i32; GetAttribLocation: fn(u32, *const c_char) -> i32; GetFragDataLocation: fn(u32, *const c_char) -> i32; GetUniformBlockIndex: fn(u32, *const c_char) -> u32; BindAttribLocation: fn(u32, u32, *const c_char); GetUniformIndices: fn(u32, i32, *const *const c_char, *mut u32); TransformFeedbackVaryings: fn(u32, i32, *const *const c_char, u32);
    GetActiveUniform: fn(u32, u32, i32, Out, Out, *mut u32, *mut u8); GetActiveAttrib: fn(u32, u32, i32, Out, Out, *mut u32, *mut u8); GetTransformFeedbackVarying: fn(u32, u32, i32, Out, Out, *mut u32, *mut u8); GetActiveUniformBlockName: fn(u32, u32, i32, Out, *mut u8); GetActiveUniformBlockiv: fn(u32, u32, u32, Out); GetActiveUniformsiv: fn(u32, i32, *const u32, u32, Out);
    GetUniformfv: fn(u32, i32, *mut f32); GetUniformiv: fn(u32, i32, Out); GetVertexAttribiv: fn(u32, u32, Out); GetVertexAttribfv: fn(u32, u32, *mut f32); GetBufferParameteriv: fn(u32, u32, Out); GetRenderbufferParameteriv: fn(u32, u32, Out); GetTexParameteriv: fn(u32, u32, Out); GetFramebufferAttachmentParameteriv: fn(u32, u32, u32, Out); GetInternalformativ: fn(u32, u32, u32, i32, Out); GetQueryObjectuiv: fn(u32, u32, *mut u32); GetSamplerParameteriv: fn(u32, u32, Out);
    ClearBufferfv: fn(u32, i32, *const f32); ClearBufferiv: fn(u32, i32, *const i32); ClearBufferuiv: fn(u32, i32, *const u32); Disable: fn(u32); Enable: fn(u32); IsEnabled: fn(u32) -> u8; ColorMask: fn(u8, u8, u8, u8); DepthMask: fn(u8); StencilMask: fn(u32);
    Uniform1fv: fn(i32, i32, *const f32); Uniform2fv: fn(i32, i32, *const f32); Uniform3fv: fn(i32, i32, *const f32); Uniform4fv: fn(i32, i32, *const f32); Uniform1iv: fn(i32, i32, *const f32); Uniform2iv: fn(i32, i32, *const f32); Uniform3iv: fn(i32, i32, *const f32); Uniform4iv: fn(i32, i32, *const f32); Uniform1uiv: fn(i32, i32, *const f32); Uniform2uiv: fn(i32, i32, *const f32); Uniform3uiv: fn(i32, i32, *const f32); Uniform4uiv: fn(i32, i32, *const f32);
    UniformMatrix2fv: fn(i32, i32, u8, *const f32); UniformMatrix3fv: fn(i32, i32, u8, *const f32); UniformMatrix4fv: fn(i32, i32, u8, *const f32); UniformMatrix2x3fv: fn(i32, i32, u8, *const f32); UniformMatrix3x2fv: fn(i32, i32, u8, *const f32); UniformMatrix2x4fv: fn(i32, i32, u8, *const f32); UniformMatrix4x2fv: fn(i32, i32, u8, *const f32); UniformMatrix3x4fv: fn(i32, i32, u8, *const f32); UniformMatrix4x3fv: fn(i32, i32, u8, *const f32);
}

pub const BAD_ENUM: u32 = 0x500;
pub const BAD_VALUE: u32 = 0x501;
pub const BAD_OP: u32 = 0x502;
const NO_MEMORY: u32 = 0x505;
const FB: u32 = 0x8D40;
const FB_READ: u32 = 0x8CA8;
const FB_DRAW: u32 = 0x8CA9;
const COLOR0: u32 = 0x8CE0;
const RB: u32 = 0x8D41;
const UNPACK: u32 = 0x88EC;
const PACK: u32 = 0x88EB;
const SCISSOR: u32 = 0xC11;
/// The most one upload or wiped piece of memory may take.
const MOST: usize = 1 << 30;

/// Which buffers feed the vertex inputs that are switched on.
#[derive(Default, Clone)]
struct Inputs { on: u32, from: [u32; 16] }
#[derive(Clone, Copy, Default)]
pub struct Store { align: usize, row: usize, height: usize, px: usize, rows: usize, images: usize }

/// What a page asked for when it made its context.
#[derive(Clone, Copy)]
pub struct Wants { pub alpha: bool, pub smooth: bool, pub premultiplied: bool, /// Version 1, whose shaders and formats are older.
    pub old: bool }

pub struct Gl {
    d: Direct, ops: Vec<*const c_void>, wants: Wants, w: usize, h: usize,
    /// The canvas itself: what is drawn on, and (when edges are smoothed) the plain copy that is shown.
    canvas: u32, shown: u32, parts: [u32; 3], samples: i32,
    draw_canvas: bool, read_canvas: bool, home: u32, vao: u32, inputs: HashMap<u32, Inputs>,
    unpack: Store, pack: Store, flip: bool, premultiply: bool, errors: Vec<u32>, pub drawn: bool,
    // Last, so it outlives everything above.
    dev: Box<dyn Device>,
}

/// Numbers a pixel is made of, and bytes in each; or one packed number.
fn pixel(format: u32, kind: u32) -> Option<usize> {
    let n = match format { 0x1903 | 0x8D94 | 0x1902 | 0x1906 | 0x1909 => 1, 0x8227 | 0x8228 | 0x190A | 0x84F9 => 2, 0x1907 | 0x8D98 => 3, 0x1908 | 0x8D99 => 4, _ => return None };
    Some(match kind { 0x1400 | 0x1401 => n, 0x1402 | 0x1403 | 0x140B => n * 2, 0x1404..=0x1406 => n * 4, 0x8033 | 0x8034 | 0x8363 => 2, 0x8368 | 0x8C3B | 0x8C3E | 0x84FA => 4, 0x8DAD => 8, _ => return None })
}
/// The format and kind that go with a sized format, for wiping it.
fn plain(sized: u32) -> Option<(u32, u32)> {
    Some(match sized {
        0x8229 => (0x1903, 0x1401), 0x8F94 => (0x1903, 0x1400), 0x822D => (0x1903, 0x140B), 0x822E => (0x1903, 0x1406), 0x8232 => (0x8D94, 0x1401), 0x8231 => (0x8D94, 0x1400), 0x8234 => (0x8D94, 0x1403), 0x8233 => (0x8D94, 0x1402), 0x8236 => (0x8D94, 0x1405), 0x8235 => (0x8D94, 0x1404),
        0x822B => (0x8227, 0x1401), 0x8F95 => (0x8227, 0x1400), 0x822F => (0x8227, 0x140B), 0x8230 => (0x8227, 0x1406), 0x8238 => (0x8228, 0x1401), 0x8237 => (0x8228, 0x1400), 0x823A => (0x8228, 0x1403), 0x8239 => (0x8228, 0x1402), 0x823C => (0x8228, 0x1405), 0x823B => (0x8228, 0x1404),
        0x8051 | 0x8C41 => (0x1907, 0x1401), 0x8D62 => (0x1907, 0x8363), 0x8F96 => (0x1907, 0x1400), 0x8C3A => (0x1907, 0x8C3B), 0x8C3D => (0x1907, 0x8C3E), 0x881B => (0x1907, 0x140B), 0x8815 => (0x1907, 0x1406), 0x8D7D => (0x8D98, 0x1401), 0x8D8F => (0x8D98, 0x1400), 0x8D77 => (0x8D98, 0x1403), 0x8D89 => (0x8D98, 0x1402), 0x8D71 => (0x8D98, 0x1405), 0x8D83 => (0x8D98, 0x1404),
        0x8058 | 0x8C43 => (0x1908, 0x1401), 0x8F97 => (0x1908, 0x1400), 0x8057 => (0x1908, 0x8034), 0x8056 => (0x1908, 0x8033), 0x8059 => (0x1908, 0x8368), 0x881A => (0x1908, 0x140B), 0x8814 => (0x1908, 0x1406), 0x8D7C => (0x8D99, 0x1401), 0x8D8E => (0x8D99, 0x1400), 0x906F => (0x8D99, 0x8368), 0x8D76 => (0x8D99, 0x1403), 0x8D88 => (0x8D99, 0x1402), 0x8D70 => (0x8D99, 0x1405), 0x8D82 => (0x8D99, 0x1404),
        0x81A5 => (0x1902, 0x1403), 0x81A6 => (0x1902, 0x1405), 0x8CAC => (0x1902, 0x1406), 0x88F0 => (0x84F9, 0x84FA), 0x8CAD => (0x84F9, 0x8DAD),
        _ => return None,
    })
}
fn half(x: f32) -> u16 {
    if x <= 0.0 { return 0; }
    if x >= 1.0 { return 0x3C00; }
    let b = x.to_bits();
    let e = (b >> 23) as i32 - 112;
    if e <= 0 { (x * 16_777_216.0) as u16 } else { (e as u16) << 10 | (b >> 13 & 0x3FF) as u16 }
}
/// Rows of pixels as the page laid them out, packed tight. `None` if there aren't enough.
fn tight(b: &[u8], s: Store, (w, h, d): (usize, usize, usize), bpp: usize) -> Option<Vec<u8>> {
    let row = ((if s.row > 0 { s.row } else { w }) * bpp).next_multiple_of(s.align.max(1));
    let image = row.checked_mul(if s.height > 0 { s.height } else { h })?;
    let start = s.images.checked_mul(image)?.checked_add(s.rows.checked_mul(row)?)?.checked_add(s.px * bpp)?;
    let mut out = Vec::with_capacity(w * h * d * bpp);
    for z in 0..d { for y in 0..h { let at = start.checked_add(z * image + y * row)?; out.extend_from_slice(b.get(at..at.checked_add(w * bpp)?)?); } }
    Some(out)
}
/// A picture's pixels in the form a texture wants.
fn convert(p: &Bitmap, flip: bool, premultiply: bool, format: u32, kind: u32) -> Option<Vec<u8>> {
    let bpp = pixel(format, kind)?;
    let mut out = Vec::with_capacity(p.px.len() * bpp);
    for y in 0..p.h {
        let y = if flip { p.h - 1 - y } else { y };
        for &c in &p.px[y * p.w..(y + 1) * p.w] {
            let a = c >> 24;
            let part = |s: u32| { let v = c >> s & 255; if premultiply || a == 255 || a == 0 { v } else { ((v * 255 + a / 2) / a).min(255) } };
            let (r, g, b) = (part(16), part(8), part(0));
            let all = [r, g, b, a];
            let vals: &[u32] = match format { 0x1908 | 0x8D99 => &all, 0x1907 | 0x8D98 => &all[..3], 0x8227 | 0x8228 => &all[..2], 0x1903 | 0x8D94 | 0x1909 => &all[..1], 0x1906 => &all[3..], 0x190A => &[r, a], _ => return None };
            match kind {
                0x1401 => out.extend(vals.iter().map(|v| *v as u8)),
                0x1406 => vals.iter().for_each(|v| out.extend((*v as f32 / 255.0).to_ne_bytes())),
                0x140B => vals.iter().for_each(|v| out.extend(half(*v as f32 / 255.0).to_ne_bytes())),
                0x8363 => out.extend(((r >> 3 << 11 | g >> 2 << 5 | b >> 3) as u16).to_ne_bytes()),
                0x8033 => out.extend(((r >> 4 << 12 | g >> 4 << 8 | b >> 4 << 4 | a >> 4) as u16).to_ne_bytes()),
                0x8034 => out.extend(((r >> 3 << 11 | g >> 3 << 6 | b >> 3 << 1 | a >> 7) as u16).to_ne_bytes()),
                _ => return None,
            }
        }
    }
    Some(out)
}
fn cstr(s: &str) -> CString { CString::new(s.replace('\0', "")).unwrap_or_default() }

/// Where one upload goes.
#[derive(Clone, Copy, Debug)]
pub struct Place { pub deep: bool, pub sub: bool, pub target: u32, pub level: i32, pub inside: u32, pub at: (i32, i32, i32), pub size: (i32, i32, i32), pub format: u32, pub kind: u32 }
pub enum From<'a> { Nothing, Bytes(&'a [u8]), Picture(&'a Bitmap), Buffer(f64) }

impl Gl {
    pub fn new(dev: Box<dyn Device>, wants: Wants, w: usize, h: usize) -> Option<Gl> {
        if !dev.current() { return None; }
        let d = Direct::load(&*dev)?;
        let ops: Vec<_> = OPS.iter().map(|o| dev.proc(&format!("gl{}", o.0))).collect();
        if ops.iter().any(|p| p.is_null()) { return None; }
        let mut gl = Gl { d, ops, wants, w: 0, h: 0, canvas: 0, shown: 0, parts: [0; 3], samples: 0, draw_canvas: true, read_canvas: true, home: 0, vao: 0, inputs: HashMap::new(), unpack: Store { align: 4, ..Store::default() }, pack: Store { align: 4, ..Store::default() }, flip: false, premultiply: false, errors: vec![], drawn: false, dev };
        (gl.d.GenVertexArrays)(1, &mut gl.home);
        (gl.d.BindVertexArray)(gl.home);
        gl.vao = gl.home;
        (gl.d.PixelStorei)(0xCF5, 1);
        (gl.d.PixelStorei)(0xD05, 1);
        // What version 2 always has on: restarting strips, and (full OpenGL only) shaders that size points.
        (gl.d.Enable)(0x8D69);
        (gl.d.Enable)(0x8642);
        if wants.smooth { gl.samples = gl.int(0x8D57).clamp(0, 4); }
        gl.size(w, h);
        while (gl.d.GetError)() != 0 {}
        Some(gl)
    }
    /// Every use starts here: another canvas may have had the driver's ear.
    pub fn wake(&self) -> bool { self.dev.current() }
    pub fn int(&self, what: u32) -> i32 { let mut o = [0i32; 64]; (self.d.GetIntegerv)(what, o.as_mut_ptr()); o[0] }
    pub fn fail(&mut self, e: u32) { if self.errors.len() < 8 && !self.errors.contains(&e) { self.errors.push(e); } }
    pub fn error(&mut self) -> u32 { if self.errors.is_empty() { (self.d.GetError)() } else { self.errors.remove(0) } }

    /// A new, empty canvas of this size.
    pub fn size(&mut self, w: usize, h: usize) {
        let most = self.int(0x84E8).min(8192) as usize;
        let (w, h) = (w.clamp(1, most), h.clamp(1, most));
        (self.w, self.h) = (w, h);
        let (rb, fr, fd) = (self.int(0x8CA7) as u32, self.int(0x8CAA) as u32, self.int(0x8CA6) as u32);
        let (canvas, shown) = (self.canvas, self.shown);
        let old = std::mem::take(&mut self.parts);
        (self.d.GenRenderbuffers)(3, self.parts.as_mut_ptr());
        if canvas == 0 { (self.d.GenFramebuffers)(1, &mut self.canvas); (self.d.GenFramebuffers)(1, &mut self.shown); }
        let part = |s: &Gl, id: u32, samples: i32, kind: u32, fb: u32, at: u32| { (s.d.BindRenderbuffer)(RB, id); (s.d.RenderbufferStorageMultisample)(RB, samples, kind, w as i32, h as i32); (s.d.BindFramebuffer)(FB, fb); (s.d.FramebufferRenderbuffer)(FB, at, RB, id); };
        part(self, self.parts[0], 0, 0x8058, self.shown, COLOR0);
        self.wipe(0x4000);
        part(self, self.parts[1], self.samples, 0x8058, self.canvas, COLOR0);
        part(self, self.parts[2], self.samples, 0x88F0, self.canvas, 0x821A);
        self.wipe(0x4500);
        if canvas != 0 { (self.d.DeleteRenderbuffers)(3, old.as_ptr()); }
        (self.d.BindRenderbuffer)(RB, rb);
        let same = |id: u32, s: &Gl| if canvas == 0 || id == canvas || id == shown { s.canvas } else { id };
        (self.d.BindFramebuffer)(FB_READ, same(fr, self));
        (self.d.BindFramebuffer)(FB_DRAW, same(fd, self));
        self.drawn = true;
    }
    /// Empty what is being drawn on: 0x4000 colour, 0x100 depth, 0x400 stencil.
    fn wipe(&self, what: u32) {
        let mut mask = [0i32; 4];
        (self.d.GetIntegerv)(0xC23, mask.as_mut_ptr());
        let (depth, stencil, cut) = (self.int(0xB72), self.int(0xB98) as u32, (self.d.IsEnabled)(SCISSOR));
        (self.d.ColorMask)(1, 1, 1, 1);
        (self.d.DepthMask)(1);
        (self.d.StencilMask)(!0);
        (self.d.Disable)(SCISSOR);
        if what & 0x4000 != 0 { (self.d.ClearBufferfv)(0x1800, 0, [0f32; 4].as_ptr()); }
        if what & 0x100 != 0 { (self.d.ClearBufferfv)(0x1801, 0, [1f32].as_ptr()); }
        if what & 0x400 != 0 { (self.d.ClearBufferiv)(0x1802, 0, [0i32].as_ptr()); }
        (self.d.ColorMask)(mask[0] as u8, mask[1] as u8, mask[2] as u8, mask[3] as u8);
        (self.d.DepthMask)(depth as u8);
        (self.d.StencilMask)(stencil);
        if cut != 0 { (self.d.Enable)(SCISSOR); }
    }
    /// Copy the smoothed canvas to the plain one.
    fn settle(&self) {
        let (fr, fd, cut) = (self.int(0x8CAA) as u32, self.int(0x8CA6) as u32, (self.d.IsEnabled)(SCISSOR));
        (self.d.BindFramebuffer)(FB_READ, self.canvas);
        (self.d.BindFramebuffer)(FB_DRAW, self.shown);
        (self.d.Disable)(SCISSOR);
        let (w, h) = (self.w as i32, self.h as i32);
        (self.d.BlitFramebuffer)(0, 0, w, h, 0, 0, w, h, 0x4000, 0x2600);
        if cut != 0 { (self.d.Enable)(SCISSOR); }
        (self.d.BindFramebuffer)(FB_READ, fr);
        (self.d.BindFramebuffer)(FB_DRAW, fd);
    }
    /// What the canvas looks like now.
    pub fn picture(&mut self) -> Bitmap {
        self.drawn = false;
        self.settle();
        let (fr, pbo) = (self.int(0x8CAA) as u32, self.int(0x88ED) as u32);
        (self.d.BindFramebuffer)(FB_READ, self.shown);
        (self.d.BindBuffer)(PACK, 0);
        let mut px = vec![0u32; self.w * self.h];
        (self.d.ReadPixels)(0, 0, self.w as i32, self.h as i32, 0x1908, 0x1401, px.as_mut_ptr() as *mut c_void);
        (self.d.BindBuffer)(PACK, pbo);
        (self.d.BindFramebuffer)(FB_READ, fr);
        let Wants { alpha, premultiplied, .. } = self.wants;
        let mut out = Vec::with_capacity(px.len());
        for row in px.chunks(self.w).rev() {
            out.extend(row.iter().map(|p| {
                // Red first in memory; ours has blue first.
                let c = (p & 0xFF00_FF00) | (p & 255) << 16 | (p >> 16 & 255);
                if !alpha { return c | 0xFF00_0000; }
                if premultiplied { return c; }
                let a = c >> 24;
                let f = |s: u32| ((c >> s & 255) * a + 127) / 255 << s;
                a << 24 | f(16) | f(8) | f(0)
            }));
        }
        Bitmap { w: self.w, h: self.h, px: out, art: None }
    }

    pub fn op(&mut self, i: usize, a: &[f64; 12]) -> f64 {
        let Some(&(name, f)) = OPS.get(i) else { return 0.0 };
        let mut a = *a;
        match name {
            "DrawArrays" | "DrawArraysInstanced" => { if !self.fed() { return 0.0; } self.drawn |= self.draw_canvas; }
            "Clear" | "ClearBufferfi" | "BlitFramebuffer" => self.drawn |= self.draw_canvas,
            // The canvas can't be copied from while its edges are being smoothed.
            "CopyTexImage2D" | "CopyTexSubImage2D" | "CopyTexSubImage3D" if self.read_canvas => { self.settle(); (self.d.BindFramebuffer)(FB_READ, self.shown); let r = f(self.ops[i], &a); (self.d.BindFramebuffer)(FB_READ, self.canvas); return r; }
            // The canvas's own parts aren't the page's to change.
            "FramebufferRenderbuffer" | "FramebufferTexture2D" | "FramebufferTextureLayer" if (if a[0] as u32 == FB_READ { self.read_canvas } else { self.draw_canvas }) => { self.fail(BAD_OP); return 0.0; }
            "ReadBuffer" if self.read_canvas => if a[0] as u32 == 0x405 { a[0] = COLOR0 as f64 } else if a[0] != 0.0 { self.fail(BAD_OP); return 0.0; },
            "Enable" | "Disable" if !matches!(a[0] as u32, 0xBE2 | 0xB44 | 0xB71 | 0xBD0 | 0x8037 | 0x809E | 0x80A0 | 0xC11 | 0xB90 | 0x8C89) => { self.fail(BAD_ENUM); return 0.0; }
            _ => {}
        }
        f(self.ops[i], &a)
    }
    pub fn make(&mut self, kind: u32) -> u32 {
        let mut o = 0;
        let d = &self.d;
        [d.GenBuffers, d.GenTextures, d.GenFramebuffers, d.GenRenderbuffers, d.GenVertexArrays, d.GenSamplers, d.GenQueries, d.GenTransformFeedbacks].get(kind as usize).map(|f| f(1, &mut o));
        o
    }
    pub fn drop_one(&mut self, kind: u32, id: u32) {
        if id == 0 || (kind == 2 && (id == self.canvas || id == self.shown)) || (kind == 3 && self.parts.contains(&id)) || (kind == 4 && id == self.home) { return; }
        if kind == 0 { if let Some(v) = self.inputs.get_mut(&self.vao) { v.from.iter_mut().filter(|b| **b == id).for_each(|b| *b = 0); } }
        if kind == 4 { self.inputs.remove(&id); if self.vao == id { self.vertex_array(0); } }
        if kind == 2 { for (at, what) in [(FB_READ, 0x8CAA), (FB_DRAW, 0x8CA6)] { if self.int(what) as u32 == id { self.framebuffer(at, 0); } } }
        let d = &self.d;
        [d.DeleteBuffers, d.DeleteTextures, d.DeleteFramebuffers, d.DeleteRenderbuffers, d.DeleteVertexArrays, d.DeleteSamplers, d.DeleteQueries, d.DeleteTransformFeedbacks].get(kind as usize).map(|f| f(1, &id));
    }
    pub fn buffer(&mut self, target: u32, id: u32) { (self.d.BindBuffer)(target, id); }
    /// Zero is the canvas.
    pub fn framebuffer(&mut self, target: u32, id: u32) {
        if target != FB_READ { self.draw_canvas = id == 0; }
        if target != FB_DRAW { self.read_canvas = id == 0; }
        (self.d.BindFramebuffer)(target, if id == 0 { self.canvas } else { id });
    }
    pub fn vertex_array(&mut self, id: u32) { self.vao = if id == 0 { self.home } else { id }; (self.d.BindVertexArray)(self.vao); }
    pub fn input(&mut self, i: u32, on: bool) {
        if i >= 16 { return self.fail(BAD_VALUE); }
        let v = self.inputs.entry(self.vao).or_default();
        if on { v.on |= 1 << i; (self.d.EnableVertexAttribArray)(i) } else { v.on &= !(1 << i); (self.d.DisableVertexAttribArray)(i) }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn pointer(&mut self, whole: bool, i: u32, n: i32, kind: u32, norm: bool, stride: i32, at: f64) {
        let b = self.int(0x8894) as u32;
        if i >= 16 || !(0.0..=1e12).contains(&at) || !(0..=255).contains(&stride) { return self.fail(BAD_VALUE); }
        // With no buffer, the offset would be taken for an address.
        if b == 0 { return self.fail(BAD_OP); }
        self.inputs.entry(self.vao).or_default().from[i as usize] = b;
        if whole { (self.d.VertexAttribIPointer)(i, n, kind, stride, at as isize) } else { (self.d.VertexAttribPointer)(i, n, kind, norm as u8, stride, at as isize) }
    }
    /// Does everything switched on have a buffer to read from?
    fn fed(&mut self) -> bool {
        let ok = self.inputs.get(&self.vao).is_none_or(|v| (0..16).all(|i| v.on >> i & 1 == 0 || v.from[i] != 0));
        if !ok { self.fail(BAD_OP); }
        ok
    }
    pub fn elements(&mut self, mode: u32, n: i32, kind: u32, at: f64, times: i32) {
        let size = match kind { 0x1401 => 1.0, 0x1403 => 2.0, 0x1405 => 4.0, _ => return self.fail(BAD_ENUM) };
        if n < 0 || times < 0 || !(0.0..=1e12).contains(&at) { return self.fail(BAD_VALUE); }
        let b = self.int(0x8895);
        if b == 0 || at % size != 0.0 || !self.fed() { return self.fail(BAD_OP); }
        let mut have = 0;
        (self.d.GetBufferParameteriv)(0x8893, 0x8764, &mut have);
        if at + n as f64 * size > have as f64 { return self.fail(BAD_OP); }
        self.drawn |= self.draw_canvas;
        (self.d.DrawElementsInstanced)(mode, n, kind, at as isize, times);
    }
    pub fn buffer_data(&mut self, target: u32, data: Option<&[u8]>, size: f64, usage: u32) {
        let zeros;
        let b = match data { Some(b) => b, None => { if !(0.0..=MOST as f64).contains(&size) { return self.fail(NO_MEMORY); } zeros = vec![0u8; size as usize]; &zeros[..] } };
        (self.d.BufferData)(target, b.len() as isize, b.as_ptr() as P, usage);
    }
    pub fn buffer_sub(&mut self, target: u32, at: f64, b: &[u8]) { if !(0.0..=1e12).contains(&at) { return self.fail(BAD_VALUE); } (self.d.BufferSubData)(target, at as isize, b.len() as isize, b.as_ptr() as P); }
    pub fn buffer_read(&mut self, target: u32, at: f64, n: usize) -> Option<Vec<u8>> {
        let mut have = 0;
        (self.d.GetBufferParameteriv)(target, 0x8764, &mut have);
        if !(at >= 0.0 && at + n as f64 <= have as f64) || n == 0 { if n > 0 { self.fail(BAD_VALUE); } return None; }
        let p = (self.d.MapBufferRange)(target, at as isize, n as isize, 1);
        if p.is_null() { return None; }
        // SAFETY: the driver just lent these `n` bytes, inside the buffer, until the unmap below.
        let b = unsafe { std::slice::from_raw_parts(p as *const u8, n) }.to_vec();
        (self.d.UnmapBuffer)(target);
        Some(b)
    }
    /// How rows are laid out in the page's memory.
    pub fn store(&mut self, what: u32, v: f64) {
        if !(0.0..=1e6).contains(&v) { return self.fail(BAD_VALUE); }
        let n = v as usize;
        match what {
            0xCF5 | 0xD05 if !matches!(n, 1 | 2 | 4 | 8) => self.fail(BAD_VALUE),
            0xCF5 => self.unpack.align = n, 0xCF2 => self.unpack.row = n, 0x806E => self.unpack.height = n, 0xCF4 => self.unpack.px = n, 0xCF3 => self.unpack.rows = n, 0x806D => self.unpack.images = n,
            0xD05 => self.pack.align = n, 0xD02 => self.pack.row = n, 0xD04 => self.pack.px = n, 0xD03 => self.pack.rows = n,
            0x9240 => self.flip = v != 0.0, 0x9241 => self.premultiply = v != 0.0, 0x9243 => {}
            _ => self.fail(BAD_ENUM),
        }
    }
    pub fn stored(&self, what: u32) -> Option<f64> { Some(match what { 0xCF5 => self.unpack.align, 0xCF2 => self.unpack.row, 0x806E => self.unpack.height, 0xCF4 => self.unpack.px, 0xCF3 => self.unpack.rows, 0x806D => self.unpack.images, 0xD05 => self.pack.align, 0xD02 => self.pack.row, 0xD04 => self.pack.px, 0xD03 => self.pack.rows, 0x9240 => self.flip as usize, 0x9241 => self.premultiply as usize, _ => return None } as f64) }
    fn upload(&self, p: &Place, inside: u32, kind: u32, data: P) {
        let ((x, y, z), (w, h, d)) = (p.at, p.size);
        match (p.deep, p.sub) {
            (false, false) => (self.d.TexImage2D)(p.target, p.level, inside as i32, w, h, 0, p.format, kind, data),
            (false, true) => (self.d.TexSubImage2D)(p.target, p.level, x, y, w, h, p.format, kind, data),
            (true, false) => (self.d.TexImage3D)(p.target, p.level, inside as i32, w, h, d, 0, p.format, kind, data),
            (true, true) => (self.d.TexSubImage3D)(p.target, p.level, x, y, z, w, h, d, p.format, kind, data),
        }
    }
    pub fn texture(&mut self, p: Place, from: From) {
        let kind = if p.kind == 0x8D61 { 0x140B } else { p.kind };
        let mut inside = p.inside;
        // Version 1 names formats without sizes; the driver wants to know.
        if self.wants.old { inside = match (inside, kind) { (0x1908, 0x1406) => 0x8814, (0x1907, 0x1406) => 0x8815, (0x1908, 0x140B) => 0x881A, (0x1907, 0x140B) => 0x881B, (0x1902, 0x1403) => 0x81A5, (0x1902, 0x1405) => 0x81A6, (0x84F9, _) => 0x88F0, _ => inside }; }
        let Some(bpp) = pixel(p.format, kind) else { return self.fail(BAD_ENUM) };
        let (w, h, d) = p.size;
        if w < 0 || h < 0 || d < 0 { return self.fail(BAD_VALUE); }
        let size = (w as usize, h as usize, d as usize);
        let Some(all) = size.0.checked_mul(size.1).and_then(|n| n.checked_mul(size.2)).and_then(|n| n.checked_mul(bpp)).filter(|n| *n <= MOST) else { return self.fail(NO_MEMORY) };
        let pbo = self.int(0x88EF);
        if let From::Buffer(at) = from {
            if pbo == 0 || !(0.0..=1e12).contains(&at) { return self.fail(BAD_OP); }
            let s = self.unpack;
            let names = [(0xCF5, s.align), (0xCF2, s.row), (0x806E, s.height), (0xCF4, s.px), (0xCF3, s.rows), (0x806D, s.images)];
            for (k, v) in names { (self.d.PixelStorei)(k, v as i32); }
            self.upload(&p, inside, kind, at as usize as P);
            for (k, _) in names { (self.d.PixelStorei)(k, (k == 0xCF5) as i32); }
            return;
        }
        let b = match from {
            From::Picture(pic) if (pic.w, pic.h) == (size.0, size.1) && d == 1 => match convert(pic, self.flip, self.premultiply, p.format, kind) { Some(b) => b, None => return self.fail(BAD_ENUM) },
            From::Bytes(b) => {
                let Some(mut b) = tight(b, self.unpack, size, bpp) else { return self.fail(BAD_OP) };
                let row = size.0 * bpp;
                if self.flip && row > 0 { for image in b.chunks_mut(row * size.1) { let mut rows: Vec<Vec<u8>> = image.chunks(row).map(<[u8]>::to_vec).collect(); rows.reverse(); image.iter_mut().zip(rows.into_iter().flatten()).for_each(|(a, b)| *a = b); } }
                if self.premultiply && p.format == 0x1908 && kind == 0x1401 { for c in b.chunks_exact_mut(4) { let a = c[3] as u32; for v in &mut c[..3] { *v = ((*v as u32 * a + 127) / 255) as u8; } } }
                b
            }
            From::Nothing if !p.sub => vec![0u8; all],
            _ => return self.fail(BAD_VALUE),
        };
        if b.len() < all { return self.fail(BAD_OP); }
        if pbo != 0 { (self.d.BindBuffer)(UNPACK, 0); }
        self.upload(&p, inside, kind, b.as_ptr() as P);
        if pbo != 0 { (self.d.BindBuffer)(UNPACK, pbo as u32); }
    }
    /// Room for a texture and all its smaller copies, emptied.
    pub fn storage(&mut self, deep: bool, target: u32, levels: i32, inside: u32, (w, h, d): (i32, i32, i32)) {
        let Some((format, kind)) = plain(inside) else { return self.fail(BAD_ENUM) };
        if w < 1 || h < 1 || d < 1 || levels < 1 { return self.fail(BAD_VALUE); }
        let bpp = pixel(format, kind).unwrap_or(16);
        if (w as usize).saturating_mul(h as usize).saturating_mul(d as usize).saturating_mul(bpp) > MOST { return self.fail(NO_MEMORY); }
        // Any error already waiting is the page's own.
        loop { match (self.d.GetError)() { 0 => break, e => self.fail(e) } }
        if deep { (self.d.TexStorage3D)(target, levels, inside, w, h, d) } else { (self.d.TexStorage2D)(target, levels, inside, w, h) }
        let e = (self.d.GetError)();
        if e != 0 { return self.fail(e); }
        let zeros = vec![0u8; w as usize * h as usize * d as usize * bpp];
        let pbo = self.int(0x88EF) as u32;
        (self.d.BindBuffer)(UNPACK, 0);
        let faces = if target == 0x8513 { 0x8515..0x851B } else { target..target + 1 };
        for level in 0..levels {
            let s = |n: i32| (n >> level).max(1);
            let size = (s(w), s(h), if target == 0x806F { s(d) } else { d });
            for target in faces.clone() { self.upload(&Place { deep, sub: true, target, level, inside, at: (0, 0, 0), size, format, kind }, inside, kind, zeros.as_ptr() as P); }
        }
        (self.d.BindBuffer)(UNPACK, pbo);
        while (self.d.GetError)() != 0 {}
    }
    pub fn renderbuffer(&mut self, samples: i32, inside: u32, w: i32, h: i32) {
        let inside = match inside { 0x84F9 => 0x88F0, 0x8D48 => 0x8D48, i => i };
        loop { match (self.d.GetError)() { 0 => break, e => self.fail(e) } }
        (self.d.RenderbufferStorageMultisample)(RB, samples, inside, w, h);
        let e = (self.d.GetError)();
        if e != 0 { return self.fail(e); }
        // Wipe it through a frame of its own.
        let (id, fr, fd) = (self.int(0x8CA7) as u32, self.int(0x8CAA) as u32, self.int(0x8CA6) as u32);
        let mut f = 0;
        (self.d.GenFramebuffers)(1, &mut f);
        (self.d.BindFramebuffer)(FB, f);
        let (at, what) = match plain(inside).map(|p| p.0) { Some(0x1902) => (0x8D00, 0x100), Some(0x84F9) => (0x821A, 0x500), None if inside == 0x8D48 => (0x8D20, 0x400), Some(0x8D94 | 0x8228 | 0x8D98 | 0x8D99) => (COLOR0, 1), _ => (COLOR0, 0x4000) };
        (self.d.FramebufferRenderbuffer)(FB, at, RB, id);
        if what == 1 { (self.d.ClearBufferiv)(0x1800, 0, [0i32; 4].as_ptr()) } else { self.wipe(what) }
        (self.d.BindFramebuffer)(FB_READ, fr);
        (self.d.BindFramebuffer)(FB_DRAW, fd);
        (self.d.DeleteFramebuffers)(1, &f);
        while (self.d.GetError)() != 0 {}
    }
    /// Read pixels back into the page's memory, laid out as it asked.
    pub fn read(&mut self, (x, y, w, h): (i32, i32, i32, i32), format: u32, kind: u32, into: &mut [u8]) {
        let kind = if kind == 0x8D61 { 0x140B } else { kind };
        let Some(bpp) = pixel(format, kind) else { return self.fail(BAD_ENUM) };
        if w < 0 || h < 0 { return self.fail(BAD_VALUE); }
        if self.int(0x88ED) != 0 { return self.fail(BAD_OP); }
        let (wide, high, s) = (w as usize, h as usize, self.pack);
        let row = ((if s.row > 0 { s.row } else { wide }) * bpp).next_multiple_of(s.align);
        let start = s.rows * row + s.px * bpp;
        if wide == 0 || high == 0 { return; }
        if wide.saturating_mul(high).saturating_mul(bpp) > MOST || start + (high - 1) * row + wide * bpp > into.len() { return self.fail(BAD_OP); }
        let mut b = vec![0u64; (wide * high * bpp).div_ceil(8)];
        self.reading(|g| (g.d.ReadPixels)(x, y, w, h, format, kind, b.as_mut_ptr() as *mut c_void));
        for (i, r) in b.iter().flat_map(|v| v.to_ne_bytes()).collect::<Vec<_>>().chunks(wide * bpp).take(high).enumerate() { into[start + i * row..][..r.len()].copy_from_slice(r); }
    }
    /// The same, into a buffer on the card.
    pub fn read_to_buffer(&mut self, (x, y, w, h): (i32, i32, i32, i32), format: u32, kind: u32, at: f64) {
        if self.int(0x88ED) == 0 || !(0.0..=1e12).contains(&at) { return self.fail(BAD_OP); }
        let s = self.pack;
        for (k, v) in [(0xD05, s.align), (0xD02, s.row), (0xD04, s.px), (0xD03, s.rows)] { (self.d.PixelStorei)(k, v as i32); }
        self.reading(|g| (g.d.ReadPixels)(x, y, w, h, format, kind, at as usize as *mut c_void));
        for k in [0xD05, 0xD02, 0xD04, 0xD03] { (self.d.PixelStorei)(k, (k == 0xD05) as i32); }
    }
    fn reading(&self, f: impl FnOnce(&Gl)) {
        if self.read_canvas { self.settle(); (self.d.BindFramebuffer)(FB_READ, self.shown); }
        f(self);
        if self.read_canvas { (self.d.BindFramebuffer)(FB_READ, self.canvas); }
    }
    pub fn draw_buffers(&mut self, l: &[u32]) {
        let l: Vec<u32> = l.iter().take(16).map(|b| if *b == 0x405 { COLOR0 } else { *b }).collect();
        (self.d.DrawBuffers)(l.len() as i32, l.as_ptr());
    }
    pub fn clear_buffer(&mut self, which: u32, what: u32, i: i32, v: &[u32]) {
        if v.len() < if what == 0x1800 { 4 } else { 1 } { return self.fail(BAD_VALUE); }
        self.drawn |= self.draw_canvas;
        match which { 0 => (self.d.ClearBufferfv)(what, i, v.as_ptr() as *const f32), 1 => (self.d.ClearBufferiv)(what, i, v.as_ptr() as *const i32), _ => (self.d.ClearBufferuiv)(what, i, v.as_ptr()) }
    }
    /// Lists of values for a shader: `kind` 0..12 is 1fv 2fv 3fv 4fv, then iv, then uiv; 12.. the matrices.
    pub fn uniform(&mut self, kind: usize, at: i32, turn: bool, v: &[u32]) {
        let d = &self.d;
        let p = v.as_ptr() as *const f32;
        if kind < 12 {
            let n = kind % 4 + 1;
            if v.is_empty() || v.len() % n != 0 { return self.fail(BAD_VALUE); }
            let f = [d.Uniform1fv, d.Uniform2fv, d.Uniform3fv, d.Uniform4fv, d.Uniform1iv, d.Uniform2iv, d.Uniform3iv, d.Uniform4iv, d.Uniform1uiv, d.Uniform2uiv, d.Uniform3uiv, d.Uniform4uiv][kind];
            f(at, (v.len() / n) as i32, p);
        } else if let Some((n, f)) = [(4, d.UniformMatrix2fv), (9, d.UniformMatrix3fv), (16, d.UniformMatrix4fv), (6, d.UniformMatrix2x3fv), (6, d.UniformMatrix3x2fv), (8, d.UniformMatrix2x4fv), (8, d.UniformMatrix4x2fv), (12, d.UniformMatrix3x4fv), (12, d.UniformMatrix4x3fv)].get(kind - 12) {
            if v.is_empty() || v.len() % n != 0 { return self.fail(BAD_VALUE); }
            f(at, (v.len() / n) as i32, turn as u8, p);
        }
    }
    pub fn source(&mut self, shader: u32, text: &str) {
        let t = cstr(&if text.trim_start().starts_with("#version") { text.trim_start().to_string() } else { format!("#version 100\n#line 1\n{text}") });
        (self.d.ShaderSource)(shader, 1, &t.as_ptr(), null());
    }
    pub fn log(&self, program: bool, id: u32) -> String {
        let (get, len) = if program { (self.d.GetProgramInfoLog, self.d.GetProgramiv) } else { (self.d.GetShaderInfoLog, self.d.GetShaderiv) };
        let mut n = 0;
        len(id, 0x8B84, &mut n);
        let mut b = vec![0u8; n.clamp(0, 1 << 20) as usize + 1];
        get(id, b.len() as i32, null_mut(), b.as_mut_ptr());
        words(&b)
    }
    /// Where a name is in a program: 0 uniform, 1 attribute, 2 output, 3 uniform block.
    pub fn find(&self, kind: u32, program: u32, name: &str) -> f64 {
        let n = cstr(name);
        match kind { 0 => (self.d.GetUniformLocation)(program, n.as_ptr()) as f64, 1 => (self.d.GetAttribLocation)(program, n.as_ptr()) as f64, 2 => (self.d.GetFragDataLocation)(program, n.as_ptr()) as f64, _ => (self.d.GetUniformBlockIndex)(program, n.as_ptr()) as f64 }
    }
    pub fn name_input(&self, program: u32, i: u32, name: &str) { let n = cstr(name); (self.d.BindAttribLocation)(program, i, n.as_ptr()); }
    pub fn names(&self, varyings: Option<u32>, program: u32, l: &[String]) -> Vec<u32> {
        let c: Vec<CString> = l.iter().map(|s| cstr(s)).collect();
        let p: Vec<*const c_char> = c.iter().map(|s| s.as_ptr()).collect();
        let mut out = vec![0u32; l.len()];
        match varyings { Some(mode) => (self.d.TransformFeedbackVaryings)(program, p.len() as i32, p.as_ptr(), mode), None => (self.d.GetUniformIndices)(program, p.len() as i32, p.as_ptr(), out.as_mut_ptr()) }
        out
    }
    /// One thing a program uses: 0 uniform, 1 attribute, 2 varying, 3 uniform block. Its name, size and type.
    pub fn active(&mut self, kind: u32, program: u32, i: u32) -> Option<(String, i32, u32)> {
        let (mut b, mut size, mut ty) = (vec![0u8; 1024], 0, 0);
        let d = &self.d;
        let f = match kind { 0 => d.GetActiveUniform, 1 => d.GetActiveAttrib, 2 => d.GetTransformFeedbackVarying, _ => { (d.GetActiveUniformBlockName)(program, i, 1024, null_mut(), b.as_mut_ptr()); return Some((words(&b), 0, 0)).filter(|n| !n.0.is_empty()); } };
        f(program, i, 1024, null_mut(), &mut size, &mut ty, b.as_mut_ptr());
        Some((words(&b), size, ty)).filter(|n| !n.0.is_empty())
    }
    /// Questions answered in whole numbers.
    pub fn ask(&self, what: u32, a: [u32; 3], list: &[u32]) -> Vec<i32> {
        // Larger than any answer: a uniform block may list every uniform in it.
        let mut o = vec![0i32; 4096.max(list.len())];
        let (d, p) = (&self.d, o.as_mut_ptr());
        match what {
            0 => (d.GetIntegerv)(a[0], p), 1 => (d.GetIntegeri_v)(a[0], a[1], p), 2 => (d.GetProgramiv)(a[0], a[1], p), 3 => (d.GetShaderiv)(a[0], a[1], p), 4 => (d.GetVertexAttribiv)(a[0], a[1], p), 5 => (d.GetBufferParameteriv)(a[0], a[1], p), 6 => (d.GetRenderbufferParameteriv)(a[0], a[1], p),
            7 => (d.GetTexParameteriv)(a[0], a[1], p), 8 => (d.GetFramebufferAttachmentParameteriv)(a[0], a[1], a[2], p), 9 => (d.GetInternalformativ)(a[0], a[1], a[2], 64, p), 10 => (d.GetQueryObjectuiv)(a[0], a[1], p as *mut u32), 11 => (d.GetSamplerParameteriv)(a[0], a[1], p),
            12 => { let mut n = 0; (d.GetProgramiv)(a[0], 0x8B86, &mut n); if n <= 4096 { (d.GetActiveUniformBlockiv)(a[0], a[1], a[2], p) } } 13 => (d.GetActiveUniformsiv)(a[0], list.len() as i32, list.as_ptr(), a[1], p), 14 => (d.GetUniformiv)(a[0], a[1] as i32, p),
            15 => { let (r, q) = o.split_at_mut(2); (d.GetShaderPrecisionFormat)(a[0], a[1], r.as_mut_ptr(), q.as_mut_ptr()) }
            _ => {}
        }
        o
    }
    /// And in fractions: 0 the state, 1 a uniform, 2 an attribute's fixed value.
    pub fn ask_real(&self, what: u32, a: [u32; 2]) -> Vec<f32> {
        let mut o = vec![0f32; 64];
        match what { 0 => (self.d.GetFloatv)(a[0], o.as_mut_ptr()), 1 => (self.d.GetUniformfv)(a[0], a[1] as i32, o.as_mut_ptr()), _ => (self.d.GetVertexAttribfv)(a[0], a[1], o.as_mut_ptr()) }
        o
    }
    pub fn canvas_ids(&self) -> [u32; 2] { [self.canvas, self.shown] }
    pub fn extensions(&self) -> Vec<String> { (0..self.int(0x821D).clamp(0, 2000)).map(|i| said((self.d.GetStringi)(0x1F03, i as u32))).collect() }
    pub fn version(&self) -> String { format!("{} | {}", said((self.d.GetString)(0x1F02)), said((self.d.GetString)(0x1F01))) }
}
fn words(b: &[u8]) -> String { String::from_utf8_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]).into_owned() }
fn said(p: *const c_char) -> String {
    if p.is_null() { return String::new(); }
    // SAFETY: the driver's own words, ended by a zero, that last as long as its context.
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uploads_are_measured() {
        let s = |align, row, px, rows| Store { align, row, px, rows, ..Store::default() };
        // Three pixels of three bytes a row, rows starting every 12 bytes; the last may stop short.
        let b: Vec<u8> = (0..21).collect();
        assert_eq!(tight(&b, s(4, 0, 0, 0), (3, 2, 1), 3), Some((0..9).chain(12..21).collect()));
        assert_eq!(tight(&b[..20], s(4, 0, 0, 0), (3, 2, 1), 3), None);
        assert_eq!(tight(&b, s(1, 7, 1, 1), (2, 2, 1), 1), Some(vec![8, 9, 15, 16]));
        assert_eq!(tight(&b, s(8, 1_000_000, 0, 1_000_000), (3, 3, 1), 16), None);
        assert_eq!((pixel(0x1908, 0x1401), pixel(0x1907, 0x8363), pixel(0x1908, 0x140B), pixel(1, 2)), (Some(4), Some(2), Some(8), None));
    }
    #[test]
    fn pictures_become_textures() {
        // One half-clear red pixel over one blue: stored blue first with the clearness already counted.
        let p = Bitmap { w: 1, h: 2, px: vec![0x8080_0000, 0xFF00_00FF], art: None };
        assert_eq!(convert(&p, false, false, 0x1908, 0x1401), Some(vec![255, 0, 0, 128, 0, 0, 255, 255]));
        assert_eq!(convert(&p, true, true, 0x1908, 0x1401), Some(vec![0, 0, 255, 255, 128, 0, 0, 128]));
        assert_eq!(convert(&p, false, false, 0x1907, 0x8363), Some([0xF800u16.to_ne_bytes(), 0x001Fu16.to_ne_bytes()].concat()));
        assert_eq!((half(0.0), half(0.5), half(1.0)), (0, 0x3800, 0x3C00));
    }
}
