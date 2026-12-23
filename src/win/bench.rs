//! The bench: art from any page, on its way to being engraved. A right-click puts a picture on one of the shop's blanks;
//! dropping it on the relief dock sends it to MeshSmith on larian-home for a depth map.

use super::net::{self, NO_COOKIES};
use super::wire;
use crate::blank::{self, Blank};
use crate::json::Json;
use crate::raster::Bitmap;
use crate::url;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAKERS: [&str; 2] = ["https://printedwicked.com/custom/coin/", "https://brasslighter.com/build/"];
pub const SMITH: &str = "http://larian-home:8090";

struct Card {
    title: String,
    note: String,
    link: String,
    pic: Arc<Vec<u8>>,
}

static CARDS: Mutex<Vec<Card>> = Mutex::new(vec![]);
static BLANKS: Mutex<Vec<Blank>> = Mutex::new(vec![]);
static ASKED: AtomicBool = AtomicBool::new(false);

pub fn blanks() -> Vec<Blank> {
    BLANKS.lock().map(|b| b.clone()).unwrap_or_default()
}

/// Read the list of blanks from the shop, once per run, in the background.
pub fn learn_blanks() {
    if ASKED.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let mut todo: Vec<String> = MAKERS.iter().map(|m| m.to_string()).collect();
        let (mut done, mut found): (Vec<String>, Vec<Blank>) = (vec![], vec![]);
        while let Some(u) = (!todo.is_empty()).then(|| todo.remove(0)) {
            if done.contains(&u) || done.len() > 8 {
                continue;
            }
            done.push(u.clone());
            let Ok(r) = net::exchange("GET", &u, "", b"", None, NO_COOKIES, &mut String::new()) else { continue };
            let (b, more) = blank::read(&String::from_utf8_lossy(&r.body), &u);
            for b in b {
                if !found.iter().any(|f| f.label == b.label) {
                    found.push(b);
                }
            }
            todo.extend(more.iter().filter(|m| m.contains("/custom/")).map(|m| url::join(&u, m)));
        }
        if found.is_empty() {
            ASKED.store(false, SeqCst);
        }
        if let Ok(mut b) = BLANKS.lock() {
            *b = found;
        }
    });
}

pub fn bmp(p: &Bitmap) -> Vec<u8> {
    let mut f: Vec<u8> = b"BM".to_vec();
    let n = (p.w * p.h * 4) as u32;
    for v in [54 + n, 0, 54, 40, p.w as u32, (p.h as u32).wrapping_neg(), 1 | 32 << 16, 0, n, 0, 0, 0, 0] {
        f.extend(v.to_le_bytes());
    }
    // On the page's own dark ground, since this format carries no clear pixels.
    let ground = 0x0016_130F_u32;
    for c in &p.px {
        let a = c >> 24;
        let mix = |s: u32| (((c >> s) & 255) + ((ground >> s) & 255) * (255 - a) / 255).min(255) << s;
        f.extend((0xFF00_0000 | mix(16) | mix(8) | mix(0)).to_le_bytes());
    }
    f
}

pub fn folder(name: &str) -> PathBuf {
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let d = home.join(name).join("pwb");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// A file name from an address or title.
pub fn tidy_name(s: &str) -> String {
    let last = url::decode(s.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').rsplit('/').next().unwrap_or(""));
    let n: String = last.chars().map(|c| if c.is_alphanumeric() || " ._-".contains(c) { c } else { '-' }).take(80).collect();
    let n = n.trim_matches([' ', '.', '-']).to_string();
    if n.is_empty() { "untitled".into() } else { n }
}

fn stem(s: &str) -> String {
    let n = tidy_name(s);
    n.rsplit_once('.').map_or(n.clone(), |x| x.0.to_string())
}

/// The largest version of a picture that its address admits to.
fn full(src: &str) -> Vec<String> {
    // Pinterest keeps the original beside its thumbnails.
    if let Some((a, b)) = src.split_once("i.pinimg.com/") {
        if let Some((_, rest)) = b.split_once('/') {
            return vec![format!("{a}i.pinimg.com/originals/{rest}"), format!("{a}i.pinimg.com/736x/{rest}"), src.into()];
        }
    }
    vec![src.into()]
}

fn picture(src: &str, from: &str) -> Result<(Vec<u8>, String), String> {
    full(src).iter().find_map(|u| net::fetch(u, Some(from)).ok().filter(|r| r.status < 400 && !r.body.is_empty())).map(|r| (r.body, r.kind)).ok_or("That picture wouldn't load.".into())
}

pub fn save_picture(src: &str, from: &str) -> Result<String, String> {
    let (body, kind) = picture(src, from)?;
    let end = ["png", "webp", "gif", "avif", "svg", "bmp"].iter().find(|e| kind.contains(**e)).unwrap_or(&"jpg");
    let f = folder("Pictures").join(format!("{}.{end}", stem(src)));
    std::fs::write(&f, body).map_err(|e| e.to_string())?;
    Ok(format!("Saved to {}", f.display()))
}

fn put(c: Card) {
    if let Ok(mut v) = CARDS.lock() {
        v.insert(0, c);
        v.truncate(40);
    }
}

/// Picture some art on these blanks, and lay the results on the bench.
pub fn mock(src: &str, from: &str, on: &[Blank]) -> Result<(), String> {
    let art = net::decode_image(&picture(src, from)?.0).ok_or("I can't read that kind of picture.")?;
    for b in on.iter().rev() {
        let pic = bmp(&b.mock(&art, 560));
        let f = folder("Pictures").join(format!("{} on {}.bmp", stem(src), tidy_name(&b.label)));
        let _ = std::fs::write(&f, &pic);
        put(Card { title: b.label.clone(), note: format!("{} x {} mm. A quick look, not a proof. Saved in Pictures, pwb.", b.w, b.h), link: b.maker.clone(), pic: Arc::new(pic) });
    }
    Ok(())
}

/// Send a picture to MeshSmith's relief engine and wait for its depth map. `tell` hears how it's going.
pub fn relief(src: &str, from: &str, tell: &dyn Fn(&str)) -> Result<Bitmap, String> {
    tell("Fetching the picture");
    let (body, kind) = picture(src, from)?;
    let ask = |method: &str, path: &str, head: &str, body: &[u8]| net::exchange(method, &format!("{SMITH}{path}"), head, body, None, NO_COOKIES, &mut String::new()).map_err(|_| "Couldn't reach MeshSmith. Is larian-home on, and MeshSmith open?".to_string());
    let line = format!("pwb{:x}", super::shelf::now());
    let name = stem(src);
    let mut form = format!("--{line}\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\n{name}\r\n--{line}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"art\"\r\nContent-Type: {}\r\n\r\n", if kind.starts_with("image/") { kind.split(';').next().unwrap_or("") } else { "application/octet-stream" }).into_bytes();
    form.extend(body);
    form.extend(format!("\r\n--{line}--\r\n").bytes());
    tell("Sending it to MeshSmith");
    let r = ask("POST", "/api/relief", &format!("Content-Type: multipart/form-data; boundary={line}\r\n"), &form)?;
    let made = Json::read(&String::from_utf8_lossy(&r.body));
    let id = match &made {
        Some(Json::List(l)) if r.status < 300 => l.first().map_or("", |j| j.str("id")).to_string(),
        j => return Err(format!("MeshSmith said no: {}", j.as_ref().map_or("", |j| j.str("detail")))),
    };
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("MeshSmith's answer made no sense.".into());
    }
    for i in 0..600 {
        std::thread::sleep(Duration::from_millis(1500));
        let j = Json::read(&String::from_utf8_lossy(&ask("GET", &format!("/api/jobs/{id}"), "", b"")?.body)).unwrap_or(Json::Null);
        match j.str("status") {
            "done" => break,
            "failed" => return Err(format!("The relief failed: {}", j.str("error"))),
            "queued" => tell("Waiting for the graphics card"),
            _ => tell("Reading the depth"),
        }
        if i == 599 {
            return Err("Still not done after fifteen minutes. Look in MeshSmith.".into());
        }
    }
    tell("Fetching the depth map");
    let small = ask("GET", &format!("/api/relief/{id}/export/png8"), "", b"")?;
    let pic = net::decode_image(&small.body).ok_or("The depth map came back damaged.")?;
    let mut note = "The full 16-bit depth map is in MeshSmith.".to_string();
    if let Ok(big) = ask("GET", &format!("/api/relief/{id}/export/png16"), "", b"").map(|r| r.body).map(|b| (folder("Pictures").join(format!("{name} depth 16-bit.png")), b)) {
        if big.1.starts_with(b"\x89PNG") && std::fs::write(&big.0, &big.1).is_ok() {
            note = format!("16-bit depth map saved as {}.", big.0.display());
        }
    }
    put(Card { title: format!("Depth map: {name}"), note, link: SMITH.into(), pic: Arc::new(small.body) });
    Ok(pic)
}

/// A picture shown on the bench page.
pub fn pic(n: &str) -> Option<Vec<u8>> {
    let c = CARDS.lock().ok()?;
    // Counted from the oldest, so an address keeps meaning the same picture.
    let i: usize = n.parse().ok()?;
    c.get(c.len().checked_sub(i + 1)?).map(|c| c.pic.to_vec())
}

pub fn page() -> String {
    let cards = CARDS.lock();
    let empty = vec![];
    let cards = cards.as_ref().map_or(&empty, |c| &**c);
    let mut h = String::from("<!doctype html><title>Bench</title><style>body{margin:0;background:#16130f;color:#e9dfcf;font-family:'Segoe UI',sans-serif}main{max-width:1100px;margin:34px auto;padding:0 28px}h1{margin:0 0 6px;font-family:Georgia,serif;font-weight:normal;font-size:34px;color:#d9b36a}p{margin:0;line-height:1.6;color:#a99c88}.g{display:grid;grid-template-columns:repeat(auto-fill,minmax(300px,1fr));gap:18px;margin-top:24px}.c{background:#221d17;border:1px solid #3a3127;border-radius:8px;padding:16px}.c img{display:block;max-width:100%;max-height:360px;margin:0 auto 12px}.c b{color:#f0e6d6;font-size:16px}.c p{font-size:13px}a{color:#d9b36a}</style><main><h1>Bench</h1><p>Right-click a picture on any page to put it on a blank. Drag one onto the relief dock for its depth map. <a href='about:pins'>Pinterest</a></p><div class=g>");
    for (i, c) in cards.iter().enumerate() {
        let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
        h.push_str(&format!("<div class=c><img src='about:pic/{}' alt=''><b>{}</b><p>{}</p><p><a href=\"{}\">{}</a></p></div>", cards.len() - 1 - i, safe(&c.title), safe(&c.note), safe(&c.link), if c.link == SMITH { "Open MeshSmith" } else { "Open the maker" }));
    }
    if cards.is_empty() {
        h.push_str("<p>Nothing on it yet.</p>");
    }
    h + "</div></main>"
}

/// `about:pins`: the public pins of a Pinterest name, or of one board (`name/board`), big enough to work from.
pub fn pins(who: Option<String>) -> String {
    let keep = wire::path().map(|p| p.join("pinterest.txt"));
    let who = who.map(|w| w.trim().trim_start_matches('@').replace("https://", "").replace("www.pinterest.com/", "").replace("pinterest.com/", "").trim_matches('/').to_string()).filter(|w| !w.is_empty());
    let clean = |w: &String| w.split('/').count() <= 2 && w.chars().all(|c| c.is_alphanumeric() || "-_/.".contains(c)) && !w.contains("..");
    if let (Some(w), Some(k)) = (who.as_ref().filter(|w| clean(w)), &keep) {
        let _ = std::fs::create_dir_all(k.parent().unwrap_or(k));
        let _ = std::fs::write(k, w);
    }
    let who = who.or_else(|| std::fs::read_to_string(keep?).ok()).filter(clean);
    let mut h = String::from("<!doctype html><title>Pinterest</title><style>body{margin:0;background:#16130f;color:#e9dfcf;font-family:'Segoe UI',sans-serif}main{max-width:1200px;margin:30px auto;padding:0 24px}h1{margin:0 0 6px;font-family:Georgia,serif;font-weight:normal;font-size:34px;color:#d9b36a}p{margin:0 0 10px;line-height:1.6;color:#a99c88}.g{display:grid;grid-template-columns:repeat(auto-fill,minmax(210px,1fr));gap:12px;margin-top:20px}.g div{background:#221d17;border-radius:8px;overflow:hidden}.g img{display:block;width:100%}.g span{display:block;padding:7px 10px;font-size:12px;color:#8f8370}a,b{color:#d9b36a}</style><main><h1>Pinterest</h1>");
    let Some(who) = who else {
        return h + "<p>Type <b>pins</b> and your Pinterest name in the address bar, for example <b>pins printedwicked</b>. For one board, type <b>pins name/board-name</b>. It remembers.</p><p>It shows public boards only. Secret boards and Pinterest search need Pinterest's own sign-in and scripts, which this browser can't run.</p></main>";
    };
    let feed = format!("https://www.pinterest.com/{who}{}", if who.contains('/') { ".rss" } else { "/feed.rss" });
    let got = net::exchange("GET", &feed, "", b"", None, NO_COOKIES, &mut String::new()).ok().filter(|r| r.status == 200 && r.kind.contains("xml"));
    let text = got.map_or(String::new(), |r| String::from_utf8_lossy(&r.body).into_owned());
    h.push_str(&format!("<p>The newest public pins from <b>{who}</b>. Drag one onto the relief dock, or right-click it to try it on a blank.</p><div class=g>"));
    let mut n = 0;
    for item in text.split("<item>").skip(1) {
        let Some(src) = item.split("https://i.pinimg.com/").nth(1).and_then(|s| s.split(['"', '&', '<', ' ']).next()) else { continue };
        let Some((_, rest)) = src.split_once('/').filter(|x| !x.1.contains(['\'', '>'])) else { continue };
        let title = item.split("<title>").nth(1).and_then(|t| t.split("</title>").next()).unwrap_or("").trim();
        h.push_str(&format!("<div><img src='https://i.pinimg.com/474x/{rest}' alt=''><span>{}</span></div>", crate::memory::cut(title, 70).replace('<', "&lt;")));
        n += 1;
    }
    h.push_str("</div>");
    if n == 0 {
        h.push_str("<p>Pinterest didn't give any public pins for that name. Check the spelling, or that the board is public.</p>");
    }
    h + "</main>"
}
