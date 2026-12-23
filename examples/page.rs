//! Open a page with its scripts, without a window: `cargo run --release --example page -- <address> [seconds] [script to run once loaded, or @file]`
//! Set NET=1 to list requests, DOM=1 to print the document it ended up with.
use pwb::css::Viewport;
use pwb::layout::{Font, Metrics};
use pwb::raster::Bitmap;
use pwb::web::{self, Ask, Outside, Req, Resp, Start, Tell};
use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

struct M(Arc<HashMap<String, (f32, f32)>>);
impl Metrics for M {
    fn width(&mut self, t: &str, f: &Font) -> f32 { t.chars().count() as f32 * f.size10 as f32 / 10.0 * 0.5 }
    fn vertical(&mut self, f: &Font) -> (f32, f32) { let s = f.size10 as f32 / 10.0; (s * 0.9, s * 0.25) }
    fn image(&self, s: &str) -> Option<(f32, f32)> { self.0.get(s).copied() }
}
struct O(Mutex<mpsc::Sender<Tell>>);
fn get(r: &Req) -> Result<Resp, String> {
    if let Some(p) = r.url.strip_prefix("file://") {
        let p = p.split(['?', '#']).next().unwrap_or(p);
        return Ok(Resp { url: r.url.clone(), status: 200, headers: vec![], body: std::fs::read(p).map_err(|e| format!("{p}: {e}"))? });
    }
    let mut c = Command::new("curl");
    c.args(["-s", "-i", "-L", "--compressed", "--max-time", "20", "-A", web::AGENT, "-w", "\n%{url_effective}"]);
    if r.method != "GET" { c.args(["-X", &r.method, "--data-binary", "@-"]); }
    for h in r.headers.lines() { c.args(["-H", h]); }
    let mut p = c.arg(&r.url).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    if let Some(mut i) = p.stdin.take() { let _ = i.write_all(&r.body); }
    let out = p.wait_with_output().map_err(|e| e.to_string())?.stdout;
    let cut = out.iter().rposition(|b| *b == b'\n').unwrap_or(0);
    let (mut rest, url) = (&out[..cut], String::from_utf8_lossy(&out[cut + 1..]).to_string());
    loop {
        let i = rest.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no answer")?;
        let head = String::from_utf8_lossy(&rest[..i]).to_string();
        rest = &rest[i + 4..];
        let status: u32 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        // The proxy's own hello, and pages passed on the way.
        if rest.starts_with(b"HTTP/") && (status < 400) { continue; }
        return Ok(Resp { url, status, headers: head.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(a, b)| (a.to_lowercase(), b.trim().into())).collect(), body: rest.to_vec() });
    }
}
impl Outside for O {
    fn metrics(&self, s: Arc<HashMap<String, (f32, f32)>>) -> Box<dyn Metrics> { Box::new(M(s)) }
    fn fetch(&self, r: &Req) -> Result<Resp, String> {
        let x = get(r);
        if std::env::var("NET").is_ok() { eprintln!("  net {} {} {:?}", r.method, r.url, x.as_ref().map(|r| (r.status, r.body.len()))); }
        x
    }
    fn picture(&self, b: &[u8]) -> Option<Bitmap> { (b.len() > 50).then(|| Bitmap { w: 64, h: 48, px: vec![0xFF80_8080; 64 * 48] }) }
    fn tell(&self, t: Tell) { let _ = self.0.lock().map(|s| s.send(t)); }
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let url = a[0].clone();
    let (tx, rx) = mpsc::channel();
    let load = |u: &str| get(&Req { method: "GET".into(), url: u.into(), ..Req::default() }).map(|r| String::from_utf8_lossy(&r.body).to_string());
    let mut text = load(&url).expect("page");
    if let Some(s) = a.get(2) {
        let s = s.strip_prefix('@').map_or(s.clone(), |f| std::fs::read_to_string(f).expect("script"));
        text = text.replace("</body>", &format!("<script>addEventListener('load', () => setTimeout(() => {{ {s} }}, 300))</script></body>"));
    }
    let dom = pwb::html::parse_document(&text);
    let base = dom.find_tag("base").first().and_then(|&b| dom.attr(b, "href")).map_or(url.clone(), |h| pwb::url::join(&url, h));
    let mut sheets = HashMap::new();
    for l in dom.find_tag("link") {
        if !dom.attr(l, "rel").unwrap_or("").contains("stylesheet") { continue; }
        let Some(u) = dom.attr(l, "href").map(|h| pwb::url::join(&base, h)) else { continue };
        if let Ok(t) = load(&u) { sheets.insert(u, t); }
    }
    let t0 = Instant::now();
    let h = web::start(Start { url, base, dom, sheets, look: String::new(), view: Viewport { width: 1280.0, height: 800.0 }, dark: false }, Arc::new(O(Mutex::new(tx)))).expect("page thread");
    let secs: f32 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let (mut last, mut doms, mut pads) = (None, 0, 0);
    while t0.elapsed().as_secs_f32() < secs {
        let Ok(t) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        let at = t0.elapsed().as_secs_f32();
        match t {
            Tell::Dom(d, _) => { doms += 1; last = Some(d); h.ask(Ask::Painted(5)); }
            Tell::Canvas(n, b) => { pads += 1; if pads < 4 { println!("[{at:.2}s] canvas {n}: {}x{}, {} pixels drawn", b.w, b.h, b.px.iter().filter(|p| **p >> 24 > 0).count()); } h.ask(Ask::Painted(5)); }
            Tell::Log(k, t) => println!("[{at:.2}s] {k}: {}", t.chars().take(600).collect::<String>()),
            Tell::Title(t) => println!("title: {t}"),
            Tell::Ready => println!("[{at:.2}s] settled"),
            Tell::Go(u, _) => println!("go: {u}"),
            Tell::Url(u, _) => println!("url: {u}"),
            Tell::Submit(n, _) => println!("submit {n}"),
            Tell::Wants(k, m) => println!("wants keys={k} moves={m}"),
            _ => {}
        }
    }
    println!("{doms} documents, {pads} canvas pictures");
    if let Some(d) = last {
        if std::env::var("DOM").is_ok() { let mut o = String::new(); d.outline(0, 0, &mut o); println!("{o}"); }
        let words = d.find_tag("body").first().map_or(String::new(), |&b| d.text_content(b));
        println!("{} nodes, words: {}", d.descendants(0).len(), words.split_whitespace().take(60).collect::<Vec<_>>().join(" "));
    }
}
