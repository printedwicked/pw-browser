//! Whole sites: mapping one by following its links, finding the videos on a page, and folding chosen pages into a ZIM.

use crate::dom::Dom;
use crate::zim::Zim;
use crate::{html, url};
use std::collections::{HashSet, VecDeque};
use std::path::Path;

pub struct Got {
    /// Where it was found, after redirects.
    pub url: String,
    pub kind: String,
    pub status: u32,
    /// Pages arrive as UTF-8.
    pub body: Vec<u8>,
}

pub type Fetch<'a> = &'a (dyn Fn(&str) -> Option<Got> + Sync);

pub(crate) fn host(u: &str) -> String {
    url::split(u).map_or(String::new(), |x| x.1.rsplit('@').next().unwrap_or("").trim_start_matches("www.").to_ascii_lowercase())
}

fn bare(u: &str) -> &str {
    url::split(u).map_or("", |x| x.2).split(['?', '#']).next().unwrap_or("")
}

pub(crate) fn is_file(u: &str) -> bool {
    let p = bare(u).to_ascii_lowercase();
    let ext = p.rsplit('/').next().unwrap_or("").rsplit_once('.').map_or("", |x| x.1);
    ["jpg", "jpeg", "png", "gif", "webp", "avif", "svg", "ico", "css", "js", "json", "xml", "rss", "zip", "gz", "7z", "rar", "exe", "msi", "dmg", "apk", "iso", "mp4", "webm", "mov", "m4v", "mkv", "mp3", "wav", "ogg", "m4a", "m3u8", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "woff", "woff2", "ttf", "stl", "step"].contains(&ext)
}

/// The folder `up` layers above the page's own folder; `None` is the whole site.
pub fn root(start: &str, up: Option<usize>) -> String {
    let p = bare(start);
    let mut parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    if !p.ends_with('/') {
        parts.pop();
    }
    let keep = up.map_or(0, |u| parts.len().saturating_sub(u));
    let mut r = String::from("/");
    for s in &parts[..keep] {
        r.push_str(s);
        r.push('/');
    }
    r
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub url: String,
    pub title: String,
    pub layer: usize,
}

/// Paths a site asks robots to stay out of.
pub(crate) fn closed(robots: &str) -> Vec<String> {
    let (mut on, mut naming, mut out) = (false, false, vec![]);
    for l in robots.lines() {
        let Some((k, v)) = l.split('#').next().unwrap_or("").split_once(':') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "user-agent" => {
                on = (naming && on) || v == "*";
                naming = true;
            }
            "disallow" => {
                naming = false;
                if on && !v.is_empty() {
                    out.push(v.split('*').next().unwrap_or("").trim_end_matches('$').to_string());
                }
            }
            _ => naming = false,
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

pub struct Reach {
    pub up: Option<usize>,
    /// How many clicks deep to follow links; `None` has no limit.
    pub down: Option<usize>,
    pub most: usize,
    /// Leave out what robots.txt closes. Off for the owner's own sites.
    pub polite: bool,
}

/// Follow links from a page, layer by layer, telling `found` about each page as it turns up. `found` returns false to stop.
pub fn map(start: &str, reach: &Reach, get: Fetch, found: &mut dyn FnMut(Found) -> bool) {
    let start = url::without_fragment(start).to_string();
    let Some((scheme, name, _)) = url::split(&start) else { return };
    let (home, top, base) = (host(&start), root(&start, reach.up), format!("{scheme}://{name}"));
    let shut = if reach.polite { get(&format!("{base}/robots.txt")).filter(|r| r.status == 200).map_or(vec![], |r| closed(&String::from_utf8_lossy(&r.body))) } else { vec![] };
    let inside = |u: &str| {
        let p = url::split(u).map_or("", |x| x.2);
        let p = if p.is_empty() { "/" } else { p };
        u.starts_with("http") && host(u) == home && p.starts_with(&top) && !is_file(u) && !shut.iter().any(|s| p.starts_with(s))
    };
    let mut seen: HashSet<String> = HashSet::new();
    let key = |u: &str| format!("{}{}", host(u), url::split(u).map_or("", |x| x.2).trim_end_matches('/'));
    let mut line: VecDeque<(String, usize)> = VecDeque::new();
    let first = if up_from(&start, &top) { vec![format!("{base}{top}"), start.clone()] } else { vec![start.clone()] };
    for f in first {
        if seen.insert(key(&f)) {
            line.push_back((f, 0));
        }
    }
    // A site that publishes its own list saves a lot of walking.
    if reach.down != Some(0) {
        for u in listed(&base, get).into_iter().filter(|u| inside(u)) {
            if seen.len() < reach.most && seen.insert(key(&u)) {
                line.push_back((u, 1));
            }
        }
    }
    let mut count = 0;
    while !line.is_empty() && count < reach.most {
        let batch: Vec<(String, usize)> = line.drain(..line.len().min(4)).collect();
        let pages: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = batch.iter().map(|(u, _)| s.spawn(move || get(u))).collect();
            jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
        });
        for ((u, layer), got) in batch.into_iter().zip(pages) {
            let Some(g) = got.filter(|g| g.status < 400 && g.kind.contains("html")) else { continue };
            if host(&g.url) != home || count >= reach.most {
                continue;
            }
            let dom = html::parse_document(&String::from_utf8_lossy(&g.body));
            let title = dom.find_tag("title").first().map(|&t| dom.text_content(t).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
            count += 1;
            if !found(Found { url: u.clone(), title, layer }) {
                return;
            }
            if reach.down.map_or(false, |d| layer >= d) {
                continue;
            }
            let base = dom.find_tag("base").first().and_then(|&b| dom.attr(b, "href")).map_or(g.url.clone(), |h| url::join(&g.url, h));
            for n in dom.find_tag("a") {
                let Some(h) = dom.attr(n, "href") else { continue };
                let to = url::without_fragment(&url::join(&base, h)).to_string();
                if inside(&to) && seen.len() < reach.most * 4 && seen.insert(key(&to)) {
                    line.push_back((to, layer + 1));
                }
            }
        }
    }
}

fn up_from(start: &str, top: &str) -> bool {
    root(start, Some(0)) != top
}

/// Pages named in sitemap.xml, one level of nesting deep.
fn listed(base: &str, get: Fetch) -> Vec<String> {
    let read = |u: &str| get(u).filter(|r| r.status == 200 && !r.kind.contains("html")).map_or(String::new(), |r| String::from_utf8_lossy(&r.body).into_owned());
    let locs = |t: &str| t.split("<loc>").skip(1).filter_map(|p| p.split("</loc>").next()).map(|u| u.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>").replace("&amp;", "&")).collect::<Vec<_>>();
    let mut out = vec![];
    for u in locs(&read(&format!("{base}/sitemap.xml"))) {
        if bare(&u).ends_with(".xml") {
            if out.len() < 5000 && host(&u) == host(base) {
                out.extend(locs(&read(&u)));
            }
        } else {
            out.push(u);
        }
    }
    out
}

// ---- videos

const FILMS: [&str; 6] = [".mp4", ".webm", ".mov", ".m4v", ".mkv", ".m3u8"];

/// Every video file a page names: in its tags, its links, or anywhere in its scripts and data.
pub fn videos(page: &str, base: &str) -> Vec<String> {
    let text = page.replace("\\/", "/").replace("\\u0026", "&").replace("&amp;", "&").replace("\\u002F", "/");
    let low = text.to_ascii_lowercase();
    let edge = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '\\' | '`' | ',' | ';' | '|');
    let mut spots: Vec<usize> = FILMS.iter().flat_map(|f| low.match_indices(f).map(|m| (m.0, f.len())).filter(|(i, n)| !low[i + n..].starts_with(|c: char| c.is_ascii_alphanumeric())).map(|x| x.0)).collect();
    spots.sort();
    let mut out: Vec<String> = vec![];
    let mut seen = HashSet::new();
    for i in spots {
        let from = text[..i].rfind(edge).map_or(0, |p| p + text[p..].chars().next().map_or(1, char::len_utf8));
        let to = text[i..].find(edge).map_or(text.len(), |p| i + p);
        let mut raw = text[from..to].trim_start_matches("url=");
        // An unquoted attribute: src=clip.mp4
        if let Some(e) = raw.find('=').filter(|e| !raw[..*e].contains(['/', '?', '.'])) {
            raw = &raw[e + 1..];
        }
        if raw.len() > 2000 || raw.contains('{') || raw.contains('$') || raw.starts_with("blob:") || raw.starts_with('.') && !raw.starts_with("./") && !raw.starts_with("../") {
            continue;
        }
        let u = url::join(base, raw);
        if u.starts_with("http") && seen.insert(u.split(['?', '#']).next().unwrap_or("").to_string()) {
            out.push(u);
        }
    }
    out
}

pub enum Playlist {
    /// Go here instead: the best picture on offer.
    Best(String),
    /// These pieces, in order, make one file with this ending.
    Pieces(Vec<String>, &'static str),
    /// Can't be joined by simple copying, or is locked.
    No(&'static str),
}

pub const LOCKED: &str = "That video is copy-protected, so I left it alone.";

pub fn playlist(text: &str, base: &str) -> Playlist {
    let attr = |l: &str, k: &str| l.split([',', ':']).find_map(|p| p.trim().strip_prefix(k).and_then(|v| v.strip_prefix('=')).map(|v| v.trim_matches('"').to_string()));
    if text.lines().any(|l| (l.starts_with("#EXT-X-KEY") || l.starts_with("#EXT-X-SESSION-KEY")) && attr(l, "METHOD").as_deref() != Some("NONE")) {
        return Playlist::No(LOCKED);
    }
    if text.contains("#EXT-X-STREAM-INF") {
        if text.lines().any(|l| l.starts_with("#EXT-X-MEDIA") && l.contains("TYPE=AUDIO") && l.contains("URI=")) {
            return Playlist::No("Its sound and picture come separately.");
        }
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let best = lines.iter().enumerate().filter(|(_, l)| l.starts_with("#EXT-X-STREAM-INF")).filter_map(|(i, l)| Some((attr(l, "BANDWIDTH")?.parse::<u64>().ok()?, lines[i + 1..].iter().find(|x| !x.is_empty() && !x.starts_with('#'))?))).max_by_key(|x| x.0);
        return best.map_or(Playlist::No("Its playlist is empty."), |b| Playlist::Best(url::join(base, b.1)));
    }
    if text.contains("#EXT-X-BYTERANGE") {
        return Playlist::No("It's cut up in a way that can't be simply joined.");
    }
    let mut pieces: Vec<String> = vec![];
    let mut end = "ts";
    for l in text.lines().map(str::trim) {
        if l.starts_with("#EXT-X-MAP") {
            if let Some(i) = l.split("URI=\"").nth(1).and_then(|x| x.split('"').next()) {
                pieces.push(url::join(base, i));
                end = "mp4";
            }
        } else if !l.is_empty() && !l.starts_with('#') {
            pieces.push(url::join(base, l));
        }
    }
    if pieces.is_empty() {
        Playlist::No("Its playlist is empty.")
    } else {
        Playlist::Pieces(pieces, end)
    }
}

// ---- folding pages into a ZIM

/// Where an address lives inside the ZIM.
fn place(u: &str) -> String {
    let (_, h, p) = url::split(url::without_fragment(u)).unwrap_or(("", "", ""));
    format!("{}{}", h.to_ascii_lowercase(), if p.is_empty() { "/" } else { p })
}

/// The link from one place to another, relative, so it works wherever a reader mounts the file.
fn between(from: &str, to: &str) -> String {
    let safe: String = to.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    "../".repeat(from.matches('/').count()) + &safe
}

struct Fold<'a> {
    pages: HashSet<String>,
    films: bool,
    line: VecDeque<String>,
    asked: HashSet<String>,
    /// The page or sheet being rewritten: its place, and what its links are relative to.
    at: String,
    base: String,
    get: Fetch<'a>,
}

impl Fold<'_> {
    fn asset(&mut self, raw: &str) -> String {
        let raw = raw.trim();
        if raw.is_empty() || raw.starts_with("data:") || raw.starts_with('#') {
            return raw.into();
        }
        let u = url::without_fragment(&url::join(&self.base, raw)).to_string();
        if !u.starts_with("http") {
            return raw.into();
        }
        let to = between(&self.at, &place(&u));
        if self.asked.insert(u.clone()) {
            self.line.push_back(u);
        }
        to
    }

    fn link(&mut self, raw: &str) -> String {
        if raw.trim().starts_with('#') {
            return raw.into();
        }
        let u = url::join(&self.base, raw);
        let to = place(&u);
        if u.starts_with("http") && self.pages.contains(&to) {
            return between(&self.at, &to) + u.split_once('#').map_or("", |_| &u[url::without_fragment(&u).len()..]);
        }
        u
    }

    fn css(&mut self, css: &str) -> String {
        let (mut out, mut rest) = (String::with_capacity(css.len()), css);
        loop {
            let (a, b) = (rest.find("url("), rest.find("@import"));
            let Some(i) = a.into_iter().chain(b).min() else { break };
            if Some(i) == a {
                let end = rest[i..].find(')').map_or(rest.len(), |e| i + e);
                let raw = rest[i + 4..end].trim().trim_matches(['"', '\'']).to_string();
                out.push_str(&rest[..i]);
                out.push_str(&format!("url(\"{}\"", self.asset(&raw)));
                rest = &rest[end..];
            } else {
                let after = &rest[i + 7..];
                let q = after.trim_start();
                let lead = after.len() - q.len();
                out.push_str(&rest[..i + 7 + lead]);
                rest = q;
                if let Some(mark) = q.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    if let Some(e) = q[1..].find(mark) {
                        out.push_str(&format!("\"{}\"", self.asset(&q[1..1 + e])));
                        rest = &q[e + 2..];
                    }
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// The page with every link and picture pointed inside the ZIM, and its scripts left out.
    fn page(&mut self, src: &str) -> String {
        let mut out = String::from("<!doctype html><meta charset=\"utf-8\">");
        let mut rest = src;
        while let Some(i) = rest.find('<') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            if rest.starts_with("<!--") {
                rest = rest.find("-->").map_or("", |e| &rest[e + 3..]);
                continue;
            }
            if rest.starts_with("<!") {
                rest = rest.find('>').map_or("", |e| &rest[e + 1..]);
                continue;
            }
            if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') {
                out.push('<');
                rest = &rest[1..];
                continue;
            }
            let Some(end) = tag_end(rest) else {
                rest = "";
                break;
            };
            let tag = &rest[..end];
            rest = &rest[end..];
            if tag.starts_with("</") {
                out.push_str(tag);
                continue;
            }
            let (name, attrs) = taken_apart(tag);
            let skip_to = |rest: &str, name: &str| {
                let low = rest.to_ascii_lowercase();
                low.find(&format!("</{name}")).map_or((rest.len(), rest.len()), |i| (i, rest[i..].find('>').map_or(rest.len(), |e| i + e + 1)))
            };
            match name.as_str() {
                "script" => {
                    let (_, e) = skip_to(rest, "script");
                    rest = &rest[e..];
                    continue;
                }
                "base" => continue,
                "meta" if attrs.iter().any(|(k, v)| k == "charset" || k == "http-equiv" && !v.eq_ignore_ascii_case("content-language")) => continue,
                "link" => {
                    let rel = attrs.iter().find(|a| a.0 == "rel").map_or(String::new(), |a| a.1.to_ascii_lowercase());
                    if !rel.contains("stylesheet") && !rel.contains("icon") {
                        continue;
                    }
                }
                _ => {}
            }
            out.push('<');
            out.push_str(&name);
            let lazy = attrs.iter().find(|a| matches!(a.0.as_str(), "data-src" | "data-lazy-src" | "data-original")).map(|a| a.1.clone());
            let widest = attrs.iter().find(|a| matches!(a.0.as_str(), "srcset" | "data-srcset")).and_then(|a| {
                a.1.split(", ").filter_map(|c| {
                    let mut p = c.trim().split_whitespace();
                    Some((p.next()?.trim_end_matches(',').to_string(), p.next().and_then(|w| w.trim_end_matches(['w', 'x', ',']).parse::<f32>().ok()).unwrap_or(1.0)))
                }).max_by(|a, b| a.1.total_cmp(&b.1)).map(|c| c.0)
            });
            let mut had_src = false;
            for (k, v) in &attrs {
                let film = matches!(name.as_str(), "video" | "audio" | "track") || name == "source" && k == "src";
                let new = match (name.as_str(), k.as_str()) {
                    _ if k.starts_with("on") || matches!(k.as_str(), "srcset" | "data-srcset" | "integrity" | "crossorigin" | "nonce" | "loading" | "sizes") => continue,
                    ("a" | "area", "href") => self.link(v),
                    ("link", "href") => self.asset(v),
                    (_, "poster") | ("body" | "table" | "td", "background") => self.asset(v),
                    ("img" | "input" | "embed", "src") => {
                        had_src = true;
                        let real = if v.is_empty() || v.starts_with("data:") { lazy.clone().or_else(|| widest.clone()).unwrap_or(v.clone()) } else { v.clone() };
                        self.asset(&real)
                    }
                    (_, "src") if film => if self.films { self.asset(v) } else { url::join(&self.base, v) },
                    (_, "src" | "action") => url::join(&self.base, v),
                    (_, "style") => self.css(v),
                    _ => v.clone(),
                };
                out.push_str(&format!(" {k}=\"{}\"", new.replace('"', "&quot;")));
            }
            if name == "img" && !had_src {
                if let Some(s) = lazy.or(widest.clone()) {
                    out.push_str(&format!(" src=\"{}\"", self.asset(&s)));
                }
            } else if name == "source" && widest.is_some() {
                // A <picture>'s choices: keep one of each.
                out.push_str(&format!(" srcset=\"{}\"", self.asset(&widest.unwrap_or_default())));
            }
            out.push('>');
            if name == "style" {
                let (i, e) = skip_to(rest, "style");
                let css = self.css(&rest[..i]);
                out.push_str(&css);
                out.push_str("</style>");
                rest = &rest[e..];
            }
        }
        out.push_str(rest);
        out
    }
}

/// Just past the `>` that closes this tag, minding quotes.
fn tag_end(s: &str) -> Option<usize> {
    let mut q = None;
    for (i, c) in s.char_indices().skip(1) {
        match (q, c) {
            (Some(x), c) if x == c => q = None,
            (None, '"' | '\'') if s[..i].trim_end().ends_with('=') => q = Some(c),
            (None, '>') => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// A tag's name and attributes, read by the real parser.
fn taken_apart(tag: &str) -> (String, Vec<(String, String)>) {
    let d = html::parse(tag);
    let n = d.nodes[Dom::ROOT].children.first().copied();
    match n.map(|n| &d.nodes[n].data) {
        Some(crate::dom::NodeData::Element { tag, attrs }) => (tag.clone(), attrs.clone()),
        _ => (tag[1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase(), vec![]),
    }
}

pub struct Made {
    pub pages: usize,
    pub files: usize,
    pub missed: usize,
    pub bytes: u64,
}

/// Fetch these pages with everything they show and write one ZIM. `tell` hears (done, known so far) and returns false to stop.
pub fn fold(pages: &[Found], films: bool, day: &str, icon: Vec<u8>, out: &Path, get: Fetch, tell: &mut dyn FnMut(usize, usize) -> bool) -> Result<Made, String> {
    let io = |e: std::io::Error| format!("Couldn't write the file: {e}");
    let first = pages.first().ok_or("There are no pages to save.")?;
    let part = out.with_extension("zim.part");
    let mut z = Zim::create(&part).map_err(io)?;
    let mut f = Fold { pages: pages.iter().map(|p| place(&p.url)).collect(), films, line: VecDeque::new(), asked: HashSet::new(), at: String::new(), base: String::new(), get };
    let mut made = Made { pages: 0, files: 0, missed: 0, bytes: 0 };
    let mut main = None;
    let stopped = |part: &Path| {
        let _ = std::fs::remove_file(part);
        Err("Stopped.".to_string())
    };
    for p in pages {
        if !tell(made.pages + made.missed, pages.len() + f.line.len()) {
            drop(z);
            return stopped(&part);
        }
        let Some(g) = (f.get)(&p.url).filter(|g| g.status < 400 && g.kind.contains("html")) else {
            made.missed += 1;
            continue;
        };
        f.at = place(&p.url);
        let src = String::from_utf8_lossy(&g.body).into_owned();
        let d = html::parse(&src);
        f.base = d.find_tag("base").first().and_then(|&b| d.attr(b, "href")).map_or(g.url.clone(), |h| url::join(&g.url, h));
        let title = d.find_tag("title").first().map(|&t| d.text_content(t).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).unwrap_or_else(|| p.url.clone());
        let page = f.page(&src);
        z.add(&f.at, &title, "text/html", page.into_bytes()).map_err(io)?;
        main.get_or_insert((f.at.clone(), title));
        made.pages += 1;
    }
    let Some((main, title)) = main else {
        drop(z);
        let _ = std::fs::remove_file(&part);
        return Err("None of those pages would load.".into());
    };
    while !f.line.is_empty() {
        if !tell(made.pages + made.files + made.missed, made.pages + made.files + made.missed + f.line.len()) {
            drop(z);
            return stopped(&part);
        }
        let n = f.line.len().min(6);
        let batch: Vec<String> = f.line.drain(..n).collect();
        let got: Vec<_> = std::thread::scope(|s| {
            let jobs: Vec<_> = batch.iter().map(|u| s.spawn(move || get(u))).collect();
            jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
        });
        for (u, g) in batch.into_iter().zip(got) {
            let at = place(&u);
            let Some(g) = g.filter(|g| g.status < 400) else {
                made.missed += 1;
                continue;
            };
            if z.has(&at) {
                continue;
            }
            let mime = g.kind.split(';').next().unwrap_or("").trim().to_string();
            let mime = if mime.contains('/') { mime } else { "application/octet-stream".into() };
            let body = if mime == "text/css" {
                (f.at, f.base) = (at.clone(), g.url.clone());
                f.css(&String::from_utf8_lossy(&g.body)).into_bytes()
            } else {
                g.body
            };
            z.add(&at, "", &mime, body).map_err(io)?;
            made.files += 1;
        }
    }
    let site = host(&first.url);
    made.bytes = z.finish(&main, &title, &format!("{} pages of {site}, saved {day}", made.pages), &site, day, icon).map_err(io)?;
    std::fs::rename(&part, out).map_err(io)?;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web(u: &str) -> Option<Got> {
        let (kind, body) = match u.trim_start_matches("https://a.com") {
            "/robots.txt" => ("text/plain", "User-agent: x\nDisallow: /\nUser-agent: *\nDisallow: /private\n"),
            "/" | "" => ("text/html", "<title>Home</title><a href=/shop/>s</a><a href=/private/x>p</a>"),
            "/shop/" => ("text/html", "<title>Shop</title><link rel=stylesheet href='/s.css?v=1'><script>1</script><a href='knives/?a=1#top'>k</a><a href='https://b.com/'>b</a><img src=data:x data-src=/i/a%20b.png onclick=x()><p style=\"background:url('/i/bg.png')\">é</p>"),
            "/shop/knives/?a=1" => ("text/html", "<title>Knives</title><a href='../'>up</a><a href='deep/er'>d</a>"),
            "/shop/knives/deep/er" => ("text/html", "<title>Deep</title>"),
            "/s.css?v=1" => ("text/css", "@import 'more.css'; b{background:url(i/bg.png)}"),
            "/more.css" => ("text/css", "i{}"),
            "/i/a%20b.png" | "/i/bg.png" => ("image/png", "PNG"),
            _ => return None,
        };
        Some(Got { url: u.into(), kind: kind.into(), status: 200, body: body.as_bytes().to_vec() })
    }

    fn walk(start: &str, up: Option<usize>, down: Option<usize>, polite: bool) -> Vec<String> {
        let mut v = vec![];
        map(start, &Reach { up, down, most: 50, polite }, &web, &mut |f| {
            v.push(f.url.trim_start_matches("https://a.com").to_string());
            true
        });
        v
    }

    #[test]
    fn layers_up_and_down() {
        assert_eq!((root("https://a.com/x/y/z.html", Some(0)), root("https://a.com/x/y/z.html", Some(1)), root("https://a.com/x/", None)), ("/x/y/".into(), "/x/".into(), "/".into()));
        assert_eq!(walk("https://a.com/shop/", Some(0), Some(0), true), ["/shop/"]);
        assert_eq!(walk("https://a.com/shop/", Some(0), Some(1), true), ["/shop/", "/shop/knives/?a=1"]);
        assert_eq!(walk("https://a.com/shop/", Some(1), None, true), ["/", "/shop/", "/shop/knives/?a=1", "/shop/knives/deep/er"]);
    }

    #[test]
    fn finds_videos_anywhere() {
        let v = videos(r#"<video src="/v/a.mp4?x=1&amp;y=2"></video><script>{"u":"https:\/\/c.com\/b.m3u8","w":".mp4"}</script><a href=c.WEBM>x</a><p>.mp4s</p> /v/a.mp4"#, "https://a.com/p/");
        assert_eq!(v, ["https://a.com/v/a.mp4?x=1&y=2", "https://c.com/b.m3u8", "https://a.com/p/c.WEBM"]);
    }

    #[test]
    fn playlists() {
        assert!(matches!(playlist("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=5\nlo.m3u8\n#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=90,CODECS=\"a,b\"\nhi.m3u8", "https://a.com/v/m.m3u8"), Playlist::Best(u) if u == "https://a.com/v/hi.m3u8"));
        assert!(matches!(playlist("#EXTM3U\n#EXT-X-MAP:URI=\"i.mp4\"\n#EXTINF:4,\n1.m4s", "https://a.com/"), Playlist::Pieces(p, "mp4") if p.len() == 2));
        assert!(matches!(playlist("#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"\n1.ts", "https://a.com/"), Playlist::No(LOCKED)));
    }

    #[test]
    fn folds_a_site() {
        let out = std::env::temp_dir().join("pwb-test.zim");
        let pages: Vec<Found> = ["https://a.com/shop/", "https://a.com/shop/knives/?a=1"].iter().map(|u| Found { url: u.to_string(), title: String::new(), layer: 0 }).collect();
        let m = fold(&pages, false, "2026-12-22", vec![1, 2, 3], &out, &web, &mut |_, _| true).unwrap();
        assert_eq!((m.pages, m.files, m.missed), (2, 4, 0));
        let b = std::fs::read(&out).unwrap();
        assert_eq!(m.bytes, b.len() as u64);
        let t = String::from_utf8_lossy(&b);
        assert!(t.contains(r#"href="../../a.com/shop/knives/%3Fa%3D1#top""#), "page link");
        assert!(t.contains(r#"src="../../a.com/i/a%2520b.png""#) && t.contains(r#"href="https://b.com/""#));
        assert!(!t.contains("<script") && !t.contains("onclick"));
        assert!(t.contains("@import \"../a.com/more.css\""));
    }
}
