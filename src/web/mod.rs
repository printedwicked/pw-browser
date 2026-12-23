//! A page with its scripts running: the document, its events, timers and requests, on a thread of its own.
//!
//! The window never runs a script. It sends [`Ask`]s in (a click, a reply from the network) and gets [`Tell`]s
//! back (a new copy of the document, a place to go), so a script stuck in a loop can't freeze the browser.

use crate::canvas::{Ink, Pad, M};
use crate::css::{self, Viewport};
use crate::dom::{Dom, NodeData, NodeId};
use crate::js::heap::{Kind, Val, A};
use crate::js::{Host, Vm, R};
use crate::layout::{self, Metrics, Rect};
use crate::raster::Bitmap;
use crate::style::{self, Styles};
use crate::gpu::{self, Gl};
use crate::{color, form, html, url};
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use Val::*;

#[derive(Debug, Clone, Default)]
pub struct Req { pub method: String, pub url: String, pub headers: String, pub body: Vec<u8>, pub page: String, /// May it carry sign-ins?
    pub signed: bool }
#[derive(Debug, Clone, Default)]
pub struct Resp { pub url: String, pub status: u32, pub headers: Vec<(String, String)>, pub body: Vec<u8> }

/// What the page needs from the program around it. Called from the page's thread and from its fetching threads.
pub trait Outside: Send + Sync {
    fn metrics(&self, sizes: Arc<HashMap<String, (f32, f32)>>) -> Box<dyn Metrics>;
    fn fetch(&self, r: &Req) -> Result<Resp, String>;
    fn picture(&self, bytes: &[u8]) -> Option<Bitmap>;
    fn tell(&self, t: Tell);
    /// One frame of a film.
    fn still(&self, _url: &str, _page: &str) -> Option<Bitmap> { None }
    fn cookie(&self, _url: &str) -> String { String::new() }
    fn set_cookie(&self, _url: &str, _line: &str) {}
    /// What a site stored last time, as JSON.
    fn stored(&self, _origin: &str) -> Option<String> { None }
    fn store(&self, _origin: &str, _json: &str) {}
    /// Minutes the clock is ahead of UTC at a moment, and the zone's name.
    fn offset(&self) -> fn(f64) -> f64 { |_| 0.0 }
    fn zone(&self) -> String { "UTC".into() }
    /// `alert`, `confirm` and `prompt`: the answer, or nothing if it was dismissed.
    fn dialog(&self, _kind: &str, _text: &str, _value: &str) -> Option<String> { None }
    /// The graphics card, for one 3D canvas, on the calling thread.
    fn gpu(&self) -> Option<Box<dyn gpu::Device>> { None }
    /// A film for this element: from an address, or fed by the page. Its news comes as `Ask::Media` with this serial.
    fn player(&self, _node: NodeId, _serial: u32, _address: Option<&str>, _page: &str, _tx: Sender<Ask>) -> Option<Box<dyn Player>> { None }
    fn playable(&self, _kind: &str) -> bool { false }
    /// Words as a mask: width, height, how far down the baseline is, and a byte a pixel.
    fn letters(&self, _text: &str, _font: &layout::Font) -> Option<(usize, usize, f32, Vec<u8>)> { None }
}
/// A film inside a page. `call` does or tells one thing by name; numbers that aren't known are NaN.
pub trait Player {
    fn call(&mut self, what: &str, x: f64, y: f64, z: f64) -> f64;
    /// What's loaded (-1), can be gone to (-2), was played (-3), or is in one part of the feed.
    fn ranges(&self, which: i32) -> Vec<(f64, f64)>;
    /// A new part for the feed, by its kind; -1 if it can't be.
    fn add(&mut self, kind: &str) -> i32;
    /// Hand a part its next bytes. The number that news of it will carry, or 0.
    fn append(&mut self, i: usize, data: &[u8]) -> f64;
    fn frame(&self) -> Option<Arc<Bitmap>>;
}
pub enum Tell {
    /// A film's next frame, and what to set once it's been taken in.
    Frame(NodeId, Arc<Bitmap>, Arc<std::sync::atomic::AtomicBool>),
    /// Fill the screen with the page, or stop.
    Full(bool),
    /// The document, its style if that changed, and both worked out for a window this size.
    Page(Box<Shot>),
    Picture(String, Arc<Bitmap>), Canvas(NodeId, Arc<Bitmap>), Title(String), Go(String, bool), NewTab(String), Url(String, bool), Step(i32), Scroll(f32, f32),
    /// level, words
    Log(String, String),
    /// The page has finished with an event; the window needn't step in.
    Done(u64, bool),
    Focus(NodeId), Blur, Choose(NodeId), Submit(NodeId, Option<NodeId>), Value(NodeId, String),
    /// The page listens for: 1 keys, 2 mouse movement, 4 the wheel.
    Wants(u8),
    /// A file the page made, to keep: name and contents.
    Save(String, Vec<u8>),
    Ready,
}
/// A page ready to draw.
pub struct Shot { pub dom: Dom, pub css: Option<String>, pub styles: Arc<Styles>, pub view: layout::Page, pub for_view: Viewport }
#[derive(Debug, Clone, Default)]
pub struct Ev { pub id: u64, pub kind: &'static str, pub node: NodeId, pub x: f32, pub y: f32, pub key: String, pub code: String, pub button: i32, /// 1 shift, 2 ctrl, 4 alt, 8 repeat
    pub mods: u8, pub value: Option<String> }
pub enum Ask { Event(Ev), /// From a film: element, serial, what (the engine's own numbers), and a number with it.
    Media(NodeId, u32, u32, f64), Reply(u32, Result<Resp, String>), /// Its address, itself, and whether it is another site's that this page may show but not read.
    Picture(String, Option<Bitmap>, bool), /// Shown, and how many milliseconds drawing it took.
    Painted(u32), Size(f32, f32), /// Fonts the page asked for have come.
    Fonts, Scrolled(f32, f32), Shown(bool), Hash(String), Stop }

/// A running page, as the window holds it. Dropping it stops the page.
pub struct Handle { pub tx: Sender<Ask>, stop: Arc<AtomicU8> }
impl Drop for Handle {
    fn drop(&mut self) {
        self.stop.store(1, Ordering::SeqCst);
        let _ = self.tx.send(Ask::Stop);
    }
}
impl Handle {
    pub fn ask(&self, a: Ask) { let _ = self.tx.send(a); }
    /// Break off whatever script is running now; the page itself lives on.
    pub fn interrupt(&self) { self.stop.store(2, Ordering::SeqCst); }
}
pub struct Start { pub url: String, pub base: String, pub dom: Dom, /// Style sheets already fetched, by address.
    pub sheets: HashMap<String, String>, /// Extra style that goes last.
    pub look: String, pub view: Viewport, pub dark: bool }

/// Who this browser says it is, to sites and to scripts.
pub const AGENT: &str = concat!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) pwb/", env!("CARGO_PKG_VERSION"), " (+https://github.com/printedwicked/pw-browser)");
const STACK: usize = 512 << 20;

pub fn start(s: Start, out: Arc<dyn Outside>) -> Option<Handle> {
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicU8::new(0));
    let h = Handle { tx: tx.clone(), stop: stop.clone() };
    std::thread::Builder::new().name("page".into()).stack_size(STACK).spawn(move || Page::run(s, out, tx, rx, stop)).ok()?;
    Some(h)
}

/// The page's side of the engine: everything the natives below reach through the machine.
pub struct Web {
    pub dom: Dom, out: Arc<dyn Outside>, tx: Sender<Ask>, pub url: String, pub base: String, view: Viewport, scroll: (f32, f32),
    dirty: bool, css_dirty: bool, stale: bool, css: String, sheets: HashMap<String, String>, extra: HashMap<NodeId, String>, look: String,
    styles: Option<Arc<Styles>>, boxes: HashMap<NodeId, Rect>, pinned: std::collections::HashSet<NodeId>, page: Option<layout::Page>, size: (f32, f32), cost: u32, paint: u32, asked: std::collections::HashSet<String>, queue: Arc<std::sync::Mutex<(Vec<String>, u32)>>, sizes: Arc<HashMap<String, (f32, f32)>>, pub pictures: HashMap<String, Arc<Bitmap>>, metrics: Option<Box<dyn Metrics>>,
    timers: BinaryHeap<std::cmp::Reverse<(Instant, u32)>>, dead: std::collections::HashSet<u32>, frame: bool, next: u32, flying: u32, wanted: bool,
    players: HashMap<NodeId, (u32, Box<dyn Player>)>, serial: u32, full: Option<NodeId>, pads: HashMap<NodeId, Pad>, cards: HashMap<NodeId, Gl>, /// Pictures from other sites that didn't say this page may read them.
    far: std::collections::HashSet<String>, hook: Val, saved: Option<(String, String)>, modules: HashMap<String, String>, wants: u8, dark: bool,
}
impl Host for Web {
    fn module(&mut self, name: &str, from: &str) -> Result<(String, Option<String>), String> {
        let bare = !(name.starts_with("./") || name.starts_with("../") || name.starts_with('/') || name.contains("://") || name.starts_with("data:") || name.starts_with("blob:"));
        let target = match self.modules.get(name) { Some(m) => m.clone(), None if bare => return Err(format!("Failed to resolve module specifier \"{name}\"")), None => url::join(from, name) };
        let r = self.out.fetch(&Req { method: "GET".into(), url: target.clone(), page: self.url.clone(), signed: same_origin(&target, &self.url), headers: origin_line(&target, &self.url), ..Req::default() })?;
        if r.status >= 400 { return Err(format!("Failed to fetch dynamically imported module: {target}")); }
        if !same_origin(&r.url, &self.url) && !cors(&r, &self.url, false) { return Err(format!("{target} doesn't allow other sites to use it")); }
        Ok((target, Some(String::from_utf8_lossy(&r.body).into_owned())))
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any { self }
}
pub fn origin(u: &str) -> String { url::split(u).map_or("null".into(), |(s, h, _)| if s == "http" || s == "https" { format!("{s}://{}", h.to_ascii_lowercase()) } else { "null".into() }) }
fn same_origin(a: &str, b: &str) -> bool { let o = origin(a); a.starts_with("data:") || a.starts_with("blob:") || (o != "null" && o == origin(b)) || (a.starts_with("file:") && b.starts_with("file:")) }
fn origin_line(to: &str, page: &str) -> String { if same_origin(to, page) { String::new() } else { format!("Origin: {}\r\n", origin(page)) } }
/// Did the other site say this page may read its answer?
fn cors(r: &Resp, page: &str, signed: bool) -> bool {
    let get = |n: &str| r.headers.iter().find(|h| h.0.eq_ignore_ascii_case(n)).map(|h| h.1.trim().to_string());
    match get("access-control-allow-origin") { Some(a) if a == "*" => !signed, Some(a) => a == origin(page) && (!signed || get("access-control-allow-credentials").as_deref() == Some("true")), None => false }
}
/// An address inside the house or on the VPN. Pages from the open web may not send anything there.
pub fn inside(u: &str) -> bool {
    let h = url::split(u).map_or("", |x| x.1).to_ascii_lowercase();
    let h = h.rsplit('@').next().unwrap_or("");
    if h.starts_with('[') { let h = h.trim_start_matches('['); return h.starts_with("::1") || h.starts_with("fc") || h.starts_with("fd") || h.starts_with("fe80") || h.starts_with("::ffff:"); }
    let h = h.split(':').next().unwrap_or("");
    let p: Vec<u32> = h.split('.').filter_map(|x| x.parse().ok()).collect();
    if p.len() == 4 && h.split('.').count() == 4 { return p[0] == 0 || p[0] == 127 || p[0] == 10 || (p[0] == 192 && p[1] == 168) || (p[0] == 172 && (16..32).contains(&p[1])) || (p[0] == 169 && p[1] == 254) || (p[0] == 100 && (64..128).contains(&p[1])); }
    // Other spellings of a number, one-word names and the usual private endings.
    h == "localhost" || !h.contains('.') || [".localhost", ".local", ".lan", ".vpn", ".internal", ".home", ".home.arpa"].iter().any(|e| h.ends_with(e)) || h.chars().all(|c| c.is_ascii_hexdigit() || c == 'x' || c == '.')
}

impl Web {
    fn attached(&self, mut n: NodeId) -> bool { while let Some(p) = self.dom.nodes[n].parent { n = p; } n == Dom::ROOT }
    fn touch(&mut self, n: NodeId) { if !self.stale || !self.dirty { if self.attached(n) { self.stale = true; self.dirty = true; } } }
    fn detach(&mut self, n: NodeId) { if let Some(p) = self.dom.nodes[n].parent.take() { self.touch(p); if self.styled(n) { self.css_dirty = true; } self.dom.nodes[p].children.retain(|&c| c != n); } }
    /// Does this part of the tree carry style sheets?
    fn styled(&self, n: NodeId) -> bool { let is = |n: NodeId| matches!(self.dom.tag(n), Some("style" | "link")); is(n) || (!self.dom.nodes[n].children.is_empty() && self.dom.descendants(n).into_iter().any(is)) || self.dom.nodes[n].parent.is_some_and(|p| self.dom.tag(p) == Some("style")) }
    fn insert(&mut self, p: NodeId, n: NodeId, before: Option<NodeId>) -> bool {
        let mut x = Some(p);
        while let Some(y) = x { if y == n { return false; } x = self.dom.nodes[y].parent; }
        self.detach(n);
        let at = match before { Some(b) => match self.dom.nodes[p].children.iter().position(|&c| c == b) { Some(i) => i, None => return false }, None => self.dom.nodes[p].children.len() };
        self.dom.nodes[p].children.insert(at, n);
        self.dom.nodes[n].parent = Some(p);
        self.touch(p);
        if self.styled(n) || self.dom.tag(p) == Some("style") { self.css_dirty = true; }
        true
    }
    fn create(&mut self, data: NodeData) -> NodeId { self.dom.nodes.push(crate::dom::Node { parent: None, children: vec![], data }); self.dom.nodes.len() - 1 }
    /// Parse markup into loose nodes.
    fn fragment(&mut self, text: &str, within: &str) -> Vec<NodeId> {
        // SVG inside markup only means something with its parent around it.
        let svg = within == "svg";
        let d = html::parse(&if svg { format!("<svg>{text}</svg>") } else { text.to_string() });
        let root = if svg { d.nodes[Dom::ROOT].children.first().copied().unwrap_or(Dom::ROOT) } else { Dom::ROOT };
        let mut out = vec![];
        for &c in &d.nodes[root].children { out.push(self.copy(&d, c)); }
        out
    }
    fn copy(&mut self, d: &Dom, n: NodeId) -> NodeId {
        let top = self.create(d.nodes[n].data.clone());
        let mut stack = vec![(n, top)];
        while let Some((from, to)) = stack.pop() { for &c in &d.nodes[from].children { let k = self.create(d.nodes[c].data.clone()); self.dom.nodes[k].parent = Some(to); self.dom.nodes[to].children.push(k); stack.push((c, k)); } }
        top
    }
    fn markup(&self, n: NodeId, outer: bool, out: &mut String) {
        let kids = |out: &mut String| self.dom.nodes[n].children.iter().for_each(|&c| self.markup(c, true, out));
        if !outer { return kids(out); }
        match &self.dom.nodes[n].data {
            NodeData::Document => kids(out),
            NodeData::Text(t) => if self.dom.nodes[n].parent.is_some_and(|p| matches!(self.dom.tag(p), Some("script" | "style"))) { out.push_str(t) } else { out.push_str(&t.replace('&', "&amp;").replace('\u{a0}', "&nbsp;").replace('<', "&lt;").replace('>', "&gt;")) },
            NodeData::Comment(t) => { out.push_str("<!--"); out.push_str(t); out.push_str("-->") }
            NodeData::Element { tag, .. } if tag.starts_with('#') => kids(out),
            NodeData::Element { tag, attrs } => {
                out.push('<');
                out.push_str(tag);
                for (k, v) in attrs.iter().filter(|a| !a.0.starts_with('#')) { out.push(' '); out.push_str(k); out.push_str("=\""); out.push_str(&v.replace('&', "&amp;").replace('\u{a0}', "&nbsp;").replace('"', "&quot;")); out.push('"'); }
                out.push('>');
                if matches!(tag.as_str(), "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "source" | "track" | "wbr") { return; }
                kids(out);
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
    }
    /// The page's style, put together again when a sheet came, went or changed.
    fn css(&mut self) {
        if !self.css_dirty { return; }
        self.css_dirty = false;
        let mut all = String::new();
        for n in self.dom.descendants(Dom::ROOT) {
            let text = match self.dom.tag(n) {
                Some("style") => { let mut t = url::absolutize_css(&self.dom.text_content(n), &self.base); if let Some(x) = self.extra.get(&n) { t.push_str(x); } t }
                Some("link") if self.dom.attr(n, "rel").unwrap_or("").to_ascii_lowercase().split_whitespace().any(|r| r == "stylesheet") && self.dom.attr(n, "disabled").is_none() => match self.dom.attr(n, "href").and_then(|h| self.sheets.get(&url::join(&self.base, h))) { Some(t) => t.clone(), None => continue },
                _ => continue,
            };
            // Sheets loaded lazily say media="print" and swap it when they arrive, which they have.
            match self.dom.attr(n, "media").filter(|m| !m.trim().is_empty() && !m.eq_ignore_ascii_case("all") && self.dom.attr(n, "onload").is_none()) { Some(m) => all.push_str(&format!("@media {m} {{ {text} }}\n")), None => { all.push_str(&text); all.push('\n') } }
        }
        if let Some(x) = self.extra.get(&Dom::ROOT) { all.push_str(x); }
        all.push_str(&self.look);
        self.stale = true;
        self.dirty = true;
        self.css = all;
    }
    /// Work out where everything is, if anything changed since last time.
    fn measure(&mut self) {
        self.css();
        if !self.stale && self.styles.is_some() { return; }
        self.stale = false;
        let clock = Instant::now();
        let st = style::compute(&self.dom, &self.css, self.view);
        let mut m = self.metrics.take().unwrap_or_else(|| self.out.metrics(self.sizes.clone()));
        let p = layout::layout(&self.dom, &st, self.view, m.as_mut());
        self.metrics = Some(m);
        self.boxes.clear();
        self.pinned.clear();
        for (n, r, fixed) in &p.boxes { join(&mut self.boxes, *n, *r); if *fixed { self.pinned.insert(*n); } }
        self.size = (p.width, p.height);
        for (n, (_, f)) in &mut self.players {
            // Cut to fit, it's shown larger than its box; then it keeps its own size.
            let r = self.boxes.get(n).filter(|_| !matches!(st.get(*n, "object-fit"), Some("cover" | "fill" | "none")));
            f.call("room", r.map_or(0.0, |r| r.w as f64), r.map_or(0.0, |r| r.h as f64), 0.0);
        }
        let shown: Vec<String> = p.items.iter().filter_map(|i| if let layout::Paint::Image { src, .. } = &i.paint { Some(src.clone()) } else { None }).collect();
        self.page = Some(p);
        self.styles = Some(Arc::new(st));
        self.cost = clock.elapsed().as_millis() as u32;
        self.get_pictures(shown);
    }
    /// Fetch pictures not asked for yet, eight at a time.
    fn get_pictures(&mut self, list: Vec<String>) {
        let new: Vec<String> = list.into_iter().filter(|s| !s.starts_with("canvas:") && !s.is_empty() && !self.pictures.contains_key(s) && self.asked.len() < 2000 && self.asked.insert(s.clone())).collect();
        if new.is_empty() { return; }
        let Ok(mut q) = self.queue.lock() else { return };
        q.0.splice(0..0, new.into_iter().rev());
        while q.1 < 8 && (q.1 as usize) < q.0.len() {
            q.1 += 1;
            let (queue, out, tx, base, page) = (self.queue.clone(), self.out.clone(), self.tx.clone(), self.base.clone(), self.url.clone());
            let ok = std::thread::Builder::new().name("pictures".into()).spawn(move || loop {
                let src = { let Ok(mut q) = queue.lock() else { return }; match q.0.pop() { Some(s) => s, None => { q.1 -= 1; return; } } };
                // A film without a cover: a frame of it. Never readable by the page.
                if let Some(f) = src.strip_prefix("film:") {
                    let p = out.still(&url::join(&base, f), &page);
                    if tx.send(Ask::Picture(src, p, true)).is_err() { return; }
                    continue;
                }
                let r = guarded(&*out, "GET", &url::join(&base, &src), "", vec![], 3, true, &page);
                let r = r.ok().filter(|r| r.status < 400);
                let far = r.as_ref().is_some_and(|r| !same_origin(&r.url, &page) && !src.starts_with("data:") && !cors(r, &page, false));
                let p = r.and_then(|r| out.picture(&r.body));
                if tx.send(Ask::Picture(src, p, far)).is_err() { return; }
            }).is_ok();
            if !ok { q.1 -= 1; break; }
        }
    }
    fn rect(&mut self, n: NodeId) -> Option<Rect> {
        self.measure();
        if let Some(r) = self.boxes.get(&n) { let (x, y) = if self.pinned.contains(&n) { self.scroll } else { (0.0, 0.0) }; return Some(Rect::new(r.x + x, r.y + y, r.w, r.h)); }
        // An inline element with only elements inside it covers what they cover.
        let mut all = HashMap::new();
        for c in self.dom.descendants(n) { if let Some(r) = self.boxes.get(&c) { join(&mut all, 0, *r); } }
        all.remove(&0)
    }
}
fn join(m: &mut HashMap<NodeId, Rect>, n: NodeId, r: Rect) {
    m.entry(n).and_modify(|o| { let (x, y) = (o.x.min(r.x), o.y.min(r.y)); *o = Rect::new(x, y, (o.x + o.w).max(r.x + r.w) - x, (o.y + o.h).max(r.y + r.h) - y); }).or_insert(r);
}

fn web(v: &mut Vm) -> &mut Web { v.host.as_mut().and_then(|h| h.as_any().downcast_mut::<Web>()).expect("page") }
fn num(v: &Vm, a: A, i: u32) -> f32 { if let Num(n) = v.arg(a, i) { n as f32 } else { 0.0 } }
fn node(v: &mut Vm, a: A, i: u32) -> NodeId { let n = if let Num(n) = v.arg(a, i) { n as usize } else { 0 }; n.min(web(v).dom.nodes.len() - 1) }
fn text(v: &mut Vm, a: A, i: u32) -> R<String> { let x = v.arg(a, i); v.to_string(x) }
fn id(n: Option<NodeId>) -> Val { n.map_or(Null, |n| Num(n as f64)) }
fn ids(v: &mut Vm, l: Vec<NodeId>) -> Val { v.array(l.into_iter().map(|n| Num(n as f64)).collect()) }
fn strs(v: &mut Vm, l: Vec<String>) -> Val { let l = l.iter().map(|s| v.text(s)).collect(); v.array(l) }

fn real(v: &Vm, a: A, i: u32) -> f64 { if let Num(n) = v.arg(a, i) { n } else { 0.0 } }
fn int(v: &Vm, a: A, i: u32) -> u32 { real(v, a, i) as i64 as u32 }
fn ints(v: &mut Vm, a: A, i: u32) -> R<Vec<u32>> { let x = v.arg(a, i); Ok(v.list(x)?.into_iter().map(|x| if let Num(n) = x { n as i64 as u32 } else { 0 }).collect()) }
/// A typed array's bytes, four at a time.
fn quads(v: &Vm, a: A, i: u32) -> Vec<u32> { v.bytes_of(v.arg(a, i)).unwrap_or_default().chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect() }
/// Do something with a canvas's 3D context, if it has one and the card is listening.
fn card<T>(v: &mut Vm, a: A, f: impl FnOnce(&mut Gl) -> T) -> Option<T> { let n = node(v, a, 0); web(v).cards.get_mut(&n).filter(|g| g.wake()).map(f) }
/// Bring what the card drew into the canvas's own picture.
fn show(w: &mut Web, n: NodeId) { if let (Some(g), Some(p)) = (w.cards.get_mut(&n).filter(|g| g.drawn && g.wake()), w.pads.get_mut(&n)) { p.pic = g.picture(); p.changed = true; } }

type F = fn(&mut Vm, A) -> R<Val>;
const NATIVES: &[(&str, u32, F, i32)] = &[
    // ---- films
    ("filmOpen", 2, |v, a| {
        let n = node(v, a, 0);
        let u = if v.arg(a, 1) == Null { None } else { Some(text(v, a, 1)?) };
        let w = web(v);
        w.players.remove(&n);
        // An address in the house is no more for films than for anything else.
        if u.as_ref().is_some_and(|u| !(u.starts_with("http:") || u.starts_with("https:")) || inside(u) && !inside(&w.url)) || w.players.len() >= 24 { return Ok(Num(0.0)); }
        w.serial += 1;
        let i = w.serial;
        let Some(p) = w.out.player(n, i, u.as_deref(), &w.url, w.tx.clone()) else { return Ok(Num(0.0)) };
        w.players.insert(n, (i, p));
        w.stale = true;
        Ok(Num(i as f64))
    }, 0),
    ("filmClose", 1, |v, a| { let n = node(v, a, 0); web(v).players.remove(&n); Ok(Undef) }, 0),
    ("film", 5, |v, a| { let n = node(v, a, 0); let k = text(v, a, 1)?; let (x, y, z) = (real(v, a, 2), real(v, a, 3), real(v, a, 4)); Ok(match web(v).players.get_mut(&n) { Some(p) => Num(p.1.call(&k, x, y, z)), None => Undef }) }, 0),
    ("filmRanges", 2, |v, a| { let n = node(v, a, 0); let i = real(v, a, 1) as i32; let l = web(v).players.get(&n).map_or(vec![], |p| p.1.ranges(i)); Ok(v.array(l.into_iter().flat_map(|r| [Num(r.0), Num(r.1)]).collect())) }, 0),
    ("filmAdd", 2, |v, a| { let n = node(v, a, 0); let k = text(v, a, 1)?; Ok(Num(web(v).players.get_mut(&n).map_or(-1, |p| p.1.add(&k)) as f64)) }, 0),
    ("filmAppend", 3, |v, a| { let n = node(v, a, 0); let i = real(v, a, 1) as usize; let b = v.bytes_of(v.arg(a, 2)).unwrap_or_default(); Ok(Num(web(v).players.get_mut(&n).map_or(0.0, |p| p.1.append(i, &b)))) }, 0),
    ("filmPlayable", 1, |v, a| { let k = text(v, a, 0)?; Ok(Bool(web(v).out.playable(&k))) }, 0),
    // Its frame as it is now, for a canvas to draw: the picture's name.
    ("filmFrame", 1, |v, a| { let n = node(v, a, 0); let w = web(v); let k = format!("bitmap:film{n}"); Ok(match w.players.get(&n).and_then(|p| p.1.frame()) { Some(p) => { let (x, y) = (p.w as f64, p.h as f64); w.pictures.insert(k.clone(), p); let k = v.text(&k); v.array(vec![k, Num(x), Num(y)]) } None => Null }) }, 0),
    ("filmSize", 3, |v, a| { let n = node(v, a, 0); let s = (num(v, a, 1), num(v, a, 2)); let w = web(v); Arc::make_mut(&mut w.sizes).insert(format!("canvas:{n}"), s); w.metrics = None; w.touch(n); Ok(Undef) }, 0),
    ("full", 1, |v, a| { let n = if v.arg(a, 0) == Null { None } else { Some(node(v, a, 0)) }; let w = web(v); w.full = n; w.out.tell(Tell::Full(n.is_some())); Ok(Undef) }, 0),
    ("hook", 1, |v, a| { let f = v.arg(a, 0); v.kept.push(f); web(v).hook = f; Ok(Undef) }, 0),
    // ---- the tree
    ("type", 1, |v, a| { let n = node(v, a, 0); Ok(Num(match &web(v).dom.nodes[n].data { NodeData::Document => 9.0, NodeData::Element { tag, .. } if tag.starts_with('#') => 11.0, NodeData::Element { .. } => 1.0, NodeData::Text(_) => 3.0, NodeData::Comment(_) => 8.0 })) }, 0),
    ("tag", 1, |v, a| { let n = node(v, a, 0); let t = web(v).dom.tag(n).map(str::to_string); Ok(match t { Some(t) => v.text(&t), None => Null }) }, 0),
    ("attr", 2, |v, a| { let n = node(v, a, 0); let k = text(v, a, 1)?; let t = web(v).dom.attr(n, &k).map(str::to_string); Ok(match t { Some(t) => v.text(&t), None => Null }) }, 0),
    ("setAttr", 3, |v, a| {
        let n = node(v, a, 0);
        let k = text(v, a, 1)?;
        let x = if v.arg(a, 2) == Null { None } else { Some(text(v, a, 2)?) };
        let w = web(v);
        if let NodeData::Element { tag, attrs } = &mut w.dom.nodes[n].data {
            let sheet = tag == "link" || tag == "style";
            match (attrs.iter_mut().find(|e| e.0 == k), x) { (Some(e), Some(x)) => { if e.1 == x { return Ok(Undef); } e.1 = x } (None, Some(x)) => attrs.push((k.clone(), x)), (Some(_), None) => attrs.retain(|e| e.0 != k), _ => return Ok(Undef) }
            if sheet { w.css_dirty = true; }
            w.touch(n);
        }
        Ok(Undef)
    }, 0),
    ("attrs", 1, |v, a| { let n = node(v, a, 0); let l = if let NodeData::Element { attrs, .. } = &web(v).dom.nodes[n].data { attrs.iter().map(|e| e.0.clone()).filter(|k| !k.starts_with('#')).collect() } else { vec![] }; Ok(strs(v, l)) }, 0),
    ("kids", 1, |v, a| { let n = node(v, a, 0); let l = web(v).dom.nodes[n].children.clone(); Ok(ids(v, l)) }, 0),
    ("near", 2, |v, a| { let n = node(v, a, 0); let k = num(v, a, 1) as i32; let d = &web(v).dom; let r = match k { 0 => d.nodes[n].parent, 1 => d.nodes[n].children.first().copied(), 2 => d.nodes[n].children.last().copied(), 3 => near(d, n, 1), _ => near(d, n, -1) }; Ok(id(r)) }, 0),
    ("data", 1, |v, a| { let n = node(v, a, 0); let t = match &web(v).dom.nodes[n].data { NodeData::Text(t) | NodeData::Comment(t) => t.clone(), _ => return Ok(Null) }; Ok(v.text(&t)) }, 0),
    ("setData", 2, |v, a| { let n = node(v, a, 0); let s = text(v, a, 1)?; let w = web(v); if let NodeData::Text(t) | NodeData::Comment(t) = &mut w.dom.nodes[n].data { if *t != s { *t = s; w.touch(n); if w.dom.nodes[n].parent.is_some_and(|p| w.dom.tag(p) == Some("style")) { w.css_dirty = true; } } } Ok(Undef) }, 0),
    ("words", 1, |v, a| { let n = node(v, a, 0); let t = web(v).dom.text_content(n); Ok(v.text(&t)) }, 0),
    ("make", 2, |v, a| { let s = text(v, a, 1)?; let d = match num(v, a, 0) as i32 { 1 => NodeData::Element { tag: s, attrs: vec![] }, 3 => NodeData::Text(s), _ => NodeData::Comment(s) }; Ok(Num(web(v).create(d) as f64)) }, 0),
    ("insert", 3, |v, a| { let (p, n) = (node(v, a, 0), node(v, a, 1)); let b = if let Num(b) = v.arg(a, 2) { Some(b as usize) } else { None }; Ok(Bool(web(v).insert(p, n, b))) }, 0),
    ("detach", 1, |v, a| { let n = node(v, a, 0); web(v).detach(n); Ok(Undef) }, 0),
    ("attached", 1, |v, a| { let n = node(v, a, 0); Ok(Bool(web(v).attached(n))) }, 0),
    ("clone", 2, |v, a| { let n = node(v, a, 0); let deep = v.arg(a, 1) == Bool(true); let w = web(v); if !deep { let d = w.dom.nodes[n].data.clone(); return Ok(Num(w.create(d) as f64)); } let top = w.create(w.dom.nodes[n].data.clone()); let mut stack = vec![(n, top)]; while let Some((f, t)) = stack.pop() { for c in w.dom.nodes[f].children.clone() { let k = w.create(w.dom.nodes[c].data.clone()); w.dom.nodes[k].parent = Some(t); w.dom.nodes[t].children.push(k); stack.push((c, k)); } } Ok(Num(top as f64)) }, 0),
    ("html", 2, |v, a| { let n = node(v, a, 0); let outer = v.arg(a, 1) == Bool(true); let mut s = String::new(); web(v).markup(n, outer, &mut s); Ok(v.text(&s)) }, 0),
    ("parse", 2, |v, a| { let s = text(v, a, 0)?; let t = text(v, a, 1)?; let l = web(v).fragment(&s, &t); Ok(ids(v, l)) }, 0),
    ("parsePage", 1, |v, a| { let s = text(v, a, 0)?; let d = html::parse_document(&s); let w = web(v); let top = w.create(NodeData::Element { tag: "#document".into(), attrs: vec![] }); for &c in &d.nodes[Dom::ROOT].children { let k = w.copy(&d, c); w.dom.nodes[k].parent = Some(top); w.dom.nodes[top].children.push(k); } Ok(Num(top as f64)) }, 0),
    // mode: 0 first, 1 all, 2 does this one match, 3 nearest above
    ("find", 3, |v, a| {
        let n = node(v, a, 0);
        let s = text(v, a, 1)?;
        let mode = num(v, a, 2) as i32;
        let Some(sel) = css::selectors(&s.replace(":scope", &format!("[data-pwb-scope=\"{n}\"]"))) else { return Ok(Bool(false)) };
        if sel.is_empty() { return Ok(Bool(false)); }
        let scoped = s.contains(":scope");
        let w = web(v);
        if scoped { form::set_attr(&mut w.dom, n, "data-pwb-scope", Some(&n.to_string())); }
        let d = &w.dom;
        let hit = |x: NodeId| d.is_element(x) && sel.iter().any(|q| style::matches(d, x, q));
        let mut out = vec![];
        match mode {
            2 => if hit(n) { out.push(n) },
            3 => { let mut x = Some(n); while let Some(y) = x { if hit(y) { out.push(y); break; } x = d.nodes[y].parent; } }
            _ => { let mut stack: Vec<NodeId> = d.nodes[n].children.iter().rev().copied().collect(); while let Some(x) = stack.pop() { if hit(x) { out.push(x); if mode == 0 { break; } } stack.extend(d.nodes[x].children.iter().rev()); } }
        }
        if scoped { form::set_attr(&mut w.dom, n, "data-pwb-scope", None); }
        Ok(ids(v, out))
    }, 0),
    ("order", 2, |v, a| { let (x, y) = (node(v, a, 0), node(v, a, 1)); let w = web(v); let path = |mut n: NodeId| { let mut p = vec![n]; while let Some(q) = w.dom.nodes[n].parent { p.push(q); n = q; } p.reverse(); p }; let (p, q) = (path(x), path(y)); if p[0] != q[0] { return Ok(Num(1.0 + 32.0 + 4.0)); } let k = p.iter().zip(&q).take_while(|(a, b)| a == b).count(); Ok(Num(if k == p.len() && k == q.len() { 0.0 } else if k == p.len() { 20.0 } else if k == q.len() { 10.0 } else { let c = &w.dom.nodes[p[k - 1]].children; if c.iter().position(|&n| n == p[k]) < c.iter().position(|&n| n == q[k]) { 4.0 } else { 2.0 } })) }, 0),
    // ---- style and position
    ("rect", 1, |v, a| { let n = node(v, a, 0); Ok(match web(v).rect(n) { Some(r) => v.array(vec![Num(r.x as f64), Num(r.y as f64), Num(r.w as f64), Num(r.h as f64)]), None => Null }) }, 0),
    ("hitAt", 2, |v, a| { let (x, y) = (num(v, a, 0), num(v, a, 1)); let w = web(v); w.measure(); let best = match (&w.page, &w.styles) { (Some(p), Some(s)) => layout::hit(p, s, x, y, w.scroll), _ => None }; Ok(id(best)) }, 0),
    ("computed", 2, |v, a| {
        let n = node(v, a, 0);
        let p = text(v, a, 1)?;
        let w = web(v);
        w.measure();
        let r = w.boxes.get(&n).copied();
        let Some(st) = &w.styles else { return Ok(Null) };
        if n >= st.by_node.len() || !w.dom.is_element(n) { return Ok(Null); }
        let shown = r.filter(|_| st.display(n) != "inline");
        let s = match p.as_str() {
            "display" => st.display(n).to_string(), "font-size" => format!("{}px", st.font_px(n)),
            "width" | "height" if shown.is_some() => { let r = shown.unwrap_or_default(); let px = |k: &str| st.get(n, k).and_then(|x| crate::length::resolve(x, st.font_px(n), Some(r.w), w.view)).unwrap_or(0.0); let sides = if p == "width" { ["left", "right"] } else { ["top", "bottom"] }; let full = if p == "width" { r.w } else { r.h }; if st.get(n, "box-sizing") == Some("border-box") { format!("{full}px") } else { format!("{}px", (full - sides.iter().map(|s| px(&format!("padding-{s}")) + if st.get(n, &format!("border-{s}-style")).is_none_or(|b| b == "none") { 0.0 } else { px(&format!("border-{s}-width")) }).sum::<f32>()).max(0.0)) } }
            k => match st.get(n, k) { Some(x) => { let l = crate::length::resolve(x, st.font_px(n), None, w.view); if let (Some(l), true) = (l, x.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '.' || x.starts_with("calc(")) && !matches!(k, "opacity" | "z-index" | "flex-grow" | "flex-shrink" | "order" | "font-weight" | "line-height") && !k.starts_with("--")) { format!("{l}px") } else if k.contains("color") { color::parse(x).map_or(x.to_string(), |c| if c.3 == 255 { format!("rgb({}, {}, {})", c.0, c.1, c.2) } else { format!("rgba({}, {}, {}, {})", c.0, c.1, c.2, (c.3 as f32 / 255.0 * 100.0).round() / 100.0) }) } else { x.to_string() } } None => return Ok(Null) },
        };
        Ok(v.text(&s))
    }, 0),
    ("pageSize", 0, |v, _| { let w = web(v); w.measure(); let s = w.size; Ok(v.array(vec![Num(s.0 as f64), Num(s.1 as f64)])) }, 0),
    ("view", 0, |v, _| { let w = web(v); let (a, b, c, d) = (w.view.width, w.view.height, w.scroll.0, w.scroll.1); Ok(v.array(vec![Num(a as f64), Num(b as f64), Num(c as f64), Num(d as f64)])) }, 0),
    ("scroll", 2, |v, a| { let (x, y) = (num(v, a, 0), num(v, a, 1)); let w = web(v); w.measure(); let (x, y) = (x.min(w.size.0 - w.view.width).max(0.0), y.min(w.size.1 - w.view.height).max(0.0)); if (x, y) != w.scroll { w.scroll = (x, y); flush(v); let w = web(v); w.out.tell(Tell::Scroll(x, y)); } Ok(Undef) }, 0),
    ("media", 1, |v, a| { let q = text(v, a, 0)?; let w = web(v); let q = if w.dark { q.replace("prefers-color-scheme: dark", "min-width: 0px").replace("prefers-color-scheme:dark", "min-width:0px") } else { q }; let vp = w.view; Ok(Bool(css::media(&q, vp))) }, 0),
    ("addSheet", 2, |v, a| { let n = node(v, a, 0); let s = text(v, a, 1)?; let w = web(v); let s = url::absolutize_css(&s, &w.base); w.extra.insert(n, s); w.css_dirty = true; Ok(Undef) }, 0),
    ("gotSheet", 3, |v, a| { let (u, s, from) = (text(v, a, 0)?, text(v, a, 1)?, text(v, a, 2)?); let w = web(v); let s = url::absolutize_css(&s, &from); w.sheets.insert(u, s); w.css_dirty = true; Ok(Undef) }, 0),
    ("hasSheet", 1, |v, a| { let u = text(v, a, 0)?; Ok(Bool(web(v).sheets.contains_key(&u))) }, 0),
    ("cssOk", 1, |v, a| { let s = text(v, a, 0)?; Ok(Bool(css::selectors(&s).is_some())) }, 0),
    // ---- time
    ("now", 0, |v, _| Ok(Num((v.started.elapsed().as_micros() / 100) as f64 / 10.0)), 0),
    ("timer", 1, |v, a| { let ms = num(v, a, 0).max(0.0) as u64; let w = web(v); w.next += 1; let i = w.next; w.timers.push(std::cmp::Reverse((Instant::now() + Duration::from_millis(ms.min(1 << 31)), i))); Ok(Num(i as f64)) }, 0),
    ("noTimer", 1, |v, a| { let i = num(v, a, 0) as u32; web(v).dead.insert(i); Ok(Undef) }, 0),
    ("frame", 0, |v, _| { web(v).frame = true; Ok(Undef) }, 0),
    // ---- the network
    ("fetch", 6, |v, a| {
        let (method, u, headers) = (text(v, a, 0)?, text(v, a, 1)?, text(v, a, 2)?);
        let body = v.arg(a, 3);
        let body = if body.nullish() { vec![] } else { v.bytes_of(body).unwrap_or_default() };
        // 0 anything goes unread, 1 read if allowed, 2 same origin only
        let mode = num(v, a, 4) as i32;
        let signed = v.arg(a, 5) == Bool(true);
        let w = web(v);
        w.next += 1;
        let i = w.next;
        w.flying += 1;
        let (out, tx, page) = (w.out.clone(), w.tx.clone(), w.url.clone());
        let spawned = std::thread::Builder::new().name("fetch".into()).spawn(move || { let r = guarded(&*out, &method, &u, &headers, body, mode, signed, &page); let _ = tx.send(Ask::Reply(i, r)); });
        if spawned.is_err() { let _ = web(v).tx.send(Ask::Reply(i, Err("too many requests at once".into()))); }
        Ok(Num(i as f64))
    }, 0),
    ("cookie", 1, |v, a| { if a.n > 0 { let s = text(v, a, 0)?; let w = web(v); w.out.set_cookie(&w.url, &s); return Ok(Undef); } let w = web(v); let s = w.out.cookie(&w.url); Ok(v.text(&s)) }, 0),
    ("stored", 0, |v, _| { let w = web(v); let s = w.out.stored(&origin(&w.url)); Ok(match s { Some(s) => v.text(&s), None => Null }) }, 0),
    ("store", 1, |v, a| { let s = text(v, a, 0)?; let w = web(v); w.saved = Some((origin(&w.url), s)); Ok(Undef) }, 0),
    // ---- addresses
    ("agent", 0, |v, _| Ok(v.text(AGENT)), 0),
    ("url", 0, |v, _| { let s = web(v).url.clone(); Ok(v.text(&s)) }, 0),
    ("base", 0, |v, _| { let s = web(v).base.clone(); Ok(v.text(&s)) }, 0),
    ("join", 2, |v, a| { let (b, l) = (text(v, a, 0)?, text(v, a, 1)?); let s = url::join(&b, &l); Ok(v.text(&s)) }, 0),
    ("setUrl", 2, |v, a| { let s = text(v, a, 0)?; let r = v.arg(a, 1) == Bool(true); let w = web(v); if origin(&s) != origin(&w.url) { return Ok(Bool(false)); } w.url = s.clone(); if w.dom.find_tag("base").is_empty() { w.base = s.clone(); } w.out.tell(Tell::Url(s, r)); Ok(Bool(true)) }, 0),
    ("go", 2, |v, a| { let s = text(v, a, 0)?; let m = num(v, a, 1) as i32; let w = web(v); w.out.tell(if m == 2 { Tell::NewTab(s) } else { Tell::Go(s, m == 1) }); Ok(Undef) }, 0),
    ("step", 1, |v, a| { let n = num(v, a, 0) as i32; web(v).out.tell(Tell::Step(n)); Ok(Undef) }, 0),
    // ---- the window
    ("tell", 2, |v, a| {
        let k = text(v, a, 0)?;
        let n = node(v, a, 1);
        flush(v);
        let t = match k.as_str() { "focus" => Tell::Focus(n), "blur" => Tell::Blur, "choose" => Tell::Choose(n), "submit" => { let b = if let Num(b) = v.arg(a, 2) { Some(b as usize) } else { None }; Tell::Submit(n, b) } "value" => { let s = text(v, a, 2)?; Tell::Value(n, s) } "title" => { let s = text(v, a, 2)?; Tell::Title(s) } _ => return Ok(Undef) };
        web(v).out.tell(t);
        Ok(Undef)
    }, 0),
    ("wants", 1, |v, a| { let k = num(v, a, 0) as u8; let w = web(v); if w.wants | k != w.wants { w.wants |= k; w.out.tell(Tell::Wants(w.wants)); } Ok(Undef) }, 0),
    ("save", 2, |v, a| { let s = text(v, a, 0)?; let x = v.arg(a, 1); let b = v.bytes_of(x).unwrap_or_default(); web(v).out.tell(Tell::Save(s, b)); Ok(Undef) }, 0),
    ("picture", 1, |v, a| { let s = text(v, a, 0)?; web(v).get_pictures(vec![s]); Ok(Undef) }, 0),
    ("source", 1, |v, a| { let n = node(v, a, 0); let s = layout::image_source(&web(v).dom, n); Ok(match s { Some(s) => v.text(&s), None => Null }) }, 0),
    ("dialog", 3, |v, a| { let (k, t, d) = (text(v, a, 0)?, text(v, a, 1)?, text(v, a, 2)?); let r = web(v).out.clone().dialog(&k, &t, &d); Ok(match r { Some(s) => v.text(&s), None => Null }) }, 0),
    ("log", 2, |v, a| { let k = text(v, a, 0)?; let mut l = vec![]; for i in 1..a.n { let x = v.arg(a, i); l.push(v.show(x, 0)); } web(v).out.tell(Tell::Log(k, l.join(" "))); Ok(Undef) }, 0),
    ("why", 1, |v, a| { let x = v.arg(a, 0); let s = v.describe(x); Ok(v.text(&s)) }, 0),
    // ---- running code
    ("run", 2, |v, a| { let (s, u) = (text(v, a, 0)?, text(v, a, 1)?); v.run_script(&s, &u) }, 0),
    ("module", 2, |v, a| { let u = text(v, a, 0)?; let s = if v.arg(a, 1).nullish() { None } else { Some(text(v, a, 1)?) }; v.run_module(s.as_deref(), &u).map(Obj) }, 0),
    ("importMap", 2, |v, a| { let (k, u) = (text(v, a, 0)?, text(v, a, 1)?); web(v).modules.insert(k, u); Ok(Undef) }, 0),
    // ---- bytes
    ("utf8", 1, |v, a| { let s = text(v, a, 0)?; Ok(v.bytes_array(s.into_bytes())) }, 0),
    ("fromUtf8", 2, |v, a| { let x = v.arg(a, 0); let b = v.bytes_of(x).unwrap_or_default(); if v.arg(a, 1) == Bool(true) && std::str::from_utf8(&b).is_err() { return Ok(Null); } let s = String::from_utf8_lossy(&b).into_owned(); Ok(v.text(&s)) }, 0),
    ("b64", 1, |v, a| {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let x = v.arg(a, 0);
        let b = v.bytes_of(x).unwrap_or_default();
        let mut s = String::with_capacity(b.len() * 4 / 3 + 4);
        for c in b.chunks(3) { let n = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize; for i in 0..4 { s.push(if i > c.len() { '=' } else { A[n >> (18 - 6 * i) & 63] as char }); } }
        Ok(v.text(&s))
    }, 0),
    ("random", 1, |v, a| { let x = v.arg(a, 0); let n = v.bytes_of(x).map_or(0, |b| b.len()); v.fill_bytes(x, &noise(n)); Ok(x) }, 0),
    ("sha256", 1, |v, a| { let x = v.arg(a, 0); let b = v.bytes_of(x).unwrap_or_default(); Ok(v.bytes_array(sha256(&b).to_vec())) }, 0),
    // ---- pictures
    ("pictureSize", 1, |v, a| { let s = text(v, a, 0)?; Ok(match web(v).sizes.get(&s).copied() { Some((x, y)) => v.array(vec![Num(x as f64), Num(y as f64)]), None => Null }) }, 0),
    ("decode", 2, |v, a| { let k = text(v, a, 0)?; let x = v.arg(a, 1); let b = v.bytes_of(x).unwrap_or_default(); let w = web(v); match w.out.picture(&b) { Some(p) => { let s = (p.w as f64, p.h as f64); w.add_picture(k, p); Ok(v.array(vec![Num(s.0), Num(s.1)])) } None => Ok(Null) } }, 0),
    ("pad", 3, |v, a| { let n = node(v, a, 0); let (x, y) = (num(v, a, 1) as usize, num(v, a, 2) as usize); web(v).pads.insert(n, Pad::new(x, y)); Ok(Undef) }, 0),
    ("draw", 3, draw, 0),
    ("padRead", 5, |v, a| { let n = node(v, a, 0); let (x, y, w, h) = (num(v, a, 1) as i32, num(v, a, 2) as i32, num(v, a, 3) as usize, num(v, a, 4) as usize); if w * h > 1 << 27 { return Err(v.re("too big")); } let b = web(v).pads.get(&n).map_or(vec![0; w * h * 4], |p| p.read(x, y, w, h)); Ok(v.bytes_array(b)) }, 0),
    ("padWrite", 10, |v, a| { let n = node(v, a, 0); let d = v.arg(a, 1); let d = v.bytes_of(d).unwrap_or_default(); let q: Vec<i32> = (2..10).map(|i| num(v, a, i) as i32).collect(); if let Some(p) = web(v).pads.get_mut(&n) { p.write(&d, q[0].max(0) as usize, q[1].max(0) as usize, q[2], q[3], [q[4], q[5], q[6], q[7]]); } Ok(Undef) }, 0),
    ("png", 1, |v, a| { let n = node(v, a, 0); let b = web(v).pads.get(&n).map_or(vec![], |p| png(&p.read(0, 0, p.pic.w, p.pic.h), p.pic.w, p.pic.h)); Ok(v.bytes_array(b)) }, 0),
    // ---- 3D: gpu.rs checks and passes on; the first argument is always the canvas
    ("glNames", 0, |v, _| Ok(v.text(include_str!("webgl.txt").trim())), 0),
    ("glOps", 0, |v, _| { let s = gpu::OPS.iter().map(|o| o.0).collect::<Vec<_>>().join(" "); Ok(v.text(&s)) }, 0),
    ("glStart", 7, |v, a| {
        let n = node(v, a, 0);
        let (x, y) = (num(v, a, 1) as usize, num(v, a, 2) as usize);
        let on = |i| v.arg(a, i) == Bool(true);
        let wants = gpu::Wants { alpha: on(3), smooth: on(4), premultiplied: on(5), old: on(6) };
        let w = web(v);
        if w.cards.len() >= 16 { return Ok(Bool(false)); }
        let Some(g) = w.out.gpu().and_then(|d| Gl::new(d, wants, x, y)) else { return Ok(Bool(false)) };
        w.pads.insert(n, Pad::new(x, y));
        w.cards.insert(n, g);
        Ok(Bool(true))
    }, 0),
    ("glSize", 3, |v, a| { let (x, y) = (num(v, a, 1) as usize, num(v, a, 2) as usize); card(v, a, |g| g.size(x, y)); Ok(Undef) }, 0),
    ("glShow", 1, |v, a| { let n = node(v, a, 0); show(web(v), n); Ok(Undef) }, 0),
    ("glOp", 13, |v, a| {
        let i = num(v, a, 1) as usize;
        let mut q = [0f64; 12];
        for (k, q) in q.iter_mut().enumerate() { *q = match v.arg(a, k as u32 + 2) { Num(n) => n, Bool(b) => b as u8 as f64, _ => 0.0 }; }
        Ok(Num(card(v, a, |g| g.op(i, &q)).unwrap_or(0.0)))
    }, 0),
    ("glError", 1, |v, a| Ok(Num(card(v, a, Gl::error).unwrap_or(0) as f64)), 0),
    ("glFail", 2, |v, a| { let e = int(v, a, 1); card(v, a, |g| g.fail(e)); Ok(Undef) }, 0),
    ("glNew", 2, |v, a| { let k = int(v, a, 1); Ok(Num(card(v, a, |g| g.make(k)).unwrap_or(0) as f64)) }, 0),
    ("glDel", 3, |v, a| { let (k, i) = (int(v, a, 1), int(v, a, 2)); card(v, a, |g| g.drop_one(k, i)); Ok(Undef) }, 0),
    ("glBind", 4, |v, a| { let (k, t, i) = (int(v, a, 1), int(v, a, 2), int(v, a, 3)); card(v, a, |g| match k { 0 => g.buffer(t, i), 1 => g.framebuffer(t, i), _ => g.vertex_array(i) }); Ok(Undef) }, 0),
    ("glInput", 3, |v, a| { let (i, on) = (int(v, a, 1), v.arg(a, 2) == Bool(true)); card(v, a, |g| g.input(i, on)); Ok(Undef) }, 0),
    ("glPointer", 8, |v, a| { let (whole, i, n, k, norm, stride, at) = (v.arg(a, 1) == Bool(true), int(v, a, 2), int(v, a, 3) as i32, int(v, a, 4), v.arg(a, 5) == Bool(true), int(v, a, 6) as i32, real(v, a, 7)); card(v, a, |g| g.pointer(whole, i, n, k, norm, stride, at)); Ok(Undef) }, 0),
    ("glElements", 6, |v, a| { let (m, n, k, at, t) = (int(v, a, 1), int(v, a, 2) as i32, int(v, a, 3), real(v, a, 4), int(v, a, 5) as i32); card(v, a, |g| g.elements(m, n, k, at, t)); Ok(Undef) }, 0),
    ("glBufferData", 4, |v, a| { let (t, u, n) = (int(v, a, 1), int(v, a, 3), real(v, a, 2)); let b = v.bytes_of(v.arg(a, 2)); card(v, a, |g| g.buffer_data(t, b.as_deref(), n, u)); Ok(Undef) }, 0),
    ("glBufferSub", 4, |v, a| { let (t, at) = (int(v, a, 1), real(v, a, 2)); let b = v.bytes_of(v.arg(a, 3)).unwrap_or_default(); card(v, a, |g| g.buffer_sub(t, at, &b)); Ok(Undef) }, 0),
    ("glBufferRead", 4, |v, a| { let (t, at, x) = (int(v, a, 1), real(v, a, 2), v.arg(a, 3)); let n = v.bytes_of(x).map_or(0, |b| b.len()); if let Some(b) = card(v, a, |g| g.buffer_read(t, at, n)).flatten() { v.fill_bytes(x, &b); } Ok(Undef) }, 0),
    ("glStore", 3, |v, a| { let (k, x) = (int(v, a, 1), real(v, a, 2)); card(v, a, |g| g.store(k, x)); Ok(Undef) }, 0),
    ("glStored", 2, |v, a| { let k = int(v, a, 1); Ok(card(v, a, |g| g.stored(k)).flatten().map_or(Null, Num)) }, 0),
    ("glTexture", 15, |v, a| {
        let i = |k| int(v, a, k) as i32;
        let p = gpu::Place { deep: v.arg(a, 1) == Bool(true), sub: v.arg(a, 2) == Bool(true), target: int(v, a, 3), level: i(4), inside: int(v, a, 5), at: (i(6), i(7), i(8)), size: (i(9), i(10), i(11)), format: int(v, a, 12), kind: int(v, a, 13) };
        let x = v.arg(a, 14);
        if let Str(_) = x {
            let s = v.to_string(x)?;
            let w = web(v);
            let from = s.strip_prefix("canvas:").and_then(|c| c.parse().ok());
            if let Some(c) = from { show(w, c); }
            let pic = match from { Some(c) => w.pads.get(&c).map(|p| Arc::new(p.pic.clone())), None => w.pictures.get(&s).cloned() };
            if let Some(pic) = pic { card(v, a, |g| g.texture(p, gpu::From::Picture(&pic))); }
        } else if let Num(n) = x { card(v, a, |g| g.texture(p, gpu::From::Buffer(n))); } else {
            let b = v.bytes_of(x);
            card(v, a, |g| g.texture(p, b.as_deref().map_or(gpu::From::Nothing, gpu::From::Bytes)));
        }
        Ok(Undef)
    }, 0),
    ("glStorage", 8, |v, a| { let (deep, t, n, f, s) = (v.arg(a, 1) == Bool(true), int(v, a, 2), int(v, a, 3) as i32, int(v, a, 4), (int(v, a, 5) as i32, int(v, a, 6) as i32, int(v, a, 7) as i32)); card(v, a, |g| g.storage(deep, t, n, f, s)); Ok(Undef) }, 0),
    ("glRender", 5, |v, a| { let (s, f, x, y) = (int(v, a, 1) as i32, int(v, a, 2), int(v, a, 3) as i32, int(v, a, 4) as i32); card(v, a, |g| g.renderbuffer(s, f, x, y)); Ok(Undef) }, 0),
    ("glRead", 8, |v, a| {
        let i = |k| int(v, a, k) as i32;
        let (at, f, k, x) = ((i(1), i(2), i(3), i(4)), int(v, a, 5), int(v, a, 6), v.arg(a, 7));
        if let Num(n) = x { card(v, a, |g| g.read_to_buffer(at, f, k, n)); return Ok(Undef); }
        let mut b = v.bytes_of(x).unwrap_or_default();
        card(v, a, |g| g.read(at, f, k, &mut b));
        v.fill_bytes(x, &b);
        Ok(Undef)
    }, 0),
    ("glDrawBuffers", 2, |v, a| { let l = ints(v, a, 1)?; card(v, a, |g| g.draw_buffers(&l)); Ok(Undef) }, 0),
    ("glClearBuffer", 5, |v, a| { let (k, b, i, l) = (int(v, a, 1), int(v, a, 2), int(v, a, 3) as i32, quads(v, a, 4)); card(v, a, |g| g.clear_buffer(k, b, i, &l)); Ok(Undef) }, 0),
    ("glUniform", 5, |v, a| { let (k, at, turn, l) = (int(v, a, 1) as usize, int(v, a, 2) as i32, v.arg(a, 3) == Bool(true), quads(v, a, 4)); card(v, a, |g| g.uniform(k, at, turn, &l)); Ok(Undef) }, 0),
    ("glSource", 3, |v, a| { let (i, s) = (int(v, a, 1), text(v, a, 2)?); card(v, a, |g| g.source(i, &s)); Ok(Undef) }, 0),
    ("glLog", 3, |v, a| { let (p, i) = (v.arg(a, 1) == Bool(true), int(v, a, 2)); let s = card(v, a, |g| g.log(p, i)).unwrap_or_default(); Ok(v.text(&s)) }, 0),
    ("glFind", 4, |v, a| { let (k, p, s) = (int(v, a, 1), int(v, a, 2), text(v, a, 3)?); Ok(Num(card(v, a, |g| g.find(k, p, &s)).unwrap_or(-1.0))) }, 0),
    ("glNameInput", 4, |v, a| { let (p, i, s) = (int(v, a, 1), int(v, a, 2), text(v, a, 3)?); card(v, a, |g| g.name_input(p, i, &s)); Ok(Undef) }, 0),
    ("glNamed", 4, |v, a| { let p = int(v, a, 1); let mut l = vec![]; let x = v.arg(a, 2); for s in v.list(x)? { l.push(v.to_string(s)?); } let m = if let Num(m) = v.arg(a, 3) { Some(m as u32) } else { None }; let o = card(v, a, |g| g.names(m, p, &l)).unwrap_or_default(); Ok(v.array(o.into_iter().map(|n| Num(n as f64)).collect())) }, 0),
    ("glActive", 4, |v, a| { let (k, p, i) = (int(v, a, 1), int(v, a, 2), int(v, a, 3)); Ok(match card(v, a, |g| g.active(k, p, i)).flatten() { Some((s, n, t)) => { let s = v.text(&s); v.array(vec![s, Num(n as f64), Num(t as f64)]) } None => Null }) }, 0),
    ("glAsk", 6, |v, a| { let (k, q) = (int(v, a, 1), [int(v, a, 2), int(v, a, 3), int(v, a, 4)]); let l = if a.n > 5 { ints(v, a, 5)? } else { vec![] }; let mut o = card(v, a, |g| g.ask(k, q, &l)).unwrap_or_default(); if !matches!(k, 12 | 13) { o.truncate(64); } Ok(v.array(o.into_iter().map(|n| Num(n as f64)).collect())) }, 0),
    ("glReal", 4, |v, a| { let (k, q) = (int(v, a, 1), [int(v, a, 2), int(v, a, 3)]); let o = card(v, a, |g| g.ask_real(k, q)).unwrap_or_default(); Ok(v.array(o.into_iter().map(|n| Num(n as f64)).collect())) }, 0),
    ("glExtensions", 1, |v, a| { let l = card(v, a, |g| g.extensions()).unwrap_or_default(); Ok(strs(v, l)) }, 0),
    ("far", 1, |v, a| { let s = text(v, a, 0)?; Ok(Bool(web(v).far.contains(&s))) }, 0),
    ("letters", 3, |v, a| { let (s, f) = (text(v, a, 0)?, font(&text(v, a, 1)?)); let w = web(v); let mut m = w.metrics.take().unwrap_or_else(|| w.out.metrics(w.sizes.clone())); let (x, (u, d)) = (m.width(&s, &f), m.vertical(&f)); w.metrics = Some(m); Ok(v.array(vec![Num(x as f64), Num(u as f64), Num(d as f64)])) }, 0),
];
fn near(d: &Dom, n: NodeId, by: i32) -> Option<NodeId> { let p = d.nodes[n].parent?; let k = &d.nodes[p].children; let i = k.iter().position(|&c| c == n)? as i32 + by; if i < 0 { None } else { k.get(i as usize).copied() } }
/// `bold italic 14px Georgia, serif`
fn font(s: &str) -> layout::Font {
    let mut f = layout::Font { family: "sans-serif".into(), size10: 100, weight: 400, italic: false, space10: 0 };
    let mut it = s.split_whitespace();
    while let Some(w) = it.next() {
        match w { "italic" | "oblique" => f.italic = true, "bold" | "bolder" => f.weight = 700, "normal" | "small-caps" => {} _ if w.parse::<u16>().is_ok() => f.weight = w.parse().unwrap_or(400), _ => { let size = w.split('/').next().unwrap_or(w); f.size10 = (css::length_px(size, 16.0).unwrap_or(10.0) * 10.0).clamp(10.0, 6000.0) as u32; f.family = it.collect::<Vec<_>>().join(" "); break; } }
    }
    f
}
/// One canvas step: the canvas, what to do, and numbers.
fn draw(v: &mut Vm, a: A) -> R<Val> {
    let n = node(v, a, 0);
    let op = text(v, a, 1)?;
    let q: Vec<f32> = (2..a.n).map(|i| if let Num(x) = v.arg(a, i) { x as f32 } else { 0.0 }).collect();
    let g = |i: usize| q.get(i).copied().unwrap_or(0.0);
    if q.iter().any(|x| !x.is_finite()) { return Ok(Undef); }
    // Steps that take words or pictures first.
    match op.as_str() {
        "ink" => {
            let which = g(0);
            let mut said = None;
            let x = v.arg(a, 3);
            let ink = if let Str(_) = x { let s = v.to_string(x)?; match color::parse(&s) { Some(c) => { said = Some(if c.3 == 255 { format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2) } else { format!("rgba({}, {}, {}, {})", c.0, c.1, c.2, (c.3 as f32 / 255.0 * 1000.0).round() / 1000.0) }); Ink::Flat(c) } None => return Ok(Bool(false)) } } else {
                let l = v.list(x)?;
                let kind = v.to_string(l[0])?;
                if kind == "pattern" { let s = v.to_string(l[1])?; let r = v.to_string(l[2])?; let w = web(v); let pic = if let Some(c) = s.strip_prefix("canvas:") { w.pads.get(&c.parse().unwrap_or(0)).map(|p| p.pic.clone()) } else { w.pictures.get(&s).map(|p| (**p).clone()) }; match pic { Some(p) => Ink::Pattern(std::rc::Rc::new(p), r != "repeat-y" && r != "no-repeat", r != "repeat-x" && r != "no-repeat"), None => return Ok(Bool(false)) } } else {
                    let p: Vec<f32> = v.list(l[1])?.into_iter().map(|x| if let Num(n) = x { n as f32 } else { 0.0 }).collect();
                    let mut stops = vec![];
                    for s in v.list(l[2])? { let e = v.list(s)?; let c = v.to_string(e[1])?; stops.push((if let Num(n) = e[0] { n as f32 } else { 0.0 }, color::parse(&c).unwrap_or(color::Rgba(0, 0, 0, 0)))); }
                    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let p = |i: usize| p.get(i).copied().unwrap_or(0.0);
                    match kind.as_str() { "linear" => Ink::Linear([p(0), p(1), p(2), p(3)], stops), "radial" => Ink::Radial([p(0), p(1), p(2), p(3), p(4), p(5)], stops), _ => Ink::Conic([p(0), p(1), p(2)], stops) }
                }
            };
            if let Some(p) = web(v).pads.get_mut(&n) { if which == 0.0 { p.s.fill = ink } else { p.s.stroke = ink } }
            return Ok(match said { Some(s) => v.text(&s), None => Bool(true) });
        }
        "mode" => { let s = text(v, a, 2)?; if let Some(p) = web(v).pads.get_mut(&n) { p.s.mode = s; } return Ok(Undef); }
        "shadow" => { let s = text(v, a, 2)?; if let (Some(c), Some(p)) = (color::parse(&s), web(v).pads.get_mut(&n)) { p.s.shadow = (c, g(1), g(2), g(3)); } return Ok(Undef); }
        "dash" => { let x = v.arg(a, 2); let l = v.list(x)?; let l: Vec<f32> = l.into_iter().filter_map(|x| if let Num(n) = x { Some(n as f32) } else { None }).collect(); if let Some(p) = web(v).pads.get_mut(&n) { p.s.dash = if l.iter().sum::<f32>() > 0.0 { l } else { vec![] }; p.s.dash_at = g(1); } return Ok(Undef); }
        "image" => {
            let s = text(v, a, 2)?;
            let w = web(v);
            let pic = if let Some(c) = s.strip_prefix("canvas:") { let c: usize = c.parse().unwrap_or(0); if c == n { w.pads.get(&c).map(|p| Arc::new(p.pic.clone())) } else { match w.pads.remove(&c) { Some(src) => { if let Some(p) = w.pads.get_mut(&n) { p.picture(&src.pic, [g(1), g(2), g(3), g(4)], [g(5), g(6), g(7), g(8)]); } w.pads.insert(c, src); return Ok(Undef); } None => None } } } else { w.pictures.get(&s).cloned() };
            if let (Some(pic), Some(p)) = (pic, w.pads.get_mut(&n)) { p.picture(&pic, [g(1), g(2), g(3), g(4)], [g(5), g(6), g(7), g(8)]); }
            return Ok(Undef);
        }
        "text" => { let (s, f) = (text(v, a, 2)?, font(&text(v, a, 3)?)); let w = web(v); if let (Some((mw, mh, base, mask)), Some(p)) = (w.out.letters(&s, &f), w.pads.get_mut(&n)) { p.stamp(&mask, mw, mh, g(2), g(3) - base); } return Ok(Undef); }
        "inside" => { let r = web(v).pads.get(&n).is_some_and(|p| p.inside(g(0), g(1), g(2) == 1.0)); return Ok(Bool(r)); }
        "matrix" => { let m = web(v).pads.get(&n).map_or(crate::canvas::ONE, |p| p.s.m); return Ok(v.array(m.iter().map(|x| Num(*x as f64)).collect())); }
        _ => {}
    }
    let Some(p) = web(v).pads.get_mut(&n) else { return Ok(Undef) };
    let six: M = [g(0), g(1), g(2), g(3), g(4), g(5)];
    match op.as_str() {
        "save" => p.save(), "restore" => p.restore(), "set" => p.s.m = six, "mul" => p.s.m = crate::canvas::mul(p.s.m, six),
        "keep" => p.kept = std::mem::take(&mut p.path), "back" => p.path = std::mem::take(&mut p.kept), "begin" => p.path.clear(), "move" => p.move_to(g(0), g(1)), "line" => p.line_to(g(0), g(1)), "close" => p.close(), "curve" => p.curve((g(0), g(1)), (g(2), g(3)), (g(4), g(5))), "quad" => p.quad((g(0), g(1)), (g(2), g(3))),
        "ellipse" => p.ellipse(g(0), g(1), g(2), g(3), g(4), g(5), g(6), g(7) == 1.0), "arcTo" => p.arc_to((g(0), g(1)), (g(2), g(3)), g(4)), "rect" => p.rect_path(g(0), g(1), g(2), g(3)),
        "fill" => p.fill(g(0) == 1.0), "stroke" => p.stroke(), "clip" => p.clip(g(0) == 1.0), "clear" => p.clear(g(0), g(1), g(2), g(3)),
        "fillRect" => { let s = p.box_shape(g(0), g(1), g(2), g(3)); p.fill_shape(&s, false) }
        "strokeRect" => { let s = p.box_shape(g(0), g(1), g(2), g(3)); p.stroke_shape(&s) }
        "alpha" => p.s.alpha = g(0).clamp(0.0, 1.0), "width" => p.s.width = g(0), "cap" => p.s.cap = g(0) as u8, "join" => p.s.join = g(0) as u8, "miter" => p.s.miter = g(0), "smooth" => p.s.smooth = g(0) == 1.0,
        _ => {}
    }
    Ok(Undef)
}

/// One request from a script, with the web's rules applied: where it may go, and whether the answer may be read.
#[allow(clippy::too_many_arguments)]
fn guarded(out: &dyn Outside, method: &str, u: &str, headers: &str, body: Vec<u8>, mode: i32, signed: bool, page: &str) -> Result<Resp, String> {
    if u.starts_with("file:") && !page.starts_with("file:") || u.starts_with("about:") { return Err("not allowed".into()); }
    if !page.starts_with("file:") && inside(u) && !inside(page) { return Err("this browser doesn't let web pages reach into your own network".into()); }
    let same = same_origin(u, page);
    if !same && mode == 2 { return Err("blocked: that is another site".into()); }
    let simple = matches!(method, "GET" | "HEAD" | "POST") && headers.lines().filter_map(|l| l.split_once(':')).all(|(k, x)| { let k = k.to_ascii_lowercase(); matches!(k.as_str(), "accept" | "accept-language" | "content-language") || (k == "content-type" && ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].iter().any(|t| x.trim().to_ascii_lowercase().starts_with(t))) });
    if !same && !simple {
        if mode != 1 { return Err("blocked: that kind of request needs permission".into()); }
        let names: Vec<String> = headers.lines().filter_map(|l| l.split_once(':')).map(|x| x.0.to_ascii_lowercase()).collect();
        let ask = out.fetch(&Req { method: "OPTIONS".into(), url: u.into(), headers: format!("Origin: {}\r\nAccess-Control-Request-Method: {method}\r\n{}", origin(page), if names.is_empty() { String::new() } else { format!("Access-Control-Request-Headers: {}\r\n", names.join(",")) }), page: page.into(), ..Req::default() })?;
        let get = |n: &str| ask.headers.iter().filter(|h| h.0.eq_ignore_ascii_case(n)).map(|h| h.1.to_ascii_lowercase()).collect::<Vec<_>>().join(",");
        let has = |l: &str, x: &str| l.split(',').any(|y| y.trim() == x || (y.trim() == "*" && !signed && x != "authorization"));
        let ok = ask.status < 300 && cors(&ask, page, signed) && (matches!(method, "GET" | "HEAD" | "POST") || has(&get("access-control-allow-methods"), &method.to_ascii_lowercase())) && names.iter().all(|n| has(&get("access-control-allow-headers"), n) || matches!(n.as_str(), "accept" | "accept-language"));
        if !ok { return Err("blocked: the other site doesn't allow it".into()); }
    }
    let send = !same || !matches!(method, "GET" | "HEAD");
    let r = out.fetch(&Req { method: method.into(), url: u.into(), headers: format!("{headers}{}", if send { format!("Origin: {}\r\n", origin(page)) } else { String::new() }), body, page: page.into(), signed })?;
    if !page.starts_with("file:") && inside(&r.url) && !inside(page) { return Err("blocked".into()); }
    if same_origin(&r.url, page) || u.starts_with("data:") { return Ok(r); }
    if mode == 0 { return Ok(Resp { status: 0, ..Resp::default() }); }
    if mode == 3 { return Ok(r); } // a script or style sheet: used, never handed over as text
    if !cors(&r, page, signed) { return Err("blocked: the other site doesn't let this page read its answer".into()); }
    // Only the harmless headers, and those the other site names, may be seen.
    let shown = r.headers.iter().find(|h| h.0.eq_ignore_ascii_case("access-control-expose-headers")).map(|h| h.1.to_ascii_lowercase()).unwrap_or_default();
    let headers = r.headers.into_iter().filter(|(k, _)| { let k = k.to_ascii_lowercase(); matches!(k.as_str(), "cache-control" | "content-language" | "content-length" | "content-type" | "expires" | "last-modified" | "pragma") || shown.split(',').any(|s| s.trim() == k || (s.trim() == "*" && !signed)) }).collect();
    Ok(Resp { headers, ..r })
}
impl Web {
    fn add_picture(&mut self, k: String, p: Bitmap) { Arc::make_mut(&mut self.sizes).insert(k.clone(), (p.w as f32, p.h as f32)); self.metrics = None; let p = Arc::new(p); if !k.starts_with("bitmap:") { self.out.tell(Tell::Picture(k.clone(), p.clone())); self.stale = true; self.dirty = true; } self.pictures.insert(k, p); }
}

/// Send the window what changed.
fn flush(v: &mut Vm) {
    let w = web(v);
    let had = w.css_dirty;
    w.css();
    if w.dirty {
        w.measure();
        if let (Some(styles), Some(view)) = (w.styles.clone(), w.page.clone()) {
            w.dirty = false;
            w.wanted = true;
            w.out.tell(Tell::Page(Box::new(Shot { dom: w.dom.clone(), css: had.then(|| w.css.clone()), styles, view, for_view: w.view })));
        }
    }
    let live: Vec<NodeId> = w.cards.iter().filter(|c| c.1.drawn).map(|c| *c.0).collect();
    for n in live { if w.attached(n) { show(w, n); } }
    let mut drawn = vec![];
    for (n, p) in &mut w.pads { if p.changed { p.changed = false; drawn.push((*n, Arc::new(p.pic.clone()))); } }
    for (n, p) in drawn { if w.attached(n) { w.wanted = true; w.out.tell(Tell::Canvas(n, p)); } else if let Some(p) = w.pads.get_mut(&n) { p.changed = true; } }
    if let Some((o, s)) = w.saved.take() { w.out.store(&o, &s); }
}

struct Page { vm: Vm, stop: Arc<AtomicU8>, shown: bool, last: Instant, sent: Instant }
impl Page {
    fn run(s: Start, out: Arc<dyn Outside>, tx: Sender<Ask>, rx: Receiver<Ask>, stop: Arc<AtomicU8>) {
        let mut vm = Vm::new();
        vm.stop = stop.clone();
        vm.offset = out.offset();
        vm.zone = out.zone();
        let mut dom = s.dom;
        // Scripts run here, so what is written for browsers without them goes.
        for n in dom.find_tag("noscript") { dom.nodes[n].children.clear(); }
        vm.host = Some(Box::new(Web {
            dom, out, tx, url: s.url, base: s.base, view: s.view, scroll: (0.0, 0.0), dirty: false, css_dirty: true, stale: true, css: String::new(), sheets: s.sheets, extra: HashMap::new(), look: s.look, styles: None, boxes: HashMap::new(), pinned: Default::default(), page: None, size: (0.0, 0.0), cost: 0, paint: 0, asked: Default::default(), queue: Default::default(), sizes: Arc::default(), pictures: HashMap::new(), metrics: None,
            timers: BinaryHeap::new(), dead: Default::default(), frame: false, next: 0, flying: 0, wanted: false, players: HashMap::new(), serial: 0, full: None, pads: HashMap::new(), cards: HashMap::new(), far: Default::default(), hook: Undef, saved: None, modules: HashMap::new(), wants: 0, dark: s.dark,
        }));
        let api = vm.new_obj();
        vm.fns(api, NATIVES);
        let ready = vm.script(concat!(include_str!("events.js"), include_str!("dom.js"), include_str!("media.js"), include_str!("canvas.js"), include_str!("webgl.js"), include_str!("net.js"), include_str!("main.js")), "browser", crate::js::parse::Goal::Script, true).and_then(|f| vm.call(f, Undef, &[Obj(api)]));
        if let Err(e) = ready { let t = vm.describe(e); web(&mut vm).out.tell(Tell::Log("error".into(), format!("browser: {t}"))); return; }
        let now = Instant::now();
        let mut p = Page { vm, stop, shown: true, last: now, sent: now - Duration::from_secs(1) };
        p.hook("start", &[]);
        p.turn(&rx);
    }
    /// Hand something to the page's own code, then let promises settle.
    fn hook(&mut self, what: &str, args: &[Val]) -> Val {
        let mut l = vec![self.vm.text(what)];
        l.extend_from_slice(args);
        let f = web(&mut self.vm).hook;
        let r = self.vm.call(f, Undef, &l);
        let r = match r { Ok(v) => v, Err(e) => { self.fault(e); Undef } };
        self.settle();
        r
    }
    fn settle(&mut self) {
        loop { match self.vm.run_jobs() { Ok(()) => break, Err(e) => { self.fault(e); if self.stop.load(Ordering::SeqCst) == 1 { return; } } } }
        for p in std::mem::take(&mut self.vm.unhandled) {
            if let Kind::Promise(x) = &self.vm.h.o(p).kind { if x.handled { continue; } let e = x.val; let f = web(&mut self.vm).hook; let k = self.vm.text("rejection"); if self.vm.call(f, Undef, &[k, e, Obj(p)]).is_err() {} }
        }
        for (f, held) in std::mem::take(&mut self.vm.finalizers) { let _ = self.vm.call(f, Undef, &[held]); }
        self.vm.tidy();
    }
    fn fault(&mut self, e: Val) {
        let t = self.vm.describe(e);
        if self.stop.load(Ordering::SeqCst) == 2 { self.stop.store(0, Ordering::SeqCst); }
        web(&mut self.vm).out.tell(Tell::Log("error".into(), t));
    }
    fn turn(&mut self, rx: &Receiver<Ask>) {
        let mut held: std::collections::VecDeque<Ask> = Default::default();
        let mut quiet = false;
        loop {
            if self.stop.load(Ordering::SeqCst) == 1 { return self.leave(); }
            // Due timers, oldest first, but never so many that clicks wait.
            let now = Instant::now();
            for _ in 0..50 {
                let w = web(&mut self.vm);
                let due = w.timers.peek().is_some_and(|t| t.0 .0 <= now);
                if !due { break; }
                let Some(std::cmp::Reverse((_, i))) = w.timers.pop() else { break };
                if w.dead.remove(&i) { continue; }
                self.hook("timer", &[Num(i as f64)]);
            }
            let w = web(&mut self.vm);
            // Laying out may take half the time, no more.
            let gap = Duration::from_millis((w.cost.max(w.paint) as u64 * 2).clamp(16, 1500));
            // One frame at a time: the next is only made once the window has shown the last.
            let waiting = w.wanted && self.sent.elapsed() < Duration::from_millis(2000);
            if w.frame && self.shown && !waiting && self.last.elapsed() >= Duration::from_millis((w.paint as u64 * 2).clamp(16, 250)) {
                w.frame = false;
                self.last = Instant::now();
                let t = self.vm.started.elapsed().as_micros() as f64 / 1000.0;
                self.hook("frame", &[Num(t)]);
            }
            let w = web(&mut self.vm);
            let changed = w.dirty || w.css_dirty || w.saved.is_some() || w.pads.values().any(|p| p.changed) || w.cards.values().any(|c| c.drawn);
            if changed && !(w.wanted && self.sent.elapsed() < Duration::from_millis(2000)) && self.sent.elapsed() >= gap { self.sent = Instant::now(); flush(&mut self.vm); }
            let w = web(&mut self.vm);
            if !quiet && w.flying == 0 && !w.dirty && held.is_empty() && w.timers.peek().is_none_or(|t| t.0 .0 > Instant::now() + Duration::from_millis(400)) { quiet = true; w.out.tell(Tell::Ready); }
            let mut wait = Duration::from_millis(500);
            if let Some(t) = w.timers.peek() { wait = wait.min(t.0 .0.saturating_duration_since(Instant::now())); }
            if w.frame && self.shown { wait = wait.min(Duration::from_millis(4)); }
            if w.dirty || w.css_dirty || w.pads.values().any(|p| p.changed) || w.cards.values().any(|c| c.drawn) { wait = wait.min(Duration::from_millis(8)); }
            let first = match held.pop_front() { Some(a) => a, None => match rx.recv_timeout(wait) { Ok(a) => a, Err(RecvTimeoutError::Timeout) => continue, Err(_) => return } };
            held.extend(std::iter::from_fn(|| rx.try_recv().ok()));
            // Only the latest of a run of mouse moves matters.
            if matches!(&first, Ask::Event(e) if e.kind == "move") && held.iter().any(|a| matches!(a, Ask::Event(e) if e.kind == "move")) { continue; }
            if !self.take(first) { return; }
        }
    }
    /// The page is going away: it gets half a second to save what it was doing.
    fn leave(&mut self) {
        self.stop.store(0, Ordering::SeqCst);
        let stop = self.stop.clone();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(500)); stop.store(1, Ordering::SeqCst); });
        self.hook("leave", &[]);
        let w = web(&mut self.vm);
        if let Some((o, s)) = w.saved.take() { w.out.store(&o, &s); }
    }
    fn take(&mut self, a: Ask) -> bool {
        match a {
            Ask::Stop => { self.leave(); return false; }
            Ask::Event(e) => {
                let (k, c) = (self.vm.text(&e.key), self.vm.text(&e.code));
                let val = match &e.value { Some(s) => self.vm.text(s), None => Null };
                let r = self.hook(e.kind, &[Num(e.node as f64), Num(e.x as f64), Num(e.y as f64), k, c, Num(e.button as f64), Num(e.mods as f64), val]);
                if e.id > 0 { flush(&mut self.vm); web(&mut self.vm).out.tell(Tell::Done(e.id, r == Bool(true))); }
            }
            Ask::Reply(i, r) => {
                let w = web(&mut self.vm);
                w.flying = w.flying.saturating_sub(1);
                match r {
                    Ok(r) => { let hs: Vec<String> = r.headers.iter().flat_map(|h| [h.0.clone(), h.1.clone()]).collect(); let hs = strs(&mut self.vm, hs); let u = self.vm.text(&r.url); let b = self.vm.bytes_array(r.body); self.hook("reply", &[Num(i as f64), Num(r.status as f64), u, hs, b]); }
                    Err(e) => { let t = self.vm.text(&e); self.hook("reply", &[Num(i as f64), Num(-1.0), t]); }
                }
            }
            Ask::Picture(src, p, far) => { if far { web(&mut self.vm).far.insert(src.clone()); } let ok = p.as_ref().map(|p| (p.w, p.h)); if let Some(p) = p { web(&mut self.vm).add_picture(src.clone(), p); } let s = self.vm.text(&src); let ok = match ok { Some((x, y)) => self.vm.array(vec![Num(x as f64), Num(y as f64)]), None => Null }; self.hook("picture", &[s, ok]); }
            Ask::Painted(ms) => { let w = web(&mut self.vm); w.wanted = false; w.paint = (w.paint + ms) / 2; self.hook("painted", &[]); }
            Ask::Size(x, y) => { let w = web(&mut self.vm); w.view = Viewport { width: x, height: y }; w.stale = true; w.dirty = true; w.metrics = None; w.wanted = false; self.hook("resize", &[]); }
            Ask::Fonts => { let w = web(&mut self.vm); w.metrics = None; w.stale = true; w.dirty = true; self.hook("resize", &[]); }
            Ask::Scrolled(x, y) => { web(&mut self.vm).scroll = (x, y); self.hook("scroll", &[]); }
            Ask::Media(n, i, what, x) => { if web(&mut self.vm).players.get(&n).is_some_and(|p| p.0 == i) { self.hook("film", &[Num(n as f64), Num(what as f64), Num(x)]); } }
            Ask::Shown(b) => { self.shown = b; for p in web(&mut self.vm).players.values_mut() { p.1.call("seen", b as i32 as f64, 0.0, 0.0); } self.hook("shown", &[Bool(b)]); }
            Ask::Hash(u) => { let w = web(&mut self.vm); w.url = u; self.hook("hash", &[]); }
        }
        true
    }
}

/// Unguessable bytes, from the system's own source of them.
fn noise(n: usize) -> Vec<u8> {
    use std::hash::{BuildHasher, Hasher};
    // The standard library seeds each of these from the system's generator; the hash hides the seed.
    let mut out = Vec::with_capacity(n + 32);
    let mut i = 0u64;
    while out.len() < n {
        let mut block = vec![];
        for _ in 0..4 { let mut h = std::collections::hash_map::RandomState::new().build_hasher(); h.write_u64(i); block.extend(h.finish().to_le_bytes()); i += 1; }
        out.extend(sha256(&block));
    }
    out.truncate(n);
    out
}
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 { m.push(0); }
    m.extend(((data.len() as u64) * 8).to_be_bytes());
    for c in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([c[i * 4], c[i * 4 + 1], c[i * 4 + 2], c[i * 4 + 3]]); }
        for i in 16..64 { let a = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3); let b = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10); w[i] = w[i - 16].wrapping_add(a).wrapping_add(w[i - 7]).wrapping_add(b); }
        let mut s = h;
        for i in 0..64 {
            let e1 = s[4].rotate_right(6) ^ s[4].rotate_right(11) ^ s[4].rotate_right(25);
            let t1 = s[7].wrapping_add(e1).wrapping_add((s[4] & s[5]) ^ (!s[4] & s[6])).wrapping_add(K[i]).wrapping_add(w[i]);
            let e0 = s[0].rotate_right(2) ^ s[0].rotate_right(13) ^ s[0].rotate_right(22);
            let t2 = e0.wrapping_add((s[0] & s[1]) ^ (s[0] & s[2]) ^ (s[1] & s[2]));
            s = [t1.wrapping_add(t2), s[0], s[1], s[2], s[3].wrapping_add(t1), s[4], s[5], s[6]];
        }
        for i in 0..8 { h[i] = h[i].wrapping_add(s[i]); }
    }
    let mut out = [0; 32];
    for (i, x) in h.iter().enumerate() { out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes()); }
    out
}
/// Pixels as a PNG, stored without squeezing.
pub fn png(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let crc = |d: &[u8]| !d.iter().fold(!0u32, |mut c, b| { c ^= *b as u32; for _ in 0..8 { c = if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }; } c });
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |k: &[u8; 4], d: &[u8]| { out.extend((d.len() as u32).to_be_bytes()); let mut x = k.to_vec(); x.extend_from_slice(d); out.extend_from_slice(&x); out.extend(crc(&x).to_be_bytes()); };
    let mut head = (w as u32).to_be_bytes().to_vec();
    head.extend((h as u32).to_be_bytes());
    head.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &head);
    let mut raw = Vec::with_capacity(h * (w * 4 + 1));
    for r in rgba.chunks(w.max(1) * 4) { raw.push(0); raw.extend_from_slice(r); }
    let mut z = vec![0x78, 1];
    let mut it = raw.chunks(65535).peekable();
    while let Some(c) = it.next() { z.push(it.peek().is_none() as u8); z.extend((c.len() as u16).to_le_bytes()); z.extend((!(c.len() as u16)).to_le_bytes()); z.extend_from_slice(c); }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), x| { let a = (a + *x as u32) % 65521; (a, (b + a) % 65521) });
    z.extend((b << 16 | a).to_be_bytes());
    chunk(b"IDAT", &z);
    chunk(b"IEND", b"");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn network_rules() {
        for u in ["http://127.0.0.1/", "http://192.168.1.1/x", "https://home.pw.vpn/", "http://100.64.0.5:8390/", "http://localhost:8090", "http://[::1]/", "http://2130706433/", "http://router/", "http://10.0.0.1"] { assert!(inside(u), "{u}"); }
        for u in ["https://printedwicked.com/", "https://8.8.8.8/", "https://a.b.co/x", "https://100.200.0.1/"] { assert!(!inside(u), "{u}"); }
        let r = |h: &[(&str, &str)]| Resp { headers: h.iter().map(|x| (x.0.into(), x.1.into())).collect(), ..Resp::default() };
        assert!(cors(&r(&[("Access-Control-Allow-Origin", "*")]), "https://a.com/x", false));
        assert!(!cors(&r(&[("Access-Control-Allow-Origin", "*")]), "https://a.com/x", true));
        assert!(!cors(&r(&[]), "https://a.com/x", false));
        assert!(!cors(&r(&[("Access-Control-Allow-Origin", "https://b.com")]), "https://a.com/x", false));
        assert!(same_origin("https://a.com/x", "https://a.com/y") && !same_origin("http://a.com/", "https://a.com/") && !same_origin("https://a.com:8443/", "https://a.com/"));
    }
    #[test]
    fn hashes() {
        assert_eq!(sha256(b"abc")[..4], [0xba, 0x78, 0x16, 0xbf]);
        assert_eq!(sha256(b"")[..4], [0xe3, 0xb0, 0xc4, 0x42]);
        assert!(noise(40) != noise(40) && noise(40).len() == 40);
    }
    struct Plain(std::sync::Mutex<Sender<Tell>>);
    struct Even;
    impl Metrics for Even {
        fn width(&mut self, t: &str, _: &layout::Font) -> f32 { t.len() as f32 * 8.0 }
        fn vertical(&mut self, _: &layout::Font) -> (f32, f32) { (12.0, 4.0) }
        fn image(&self, _: &str) -> Option<(f32, f32)> { None }
    }
    impl Outside for Plain {
        fn metrics(&self, _: Arc<HashMap<String, (f32, f32)>>) -> Box<dyn Metrics> { Box::new(Even) }
        fn fetch(&self, r: &Req) -> Result<Resp, String> { if r.url.ends_with("/data") { Ok(Resp { url: r.url.clone(), status: 200, headers: vec![], body: b"{\"n\":7}".to_vec() }) } else { Err("no such place".into()) } }
        fn picture(&self, _: &[u8]) -> Option<Bitmap> { None }
        fn tell(&self, t: Tell) { let _ = self.0.lock().unwrap().send(t); }
    }
    /// What the page logs, until it says `end` or an event is done.
    fn logs(rx: &Receiver<Tell>) -> String {
        let mut l = vec![];
        while let Ok(t) = rx.recv_timeout(Duration::from_secs(10)) { match t { Tell::Log(_, t) if t == "end" => break, Tell::Log(_, t) => l.push(t), Tell::Done(..) => break, _ => {} } }
        l.join("|")
    }
    #[test]
    fn a_page_runs() {
        let page = "<title>T</title><div id=d><b>x</b></div><button id=b>go</button><button id=stuck>s</button><script>const $=i=>document.getElementById(i),say=console.log;$('d').innerHTML='<i class=k>1</i><i>2</i>';say(document.querySelectorAll('i').length,$('d').firstChild.className);$('b').onclick=e=>say('hit',e.isTrusted);$('stuck').onclick=()=>{for(;;);};$('d').append('!');say($('d').textContent);fetch('/data').then(r=>r.json()).then(j=>say(j.n)).then(()=>fetch('http://192.168.1.1/')).catch(e=>say('kept out')).then(()=>say('end'))</script>";
        let dom = html::parse_document(page);
        let id = |s: &str| (0..dom.nodes.len()).find(|&n| dom.attr(n, "id") == Some(s)).unwrap();
        let (b, stuck) = (id("b"), id("stuck"));
        let (tx, rx) = channel();
        let u = "https://a.com/".to_string();
        let h = start(Start { url: u.clone(), base: u, dom, sheets: HashMap::new(), look: String::new(), view: Viewport { width: 800.0, height: 600.0 }, dark: false }, Arc::new(Plain(std::sync::Mutex::new(tx)))).unwrap();
        assert_eq!(logs(&rx), "2 k|12!|7|kept out");
        let click = |id, node| h.ask(Ask::Event(Ev { id, kind: "click", node, ..Ev::default() }));
        click(1, b);
        assert_eq!(logs(&rx), "hit true");
        // A script that never ends can be stopped, and the page goes on.
        click(2, stuck);
        std::thread::sleep(Duration::from_millis(200));
        h.interrupt();
        logs(&rx);
        click(3, b);
        assert_eq!(logs(&rx), "hit true");
    }
}
