//! Fetching pages and pictures. HTTP and TLS are Windows' own (WinHTTP), and so are the picture decoders (WIC).

use super::cookies;
use super::ffi::*;
use super::wire::{self, Trade};
use crate::raster::Bitmap;
use crate::url;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const MAX_BODY: usize = 90 << 20;

pub struct Reply {
    pub url: String,
    pub status: u32,
    pub kind: String,
    pub body: Vec<u8>,
    /// Status line and headers, as received.
    pub head: String,
}

pub const ACCEPT: &str = "Accept: text/html,application/xhtml+xml,text/css,image/webp,image/*,*/*;q=0.8\r\nAccept-Language: en-US,en;q=0.9\r\n";

/// The plain request for a page, as text that can be edited before it goes.
pub fn plain(address: &str) -> String {
    format!("GET {address}\n{}\n", ACCEPT.replace("\r\n", "\n"))
}

fn session() -> H {
    static S: OnceLock<usize> = OnceLock::new();
    *S.get_or_init(|| unsafe {
        let agent = wide(crate::web::AGENT);
        let s = WinHttpOpen(agent.as_ptr(), 4, null(), null(), 0);
        WinHttpSetTimeouts(s, 8000, 8000, 15000, 20000);
        // Unpack gzip and deflate; allow HTTP/2.
        for (o, v) in [(118u32, 3u32), (133, 1)] {
            WinHttpSetOption(s, o, &v as *const u32 as _, 4);
        }
        s as usize
    }) as H
}

struct Handle(H);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

pub fn fetch(address: &str, referrer: Option<&str>) -> Result<Reply, String> {
    let address = url::without_fragment(address);
    if address.starts_with("data:") {
        return data_url(address).ok_or_else(|| "This data address is damaged.".into());
    }
    // Pictures the browser itself holds, for its own pages.
    if referrer.map_or(false, |r| r.starts_with("about:")) {
        let own = address.strip_prefix("about:pic/").and_then(super::bench::pic).or_else(|| address.strip_prefix("about:strip/").and_then(super::private::strip));
        if let Some(body) = own {
            return Ok(Reply { url: address.into(), status: 200, kind: "image/any".into(), body, head: String::new() });
        }
    }
    if let Some(path) = address.strip_prefix("file:///") {
        // A page from the web may not read files on this computer.
        if referrer.map_or(false, |r| !r.starts_with("file:")) {
            return Err("Web pages can't open files on this computer.".into());
        }
        let path = url::decode(path.split('?').next().unwrap_or(path));
        let body = std::fs::read(&path).map_err(|e| format!("Couldn't read {path}: {e}"))?;
        let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let kind = match ext.as_str() {
            "htm" | "html" | "shtml" | "xhtml" => "text/html",
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => "image/any",
            "css" => "text/css",
            _ => "text/plain",
        };
        return Ok(Reply { url: address.into(), status: 200, kind: kind.into(), body, head: String::new() });
    }
    // Site rules. A page on one of the owner's own sites gets everything; any other page is locked down: nothing it
    // asks for carries or keeps cookies, or says where the visit came from.
    let page = referrer.unwrap_or(address);
    let open = wire::mine(page) || page.starts_with("file:");
    send("GET", address, ACCEPT, b"", referrer.filter(|_| open), cookies::allowed(address, referrer), false)
}

/// Send a form.
pub fn post(address: &str, kind: &str, body: &[u8], from: &str) -> Result<Reply, String> {
    let origin = url::split(from).map_or(String::new(), |(s, h, _)| format!("Origin: {s}://{h}\r\n"));
    send("POST", address, &format!("{ACCEPT}Content-Type: {kind}\r\n{origin}"), body, Some(from), cookies::allowed(address, Some(from)), false)
}

pub const NO_COOKIES: u32 = 1;
pub const NO_REDIRECTS: u32 = 2;

/// One request, written to the Inspect log along with every hop it's sent on to. With `signed`, cookies from the
/// owner's jar go along and new ones are kept. A request sent by hand shows a redirect instead of following it.
pub fn send(method: &str, address: &str, headers: &str, body: &[u8], referrer: Option<&str>, signed: bool, by_hand: bool) -> Result<Reply, String> {
    if !signed {
        return logged(method, address, headers, body, referrer, NO_COOKIES | if by_hand { NO_REDIRECTS } else { 0 }, by_hand);
    }
    let (mut method, mut address, mut headers, mut body, mut from) = (method.to_string(), address.to_string(), headers.to_string(), body, referrer.map(str::to_string));
    let own = headers.lines().any(|l| l.to_ascii_lowercase().starts_with("cookie:"));
    for _ in 0..12 {
        let mut head = headers.clone();
        // Each stop is asked about afresh: a redirect may lead off his sites.
        let ok = cookies::allowed(&address, None);
        if ok && !own {
            let c = cookies::header(&address);
            if !c.is_empty() {
                head.push_str(&format!("Cookie: {c}\r\n"));
            }
        }
        let r = logged(&method, &address, &head, body, from.as_deref(), NO_COOKIES | NO_REDIRECTS, by_hand)?;
        if ok {
            cookies::take(&address, &r.head);
        }
        let to = r.head.lines().find_map(|l| l.split_once(':').filter(|x| x.0.eq_ignore_ascii_case("location"))).map(|x| url::join(&address, x.1.trim()));
        let Some(to) = to.filter(|t| !by_hand && matches!(r.status, 301 | 302 | 303 | 307 | 308) && t.starts_with("http")) else { return Ok(r) };
        // Never from a secure page to an open one with a body in hand.
        if address.starts_with("https:") && to.starts_with("http:") && !body.is_empty() {
            return Err("The site tried to send your form over an unprotected connection, so it was stopped.".into());
        }
        if r.status == 303 || (matches!(r.status, 301 | 302) && method == "POST") {
            method = "GET".into();
            headers = ACCEPT.into();
            body = b"";
        }
        if !crate::jar::same_site(&address, &to) {
            from = None;
            if own || method == "POST" {
                return Err("The site tried to pass your form on to another site, so it was stopped.".into());
            }
        }
        address = url::without_fragment(&to).to_string();
    }
    Err("It kept sending the browser somewhere else.".into())
}

fn logged(method: &str, address: &str, headers: &str, body: &[u8], referrer: Option<&str>, off: u32, by_hand: bool) -> Result<Reply, String> {
    let clock = std::time::Instant::now();
    let mut sent = String::new();
    let out = exchange(method, address, headers, body, referrer, off, &mut sent);
    let mut t = Trade { method: method.into(), url: address.into(), ms: clock.elapsed().as_millis(), by_hand, ..Trade::default() };
    let lines = if sent.is_empty() { headers.to_string() } else { sent };
    t.sent = format!("{method} {address}\r\n{}\r\n\r\n{}", lines.trim_end(), String::from_utf8_lossy(body));
    match &out {
        Ok(r) => {
            t.status = r.status;
            t.size = r.body.len();
            t.answer = format!("{}\r\n\r\n{}", r.head.trim_end(), wire::readable(&r.kind, &r.body));
        }
        Err(e) => t.answer = e.clone(),
    }
    if !super::private::on() {
        wire::record(t);
    }
    out
}

/// One request over the network, written down nowhere.
pub fn exchange(method: &str, address: &str, headers: &str, data: &[u8], referrer: Option<&str>, off: u32, sent: &mut String) -> Result<Reply, String> {
    let mut body = vec![];
    let mut r = stream(method, address, headers, data, referrer, off, sent, &mut |_, _, _, b| {
        body.extend_from_slice(b);
        if body.len() > MAX_BODY { Err("That file is too large to show.".into()) } else { Ok(()) }
    })?;
    r.body = body;
    Ok(r)
}

/// Bytes in and out since the start.
static DOWN: AtomicU64 = AtomicU64::new(0);
static UP: AtomicU64 = AtomicU64::new(0);

/// How fast things are moving, in words: down and up. Empty when nothing has moved for a few seconds.
pub fn meter() -> String {
    struct Last { at: Instant, moved: Instant, seen: (u64, u64), rate: (f64, f64) }
    static L: Mutex<Option<Last>> = Mutex::new(None);
    let Ok(mut l) = L.lock() else { return String::new() };
    let (now, seen) = (Instant::now(), (DOWN.load(Relaxed), UP.load(Relaxed)));
    let l = l.get_or_insert(Last { at: now, moved: now, seen, rate: (0.0, 0.0) });
    let secs = (now - l.at).as_secs_f64();
    if secs >= 0.45 {
        if seen != l.seen {
            l.moved = now;
        }
        // Half old, half new: steady enough to read.
        let mix = |old: f64, a: u64, b: u64| { let r = (a - b) as f64 / secs; if r + old < 1.0 { 0.0 } else { (old + r) / 2.0 } };
        l.rate = (mix(l.rate.0, seen.0, l.seen.0), mix(l.rate.1, seen.1, l.seen.1));
        (l.at, l.seen) = (now, seen);
    }
    if seen == (0, 0) || (now - l.moved).as_secs_f64() > 3.0 {
        return String::new();
    }
    format!("\u{2193} {}/s   \u{2191} {}/s", crate::site::weight(l.rate.0 as u64), crate::site::weight(l.rate.1 as u64))
}

/// A stretch of a file: its bytes, and how long the whole file is.
pub fn part(address: &str, page: &str, off: u32, from: u64, n: usize) -> Option<(Vec<u8>, Option<u64>)> {
    let (mut body, mut total) = (vec![], None);
    let ask = format!("Accept: */*\r\nAccept-Encoding: identity\r\nRange: bytes={from}-{}\r\n", from + n as u64 - 1);
    let r = stream("GET", address, &ask, b"", Some(page), off, &mut String::new(), &mut |status, kind, head, b| {
        // A site that sends the whole file when asked for its middle is no help.
        if status >= 300 || kind.contains("html") || (from > 0 && status != 206) {
            return Err("no".into());
        }
        let field = |k: &str| head.lines().filter_map(|l| l.split_once(':')).find(|l| l.0.trim().eq_ignore_ascii_case(k)).map(|l| l.1.trim());
        total = if status == 206 { field("content-range").and_then(|r| r.rsplit('/').next()) } else { field("content-length") }.and_then(|v| v.parse().ok());
        body.extend_from_slice(b);
        if body.len() >= n { Err("enough".into()) } else { Ok(()) }
    });
    body.truncate(n);
    (!body.is_empty() && (r.is_ok() || body.len() == n)).then_some((body, total))
}

/// The same, handing over the body as it arrives: `take` gets the status, the kind, the headers and the next bytes.
#[allow(clippy::too_many_arguments)]
pub fn stream(method: &str, address: &str, headers: &str, data: &[u8], referrer: Option<&str>, off: u32, sent: &mut String, take: &mut dyn FnMut(u32, &str, &str, &[u8]) -> Result<(), String>) -> Result<Reply, String> {
    let (scheme, host, path) = url::split(address).ok_or("That isn't a web address.")?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => return Err(format!("This browser can't open {scheme} addresses.")),
    };
    let host = host.rsplit('@').next().unwrap_or(host);
    let (name, port) = match host.rsplit_once(':') {
        Some((n, p)) if !n.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (n, p.parse().map_err(|_| "Bad port number.")?),
        _ => (host, if secure { 443 } else { 80 }),
    };
    // Spaces and non-ASCII letters in the path travel as %XX.
    let mut clean = String::new();
    for b in if path.starts_with('/') { path.to_string() } else { format!("/{path}") }.bytes() {
        if b <= b' ' || b >= 0x7f || b == b'"' || b == b'<' || b == b'>' {
            clean.push_str(&format!("%{b:02X}"));
        } else {
            clean.push(b as char);
        }
    }
    unsafe {
        let conn = Handle(WinHttpConnect(session(), wide(name).as_ptr(), port, 0));
        if conn.0.is_null() {
            return Err(why(GetLastError(), name));
        }
        let from = referrer.filter(|r| r.starts_with("http")).map(wide);
        let req = Handle(WinHttpOpenRequest(
            conn.0,
            wide(method).as_ptr(),
            wide(&clean).as_ptr(),
            null(),
            from.as_ref().map_or(null(), |v| v.as_ptr()),
            null(),
            // Escape nothing further, and use TLS for https.
            0x40 | if secure { 0x0080_0000 } else { 0 },
        ));
        if req.0.is_null() {
            return Err(why(GetLastError(), name));
        }
        if off != 0 {
            WinHttpSetOption(req.0, 63, &off as *const u32 as _, 4);
        }
        let head = wide(headers);
        let n = data.len() as u32;
        let ok = WinHttpSendRequest(req.0, head.as_ptr(), u32::MAX, data.as_ptr() as _, n, n, 0) != 0 && WinHttpReceiveResponse(req.0, null_mut()) != 0;
        let code = GetLastError();
        UP.fetch_add((method.len() + clean.len() + headers.len() + data.len() + 60) as u64, Relaxed);
        // What really went out, cookies included; its first line repeats the method and path.
        let real = raw_headers(req.0, 0x8000_0000);
        *sent = real.split_once("\r\n").map_or(String::new(), |x| x.1.trim_end().to_string());
        if !ok {
            return Err(why(code, name));
        }
        let head = raw_headers(req.0, 0);
        DOWN.fetch_add(head.len() as u64, Relaxed);
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(req.0, 19 | 0x2000_0000, null(), &mut status as *mut u32 as _, &mut n, null_mut());
        let mut buf = vec![0u16; 1024];
        let mut n = (buf.len() * 2) as u32;
        let kind = if WinHttpQueryHeaders(req.0, 1, null(), buf.as_mut_ptr() as _, &mut n, null_mut()) != 0 {
            String::from_utf16_lossy(&buf[..n as usize / 2]).to_ascii_lowercase()
        } else {
            String::new()
        };
        let mut buf = vec![0u16; 8192];
        let mut n = (buf.len() * 2) as u32;
        let last = if WinHttpQueryOption(req.0, 34, buf.as_mut_ptr() as _, &mut n) != 0 {
            String::from_utf16_lossy(&buf[..n as usize / 2]).trim_end_matches('\0').to_string()
        } else {
            address.to_string()
        };
        // Windows opens gzip itself when it asked for it. Brotli, and anything still squeezed, is opened here once it's all
        // there: some sites send it without being asked.
        let how = head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case("content-encoding")).map_or(String::new(), |(_, v)| v.trim().to_ascii_lowercase());
        let br = how == "br";
        let mut zipped = false;
        let mut held = vec![];
        let mut size = 0u64;
        let mut chunk = vec![0u8; 65536];
        loop {
            let mut got = 0u32;
            if WinHttpReadData(req.0, chunk.as_mut_ptr() as _, chunk.len() as u32, &mut got) == 0 {
                // Better part of a picture than none, but a cut-off download is a failure.
                if size == 0 || size > MAX_BODY as u64 {
                    return Err(why(GetLastError(), name));
                }
                break;
            }
            if got == 0 {
                break;
            }
            if size == 0 && !br && !how.is_empty() {
                zipped = crate::inflate::gzipped(&chunk[..got as usize]) || how == "deflate" && crate::inflate::looks(&chunk[..got as usize]);
            }
            size += got as u64;
            DOWN.fetch_add(got as u64, Relaxed);
            if br || zipped {
                held.extend_from_slice(&chunk[..got as usize]);
                if held.len() > MAX_BODY {
                    return Err(format!("{name} sent more than this can open."));
                }
            } else {
                take(status, &kind, &head, &chunk[..got as usize])?;
            }
        }
        if !held.is_empty() {
            let body = if br { crate::brotli::open(&held, MAX_BODY) } else { crate::inflate::open(&held, MAX_BODY) }.ok_or_else(|| format!("What {name} sent came damaged."))?;
            take(status, &kind, &head, &body)?;
        }
        Ok(Reply { url: last, status, kind, body: vec![], head })
    }
}

unsafe fn raw_headers(req: H, which: u32) -> String {
    let mut n = 0u32;
    WinHttpQueryHeaders(req, 22 | which, null(), null_mut(), &mut n, null_mut());
    if n == 0 || n > 1 << 20 {
        return String::new();
    }
    let mut buf = vec![0u16; n as usize / 2 + 1];
    if WinHttpQueryHeaders(req, 22 | which, null(), buf.as_mut_ptr() as _, &mut n, null_mut()) == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize / 2])
}

fn why(code: u32, host: &str) -> String {
    match code {
        12002 => format!("{host} took too long to answer."),
        12007 => format!("Couldn't find {host}. Check the spelling, or your connection."),
        12029 | 12030 => format!("Couldn't connect to {host}."),
        12175 | 12037 | 12038 | 12045 | 12157 => format!("The connection to {host} isn't secure, so it was stopped."),
        c => format!("Couldn't load {host} (Windows error {c})."),
    }
}

fn data_url(u: &str) -> Option<Reply> {
    let (meta, data) = u.strip_prefix("data:")?.split_once(',')?;
    let body = if meta.ends_with(";base64") { base64(&url::decode(data))? } else { url::decode(data).into_bytes() };
    Some(Reply { url: u.into(), status: 200, kind: meta.trim_end_matches(";base64").to_ascii_lowercase(), body, head: String::new() })
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let (mut acc, mut bits, mut out) = (0u32, 0, vec![]);
    for b in s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=') {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// PNG, JPEG, GIF (first frame), BMP, ICO, and WebP where Windows has the codec.
pub fn decode_image(data: &[u8]) -> Option<Bitmap> {
    const FACTORY: GUID = GUID(0xcacaf262, 0x9370, 0x4615, [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a]);
    const IFACTORY: GUID = GUID(0xec5ec8a9, 0xc395, 0x4314, [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70]);
    const PBGRA: GUID = GUID(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x10]);
    if data.is_empty() || data.len() > u32::MAX as usize {
        return None;
    }
    if crate::svg::is(data) {
        // At its own size for now; it's drawn again, sharp, at whatever size it's shown.
        let d = crate::svg::file(&String::from_utf8_lossy(data))?;
        let (w, h) = (d.size.0.round().clamp(1.0, 4096.0), d.size.1.round().clamp(1.0, 4096.0));
        let mut b = d.draw(w as usize, h as usize);
        b.art = Some(std::sync::Arc::new(d));
        return Some(b);
    }
    unsafe {
        CoInitializeEx(null(), 0);
        let (mut fac, mut dec, mut frame, mut conv) = (null_mut(), null_mut(), null_mut(), null_mut());
        let mut out = None;
        let stream = SHCreateMemStream(data.as_ptr(), data.len() as u32);
        if !stream.is_null() && CoCreateInstance(&FACTORY, null_mut(), 1, &IFACTORY, &mut fac) >= 0 {
            type FromStream = unsafe extern "system" fn(H, H, *const GUID, u32, *mut H) -> i32;
            type GetFrame = unsafe extern "system" fn(H, u32, *mut H) -> i32;
            type NewConv = unsafe extern "system" fn(H, *mut H) -> i32;
            type Init = unsafe extern "system" fn(H, H, *const GUID, u32, H, f64, u32) -> i32;
            type Size = unsafe extern "system" fn(H, *mut u32, *mut u32) -> i32;
            type Copy = unsafe extern "system" fn(H, *const RECT, u32, u32, *mut u8) -> i32;
            let ok = method::<FromStream>(fac, 4)(fac, stream, null(), 0, &mut dec) >= 0
                && method::<GetFrame>(dec, 13)(dec, 0, &mut frame) >= 0
                && method::<NewConv>(fac, 10)(fac, &mut conv) >= 0
                && method::<Init>(conv, 8)(conv, frame, &PBGRA, 0, null_mut(), 0.0, 0) >= 0;
            let (mut w, mut h) = (0u32, 0u32);
            if ok && method::<Size>(conv, 3)(conv, &mut w, &mut h) >= 0 && w > 0 && h > 0 && (w as u64 * h as u64) < 60_000_000 {
                let mut px = vec![0u32; w as usize * h as usize];
                if method::<Copy>(conv, 7)(conv, null(), w * 4, w * h * 4, px.as_mut_ptr() as *mut u8) >= 0 {
                    let mut b = Bitmap { w: w as usize, h: h as usize, px, art: None };
                    // Nothing on a screen needs more than this; it keeps photo pages light.
                    let big = b.w.max(b.h);
                    if big > 2600 {
                        b = crate::raster::scale(&b, b.w * 2600 / big, b.h * 2600 / big);
                    }
                    out = Some(b);
                }
            }
        }
        for o in [conv, frame, dec, fac, stream] {
            release(o);
        }
        out
    }
}
