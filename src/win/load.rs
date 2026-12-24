//! Turning an address into a page: the HTML, every stylesheet it names, and its title.

use super::net::{self, Reply};
use super::{shelf, wire};
use crate::dom::{Dom, NodeId};
use crate::{html, url};
use std::collections::HashMap;
use std::ops::Add;

pub struct Loaded {
    pub url: String,
    /// What links and pictures are relative to.
    pub base: String,
    pub title: String,
    pub dom: Dom,
    pub css: String,
    /// Each style sheet by its address, and the saved redesign, for the page's own scripts to rearrange.
    pub sheets: HashMap<String, String>,
    pub look: String,
    /// Video files the page names.
    pub videos: Vec<String>,
}

/// A form on its way: the kind of body, the body, and the page it was on.
pub type Form = (String, Vec<u8>, String);

const HOME: &str = include_str!("home.html");

pub fn load(address: &str, mut form: Option<Form>) -> Loaded {
    let mut address = address.to_string();
    for hop in 0..4 {
        if address == "about:home" {
            return parse("about:home", HOME.to_string());
        }
        if let Some(html) = shelf::page(&address) {
            return parse(&address, html);
        }
        let r = match page(&address, form.take()) {
            Ok(r) => r,
            Err(e) => return problem(&address, "This page didn't load", &e),
        };
        let page = to_html(&r);
        let Some(text) = page else { return problem(&r.url, "Can't show this file", &format!("This browser shows web pages, pictures and plain text. This is {}.", if r.kind.is_empty() { "something else" } else { &r.kind })) };
        if text.trim().is_empty() {
            return problem(&r.url, "Nothing to show", &format!("The site answered with an empty page (status {}).", r.status));
        }
        let videos = crate::site::videos(&text, &r.url);
        let mut l = parse(&r.url, text);
        l.videos = videos;
        // A saved redesign goes in last, before anything is drawn.
        l.look = shelf::look(&r.url);
        l.css.push_str(&l.look);
        match refresh(&l.dom).map(|u| url::join(&l.base, &u)).filter(|u| *u != l.url && u.starts_with("http") && hop < 3) {
            Some(next) => address = next,
            None => return l,
        }
    }
    problem(&address, "This page didn't load", "It kept sending the browser somewhere else.")
}

/// Fetch a page. In hold mode, pages on the owner's own sites wait in the Inspect window on the way out and on the way in.
fn page(address: &str, form: Option<Form>) -> Result<Reply, String> {
    if !wire::HOLD.load(std::sync::atomic::Ordering::SeqCst) || !wire::mine(address) {
        return match form {
            Some((kind, body, from)) => net::post(address, &kind, &body, &from),
            None => net::fetch(address, None),
        };
    }
    let plain = match &form {
        Some((kind, body, _)) => format!("POST {}Content-Type: {kind}\n\n{}", &net::plain(address)[4..].trim_end_matches('\n').to_string().add("\n"), String::from_utf8_lossy(body)),
        None => net::plain(address),
    };
    let text = wire::hold(false, plain).ok_or("You dropped this request, so it was never sent.")?;
    let raw = wire::read_request(&text)?;
    if !wire::mine(&raw.url) {
        return Err("The held request was pointed at a site that isn't on your My sites list, so it wasn't sent.".into());
    }
    let mut r = net::send(&raw.method, &raw.url, &raw.headers, raw.body.as_bytes(), form.as_ref().map(|f| f.2.as_str()), form.as_ref().map_or(true, |f| crate::jar::same_site(&f.2, &raw.url)), false)?;
    if r.kind.contains("text") {
        let shown = format!("{}\r\n\r\n{}", r.head.trim_end(), String::from_utf8_lossy(&r.body));
        let back = wire::hold(true, shown.clone()).ok_or("You dropped this answer, so the page isn't shown.")?;
        if back != shown {
            let back = back.replace("\r\n", "\n");
            r.body = back.split_once("\n\n").map_or(back.as_str(), |x| x.1).as_bytes().to_vec();
            r.kind = "text/html".into();
        }
    }
    Ok(r)
}

pub fn to_html(r: &Reply) -> Option<String> {
    let k = r.kind.as_str();
    let head = String::from_utf8_lossy(&r.body[..r.body.len().min(2048)]).to_ascii_lowercase();
    let looks = head.contains("<html") || head.contains("<!doctype") || head.contains("<body") || head.contains("<head");
    if k.starts_with("image/") && !k.contains("svg") {
        return Some(format!("<title>Picture</title><body style='margin:0;background:#222;text-align:center'><img style='max-width:100%' src=\"{}\">", r.url.replace('"', "%22")));
    }
    if k.contains("html") || (k.is_empty() && looks) || (k.contains("xml") && looks) {
        return Some(text_of(r, &head));
    }
    if k.starts_with("text/") || k.contains("json") || k.contains("xml") || k.contains("javascript") {
        let t = text_of(r, "").replace('&', "&amp;").replace('<', "&lt;");
        return Some(format!("<title>{}</title><pre style='margin:12px;font-size:14px;white-space:pre-wrap;overflow-wrap:anywhere'>{t}</pre>", url::split(&r.url).map_or("Text", |s| s.1)));
    }
    None
}

/// Decode the body: UTF-8 unless the page or server says Latin-1 or Windows-1252, or it plainly isn't UTF-8.
fn text_of(r: &Reply, head: &str) -> String {
    let named = |s: &str| ["iso-8859-1", "windows-1252", "latin1"].iter().any(|c| s.contains(&format!("charset={c}")) || s.contains(&format!("charset=\"{c}")));
    let body = r.body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&r.body);
    match std::str::from_utf8(body) {
        Ok(s) if !(named(&r.kind) || named(head)) || s.is_ascii() => s.to_string(),
        Err(_) if !(named(&r.kind) || named(head)) && String::from_utf8_lossy(body).matches('\u{FFFD}').count() < 20 => String::from_utf8_lossy(body).into_owned(),
        _ => {
            const HIGH: [char; 32] = [
                '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ',
                '\u{9d}', 'ž', 'Ÿ',
            ];
            body.iter().map(|&b| if (0x80..0xA0).contains(&b) { HIGH[b as usize - 0x80] } else { b as char }).collect()
        }
    }
}

fn parse(address: &str, text: String) -> Loaded {
    let dom = html::parse_document(&text);
    let base = dom.find_tag("base").first().and_then(|&b| dom.attr(b, "href")).map_or(address.to_string(), |h| url::join(address, h));
    // Stylesheets in document order; the external ones are fetched side by side.
    enum Part {
        Text(String),
        Remote(String, String),
    }
    let mut parts = vec![];
    for n in dom.descendants(Dom::ROOT) {
        match dom.tag(n) {
            Some("style") => parts.push(Part::Text(in_media(&dom, n, &url::absolutize_css(&dom.text_content(n), &base)))),
            Some("link") => {
                let rel = dom.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
                if let Some(h) = dom.attr(n, "href").filter(|_| rel.split_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate")) {
                    // Sheets loaded lazily say media="print" and swap it with a script this engine doesn't run.
                    let media = dom.attr(n, "media").filter(|_| dom.attr(n, "onload").is_none()).unwrap_or("").to_string();
                    parts.push(Part::Remote(url::join(&base, h), media));
                }
            }
            _ => {}
        }
    }
    let mut sheets = HashMap::new();
    let css: Vec<String> = std::thread::scope(|s| {
        let jobs: Vec<_> = parts
            .into_iter()
            .map(|p| match p {
                Part::Text(t) => Err(t),
                Part::Remote(u, media) => Ok(s.spawn(move || {
                    let t = sheet(&u, address, 0).unwrap_or_default();
                    let used = if media.trim().is_empty() { t.clone() } else { format!("@media {media} {{ {t} }}") };
                    (u, t, used)
                })),
            })
            .collect();
        let mut done = |h: std::thread::ScopedJoinHandle<(String, String, String)>| {
            let (u, t, used) = h.join().unwrap_or_default();
            sheets.insert(u, t);
            used
        };
        jobs.into_iter().map(|j| j.map_or_else(|t| t, &mut done)).collect()
    });
    let title = dom.find_tag("title").first().map(|&t| dom.text_content(t).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
    let title = title.unwrap_or_else(|| address.to_string());
    Loaded { url: address.into(), base, title, dom, css: css.join("\n"), sheets, look: String::new(), videos: vec![] }
}

/// A stylesheet with its `@import`s written in, two levels deep.
fn sheet(address: &str, from: &str, depth: u8) -> Option<String> {
    let r = net::fetch(address, Some(from)).ok().filter(|r| r.status < 400 && !r.kind.contains("html"))?;
    let text = url::absolutize_css(&String::from_utf8_lossy(&r.body), &r.url);
    let (mut out, mut rest) = (String::new(), text.as_str());
    while let Some(i) = rest.find("@import").filter(|_| depth < 2 && out.len() < 1 << 22) {
        let Some(end) = rest[i..].find(';').map(|e| e + i) else { break };
        let what = rest[i + 7..end].trim();
        let quoted = what.trim_start_matches("url(").trim_start().trim_start_matches(['"', '\'']);
        let link = quoted.split(['"', '\'', ')']).next().unwrap_or("");
        out.push_str(&rest[..i]);
        if !link.is_empty() && !what.contains("print") {
            out.push_str(&sheet(&url::join(&r.url, link), address, depth + 1).unwrap_or_default());
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(crate::css::closed(&out))
}

fn in_media(dom: &Dom, n: NodeId, css: &str) -> String {
    let css = crate::css::closed(css);
    match dom.attr(n, "media").filter(|m| !m.trim().is_empty()) {
        Some(m) => format!("@media {m} {{ {css} }}"),
        None => css,
    }
}

/// `<meta http-equiv="refresh" content="0;url=...">` that fires at once.
fn refresh(dom: &Dom) -> Option<String> {
    dom.find_tag("meta").into_iter().find_map(|m| {
        if !dom.attr(m, "http-equiv")?.eq_ignore_ascii_case("refresh") {
            return None;
        }
        let c = dom.attr(m, "content")?;
        let (delay, rest) = c.split_once([';', ','])?;
        if delay.trim().parse::<f32>().ok()? > 3.0 {
            return None;
        }
        let i = rest.to_ascii_lowercase().find("url=")?;
        Some(rest[i + 4..].trim().trim_matches(['"', '\'']).to_string())
    })
}

pub fn problem(address: &str, title: &str, detail: &str) -> Loaded {
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
    let page = format!(
        "<title>{0}</title><style>body{{margin:0;background:#faf8f4;color:#2a2622;font-family:Segoe UI,sans-serif}}main{{max-width:560px;margin:12vh auto;padding:0 24px}}h1{{font-size:28px;font-weight:600;margin:0 0 12px}}p{{line-height:1.6;margin:0 0 12px;overflow-wrap:anywhere}}.a{{color:#7a7066;font-size:14px}}</style><main><h1>{0}</h1><p>{1}</p><p class=a>{2}</p></main>",
        safe(title),
        safe(detail),
        safe(address)
    );
    let mut l = parse("about:problem", page);
    l.url = address.to_string();
    l
}
