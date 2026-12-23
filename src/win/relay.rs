//! Films reach Windows' player through a small server on this computer only, so they travel by this browser's own
//! rules (its site list, its cookies, no referrer to strangers) and their traffic shows on the rate meter.

use super::{grab, net};
use crate::url;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Number -> (address, the page it was on). Only what's in here can be asked for.
static KNOWN: Mutex<Option<HashMap<u64, (String, String)>>> = Mutex::new(None);

/// The port, and a secret that every address starts with: other programs and web pages can't guess it.
fn desk() -> Option<&'static (u16, String)> {
    static D: OnceLock<Option<(u16, String)>> = OnceLock::new();
    D.get_or_init(|| {
        let l = TcpListener::bind(("127.0.0.1", 0)).ok()?;
        let port = l.local_addr().ok()?.port();
        // Each of these hashers starts from fresh random keys of the system's.
        let secret: String = (0..2).map(|_| format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())).collect();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = serve(s);
                });
            }
        });
        Some((port, secret))
    })
    .as_ref()
}

/// Where the player finds this film.
pub fn address(film: &str, page: &str) -> Option<String> {
    let (port, secret) = desk()?;
    let mut h = std::hash::DefaultHasher::new();
    h.write(film.as_bytes());
    h.write(page.as_bytes());
    let id = h.finish();
    KNOWN.lock().ok()?.get_or_insert_default().insert(id, (film.into(), page.into()));
    let end = film.split(['?', '#']).next()?.rsplit('/').next()?.rsplit_once('.').map_or("mp4", |x| x.1);
    let end: String = end.chars().filter(char::is_ascii_alphanumeric).take(5).collect();
    Some(format!("http://127.0.0.1:{port}/{secret}/{id:x}/film.{end}"))
}

/// Leaving private mode: what was being watched is forgotten.
pub fn forget() {
    if let Ok(mut k) = KNOWN.lock() {
        *k = None;
    }
}

fn say(s: &mut TcpStream, status: &str) -> std::io::Result<()> {
    write!(s, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().filter_map(|l| l.split_once(':')).find(|l| l.0.trim().eq_ignore_ascii_case(name)).map(|l| l.1.trim())
}

fn serve(mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let (mut head, mut b) = (vec![], [0u8; 2048]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut b)?;
        if n == 0 || head.len() > 16384 {
            return Ok(());
        }
        head.extend_from_slice(&b[..n]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let Some((port, secret)) = desk() else { return Ok(()) };
    let mut parts = path.trim_start_matches('/').split('/');
    // The Host check keeps out web pages that point a name of their own at this computer.
    let known = parts.next() == Some(secret) && header(&head, "host") == Some(&format!("127.0.0.1:{port}"));
    let what = parts.next().filter(|_| known).and_then(|i| u64::from_str_radix(i, 16).ok()).and_then(|i| KNOWN.lock().ok()?.as_ref()?.get(&i).cloned());
    let Some((film, page)) = what.filter(|_| matches!(method, "GET" | "HEAD")) else { return say(&mut s, "404 Not Found") };
    let bare = film.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if bare.ends_with(".m3u8") {
        let r = net::exchange("GET", &film, "", b"", Some(&page), grab::off(&page), &mut String::new());
        let Some(r) = r.ok().filter(|r| r.status < 300) else { return say(&mut s, "502 Bad Gateway") };
        let body = playlist(&String::from_utf8_lossy(&r.body), &r.url, &page);
        write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
        return if method == "GET" { s.write_all(body.as_bytes()) } else { Ok(()) };
    }
    let mut wanted = header(&head, "range").filter(|r| r.len() < 100).map(str::to_string);
    let mut answered = false;
    // The start and the index of a film in the locker are here already. Only what lies between has to come.
    if let Some(o) = super::locker::opening(&film) {
        let asked = wanted.as_deref().and_then(|r| r.strip_prefix("bytes=")?.split_once('-'));
        let a: u64 = asked.map_or(Some(0), |x| x.0.parse().ok()).unwrap_or(o.total);
        let z = asked.and_then(|x| x.1.parse().ok()).unwrap_or(o.total - 1).min(o.total - 1);
        let (len, late) = (o.head.len() as u64, a >= o.from);
        if a <= z && (a < len || late || method == "HEAD") {
            let range = if wanted.is_some() { format!("Content-Range: bytes {a}-{z}/{}\r\n", o.total) } else { String::new() };
            write!(s, "HTTP/1.1 {}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nConnection: close\r\nContent-Length: {}\r\n{range}\r\n", if wanted.is_some() { "206 Partial Content" } else { "200 OK" }, z - a + 1)?;
            if method == "HEAD" {
                return Ok(());
            }
            if late {
                return s.write_all(&o.tail[(a - o.from) as usize..=(z - o.from) as usize]);
            }
            s.write_all(&o.head[a as usize..(z + 1).min(len) as usize])?;
            if z < len {
                return Ok(());
            }
            answered = true;
            wanted = Some(format!("bytes={len}-{z}"));
        }
    }
    let mut ask = String::from("Accept: */*\r\nAccept-Encoding: identity\r\n");
    match wanted {
        Some(r) => ask.push_str(&format!("Range: {r}\r\n")),
        None if method == "HEAD" => ask.push_str("Range: bytes=0-0\r\n"),
        None => {}
    }
    ask.push_str(&super::locker::sign(&film));
    let mut begun = false;
    let r = net::stream("GET", &film, &ask, b"", Some(&page), grab::off(&page), &mut String::new(), &mut |status, kind, head, bytes| {
        if status >= 300 || kind.contains("html") {
            return Err("refused".into());
        }
        if answered && status != 206 {
            return Err("refused".into());
        }
        if !begun && !answered {
            let kind = match bare.rsplit('.').next().unwrap_or("") {
                _ if kind.starts_with("video/") || kind.starts_with("audio/") => kind,
                "webm" => "video/webm",
                "mov" => "video/quicktime",
                "mkv" => "video/x-matroska",
                "ts" => "video/mp2t",
                _ => "video/mp4",
            };
            let total = header(head, "content-range").and_then(|r| r.rsplit('/').next());
            let mut say = format!("Content-Type: {kind}\r\nAccept-Ranges: {}\r\nConnection: close\r\n", if status == 206 || header(head, "accept-ranges") == Some("bytes") { "bytes" } else { "none" });
            if method == "HEAD" {
                if let Some(t) = total.or(header(head, "content-length")) {
                    say.push_str(&format!("Content-Length: {t}\r\n"));
                }
                let _ = write!(s, "HTTP/1.1 200 OK\r\n{say}\r\n");
                begun = true;
                return Err("that's all".into());
            }
            for k in ["Content-Length", "Content-Range"] {
                if let Some(v) = header(head, k) {
                    say.push_str(&format!("{k}: {v}\r\n"));
                }
            }
            write!(s, "HTTP/1.1 {}\r\n{say}\r\n", if status == 206 { "206 Partial Content" } else { "200 OK" }).map_err(|e| e.to_string())?;
        }
        begun = true;
        s.write_all(bytes).map_err(|e| e.to_string())
    });
    if !begun && !answered && r.is_err() {
        return say(&mut s, "502 Bad Gateway");
    }
    Ok(())
}

/// The same playlist, with every address in it leading back here.
fn playlist(text: &str, base: &str, page: &str) -> String {
    let here = |u: &str| address(&url::join(base, u), page).unwrap_or_default();
    text.lines()
        .map(|l| {
            let l = l.trim();
            if l.is_empty() {
                String::new()
            } else if !l.starts_with('#') {
                here(l)
            } else if let Some((a, (u, b))) = l.split_once("URI=\"").and_then(|(a, r)| Some((a, r.split_once('"')?))) {
                format!("{a}URI=\"{}\"{b}", here(u))
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
