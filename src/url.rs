//! Web addresses: joining a link to the page it is on, and making sense of what is typed in the address bar.

/// (scheme, host with port, path with query). None for anything that isn't `scheme://`.
pub fn split(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme, &rest[..end], &rest[end..]))
}

/// The address without what only says where someone came from, to tell whether two lead to the same page.
pub fn plain(url: &str) -> String {
    let u = without_fragment(url);
    let Some((page, query)) = u.split_once('?') else { return u.to_string() };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|p| {
            let k = p.split('=').next().unwrap_or("").to_ascii_lowercase();
            !(k.is_empty() || k.starts_with("utm_") || ["from", "ref", "referrer", "si", "feature", "fbclid", "gclid"].contains(&k.as_str()))
        })
        .collect();
    if kept.is_empty() { page.to_string() } else { format!("{page}?{}", kept.join("&")) }
}

pub fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

pub fn join(base: &str, link: &str) -> String {
    let link: String = link.trim().chars().filter(|c| !matches!(c, '\n' | '\r' | '\t')).collect();
    let scheme_end = link.find(':').filter(|&i| i > 1 && link[..i].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')));
    if let Some(i) = scheme_end {
        if link[..i].chars().next().map_or(false, |c| c.is_ascii_alphabetic()) {
            return link;
        }
    }
    let Some((scheme, host, path)) = split(base) else { return link };
    if let Some(rest) = link.strip_prefix("//") {
        return format!("{scheme}://{rest}");
    }
    if link.is_empty() {
        return without_fragment(base).to_string();
    }
    if link.starts_with('#') {
        return format!("{}{link}", without_fragment(base));
    }
    let bare = path.split(['?', '#']).next().unwrap_or("");
    if link.starts_with('?') {
        return format!("{scheme}://{host}{}{link}", if bare.is_empty() { "/" } else { bare });
    }
    let full = if link.starts_with('/') {
        link
    } else {
        format!("{}/{link}", bare.rsplit_once('/').map_or("", |p| p.0))
    };
    let cut = full.find(['?', '#']).unwrap_or(full.len());
    let mut out: Vec<&str> = vec![];
    let parts: Vec<&str> = full[..cut].split('/').skip(1).collect();
    for (i, p) in parts.iter().enumerate() {
        match *p {
            "." | ".." => {
                if *p == ".." {
                    out.pop();
                }
                if i + 1 == parts.len() {
                    out.push("");
                }
            }
            p => out.push(p),
        }
    }
    format!("{scheme}://{host}/{}{}", out.join("/"), &full[cut..])
}

/// What the address bar text means: an address, a file on this computer, or words to search for.
pub fn from_typed(text: &str) -> String {
    let t = text.trim();
    let b = t.as_bytes();
    if t.is_empty() || t == "about:home" {
        return "about:home".into();
    }
    if t == "shelf" || t == "digest" {
        return format!("about:{t}");
    }
    if t.eq_ignore_ascii_case("sign out") {
        return "about:signout".into();
    }
    if t == "bench" || t == "pins" || t == "work" {
        return format!("about:{t}");
    }
    for (word, page) in [("shelf ", "about:shelf?q="), ("pins ", "about:pins?u="), ("private ", "about:private?q=")] {
        if let Some(q) = t.strip_prefix(word) {
            return format!("{page}{}", encode(q));
        }
    }
    if t.contains("://") || t.starts_with("about:") {
        return t.to_string();
    }
    if b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        return format!("file:///{}", t.replace('\\', "/"));
    }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let name = host.split(':').next().unwrap_or("");
    let dotted = name.contains('.') && !name.starts_with('.') && !name.ends_with('.') && !name.contains(' ');
    if !t.contains(' ') && (dotted || name == "localhost") {
        let local = name == "localhost" || name.ends_with(".vpn") || name.split('.').all(|p| p.parse::<u8>().is_ok());
        return format!("{}://{t}", if local { "http" } else { "https" });
    }
    format!("https://html.duckduckgo.com/html/?q={}", encode(t))
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Rewrite every relative `url(...)` in a stylesheet against the stylesheet's own address.
pub fn absolutize_css(css: &str, base: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(css.len()), css);
    while let Some(i) = rest.find("url(") {
        out.push_str(&rest[..i + 4]);
        rest = &rest[i + 4..];
        let end = rest.find(')').unwrap_or(rest.len());
        let raw = rest[..end].trim().trim_matches(['"', '\'']);
        if raw.starts_with("data:") || raw.starts_with('#') || raw.is_empty() {
            out.push_str(&rest[..end]);
        } else {
            out.push_str(&format!("\"{}\"", join(base, raw)));
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_links() {
        let b = "https://a.com/x/y.html?q=1#f";
        assert_eq!(join(b, "z.html"), "https://a.com/x/z.html");
        assert_eq!(join(b, "../z/?k"), "https://a.com/z/?k");
        assert_eq!(join(b, "/z"), "https://a.com/z");
        assert_eq!(join(b, "//b.com/z"), "https://b.com/z");
        assert_eq!(join(b, "?n"), "https://a.com/x/y.html?n");
        assert_eq!(join(b, "#top"), "https://a.com/x/y.html?q=1#top");
        assert_eq!(join(b, "http://c.com"), "http://c.com");
        assert_eq!(join(b, "mailto:x@y.z"), "mailto:x@y.z");
        assert_eq!(join("https://a.com", "z"), "https://a.com/z");
        assert_eq!(join(b, "../../.."), "https://a.com/");
    }

    #[test]
    fn typed_text() {
        assert_eq!(from_typed("printedwicked.com"), "https://printedwicked.com");
        assert_eq!(from_typed("home.pw.vpn/builds"), "http://home.pw.vpn/builds");
        assert_eq!(from_typed("brass lighter"), "https://html.duckduckgo.com/html/?q=brass%20lighter");
        assert_eq!(from_typed("C:\\a\\b.html"), "file:///C:/a/b.html");
        assert_eq!(decode("a%20b%"), "a b%");
        assert_eq!(absolutize_css("a{b:url('i/x.png')}", "https://a.com/c/s.css"), "a{b:url(\"https://a.com/c/i/x.png\")}");
    }

    #[test]
    fn same_page_by_two_ways() {
        assert_eq!(plain("https://a.b/video/x?from=watch-history"), plain("https://a.b/video/x?from=watch-continue#t"));
        assert_eq!(plain("https://a.b/watch?v=1&feature=share"), "https://a.b/watch?v=1");
        assert_ne!(plain("https://a.b/watch?v=1"), plain("https://a.b/watch?v=2"));
    }
}
