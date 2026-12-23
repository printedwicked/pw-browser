//! Cookies: which a site may set, and which go with a request.

use crate::url;

#[derive(Clone, Debug, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    /// Only the exact host that set it.
    pub exact: bool,
    pub path: String,
    /// Seconds since 1970; none lasts for the session.
    pub until: Option<u64>,
    pub secure: bool,
    /// Kept from the page's scripts.
    pub hidden: bool,
}

#[derive(Default, Clone)]
pub struct Jar(pub Vec<Cookie>);

pub fn host(u: &str) -> String {
    url::split(u).map_or("", |x| x.1).rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("").trim_end_matches('.').to_ascii_lowercase()
}

/// The part of a host someone registers: `shop.example.co.uk` -> `example.co.uk`.
pub fn site(host: &str) -> &str {
    let dots: Vec<usize> = host.rmatch_indices('.').map(|m| m.0).collect();
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') || dots.len() < 2 {
        return host;
    }
    let (last, second) = (&host[dots[0] + 1..], &host[dots[1] + 1..dots[0]]);
    // Two-part endings: a two-letter country with a short or well-known word before it.
    let wide = last.len() == 2 && (second.len() <= 3 || ["info", "gouv"].contains(&second));
    let cut = if wide { dots.get(2) } else { dots.get(1) };
    cut.map_or(host, |c| &host[c + 1..])
}

pub fn same_site(a: &str, b: &str) -> bool {
    let (a, b) = (host(a), host(b));
    !a.is_empty() && site(&a) == site(&b)
}

fn under(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).map_or(false, |h| h.ends_with('.'))
}

impl Jar {
    /// Take in one `Set-Cookie` line from this address.
    pub fn set(&mut self, from: &str, line: &str, now: u64) {
        let mut parts = line.split(';');
        let Some((name, value)) = parts.next().and_then(|p| p.split_once('=')) else { return };
        let h = host(from);
        let p = url::split(from).map_or("/", |x| x.2).split(['?', '#']).next().unwrap_or("/");
        let folder = p.rfind('/').filter(|i| *i > 0).map_or("/", |i| &p[..i]);
        let mut c = Cookie { name: name.trim().into(), value: value.trim().into(), domain: h.clone(), exact: true, path: folder.into(), until: None, secure: false, hidden: false };
        let mut age = None;
        for a in parts {
            let (k, v) = a.split_once('=').unwrap_or((a, ""));
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "domain" if !v.is_empty() => {
                    let d = v.trim_start_matches('.').to_ascii_lowercase();
                    // Only for itself or its parents, and never a whole ending such as `co.uk`.
                    if !under(&h, &d) || d.len() < site(&h).len() || (!d.contains('.') && d != h) {
                        return;
                    }
                    (c.domain, c.exact) = (d, false);
                }
                "path" if v.starts_with('/') => c.path = v.into(),
                "max-age" => age = v.parse::<i64>().ok(),
                "expires" => c.until = c.until.or(date(v)),
                "secure" => c.secure = true,
                "httponly" => c.hidden = true,
                _ => {}
            }
        }
        if let Some(a) = age {
            c.until = Some(if a <= 0 { 0 } else { now.saturating_add(a as u64) });
        }
        let https = from.starts_with("https:");
        if c.name.is_empty() || (c.secure && !https) || (c.name.starts_with("__Host-") && !(c.secure && c.exact && c.path == "/")) || (c.name.starts_with("__Secure-") && !c.secure) {
            return;
        }
        self.0.retain(|o| (&o.name, &o.domain, &o.path) != (&c.name, &c.domain, &c.path));
        if c.until.map_or(true, |t| t > now) {
            self.0.push(c);
        }
        if self.0.len() > 2000 {
            self.0.remove(0);
        }
    }

    /// A script's `document.cookie = ...`: it can't make a hidden cookie, or write over one.
    pub fn set_by_script(&mut self, from: &str, line: &str, now: u64) {
        let name = line.split('=').next().unwrap_or("").trim();
        let h = host(from);
        if !line.to_ascii_lowercase().contains("httponly") && !self.0.iter().any(|c| c.hidden && c.name == name && under(&h, &c.domain)) {
            self.set(from, line, now);
        }
    }

    /// What goes in the `Cookie` header, longest path first; empty for none.
    pub fn header(&self, to: &str, now: u64) -> String {
        self.read(to, now, true)
    }

    pub fn read(&self, to: &str, now: u64, all: bool) -> String {
        let (h, https) = (host(to), to.starts_with("https:"));
        let p = url::split(to).map_or("", |x| x.2).split(['?', '#']).next().unwrap_or("");
        let p = if p.is_empty() { "/" } else { p };
        let mut v: Vec<&Cookie> = self
            .0
            .iter()
            .filter(|c| all || !c.hidden)
            .filter(|c| if c.exact { h == c.domain } else { under(&h, &c.domain) })
            .filter(|c| (https || !c.secure) && c.until.map_or(true, |t| t > now))
            .filter(|c| p == c.path || p.strip_prefix(c.path.as_str()).map_or(false, |r| c.path.ends_with('/') || r.starts_with('/')))
            .collect();
        v.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        v.iter().map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; ")
    }

    pub fn to_text(&self) -> String {
        self.0.iter().map(|c| format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", c.name, c.value.replace(['\t', '\n'], " "), c.domain, c.exact as u8, c.path, c.until.map_or("-".into(), |t| t.to_string()), c.secure as u8, c.hidden as u8)).collect()
    }

    pub fn from_text(t: &str) -> Jar {
        Jar(t
            .lines()
            .filter_map(|l| {
                let p: Vec<&str> = l.split('\t').collect();
                // Written before scripts ran, a cookie doesn't say if it was hidden: treat it as if it was.
                let (p, hidden) = if p.len() == 8 { (&p[..7], p[7] == "1") } else { (&p[..], true) };
                let [name, value, domain, exact, path, until, secure] = p[..] else { return None };
                Some(Cookie { name: name.into(), value: value.into(), domain: domain.into(), exact: exact == "1", path: path.into(), until: until.parse().ok(), secure: secure == "1", hidden })
            })
            .collect())
    }
}

/// `Wed, 21 Oct 2026 07:28:00 GMT`, and the older spellings with dashes.
fn date(s: &str) -> Option<u64> {
    let p: Vec<&str> = s.split([' ', '-', ',']).filter(|x| !x.is_empty()).collect();
    let i = p.iter().position(|x| x.len() <= 2 && x.parse::<u64>().is_ok())?;
    let d: i64 = p[i].parse().ok()?;
    let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| p.get(i + 1).map_or(false, |x| x.to_ascii_lowercase().starts_with(m)))? as i64 + 1;
    let mut y: i64 = p.get(i + 2)?.parse().ok()?;
    y += if y < 70 { 2000 } else if y < 100 { 1900 } else { 0 };
    let t: Vec<i64> = p.get(i + 3)?.split(':').filter_map(|x| x.parse().ok()).collect();
    let [hh, mm, ss] = t[..] else { return None };
    // Days since 1970, counting years from March.
    let (y2, m2) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y2 * 365 + y2 / 4 - y2 / 100 + y2 / 400 + (m2 * 153 + 2) / 5 + d - 1 - 719_468;
    u64::try_from(days * 86_400 + hh * 3600 + mm * 60 + ss).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_and_sent() {
        let mut j = Jar::default();
        let a = "https://shop.a.com/admin/login?x=1";
        j.set(a, "sid=1=2; Path=/; HttpOnly; Secure; SameSite=Lax", 100);
        j.set(a, "deep=y; path=/admin", 100);
        j.set(a, "all=z; Domain=.a.com; Max-Age=50; path=/", 100);
        j.set(a, "evil=1; Domain=com", 100);
        j.set(a, "evil=1; Domain=b.com", 100);
        assert_eq!(j.header("https://shop.a.com/admin/", 120), "deep=y; sid=1=2; all=z");
        assert_eq!(j.header("https://shop.a.com/administrator", 120), "sid=1=2; all=z");
        assert_eq!(j.header("http://shop.a.com/", 120), "all=z");
        assert_eq!(j.header("https://a.com/", 120), "all=z");
        assert_eq!(j.header("https://a.com/", 151), "");
        assert_eq!(j.header("https://nota.com/", 120), "");
        assert_eq!(Jar::from_text(&j.to_text()).0, j.0);
        j.set(a, "sid=; Max-Age=0; path=/", 100);
        assert!(!j.header(a, 120).contains("sid"));
        j.set("http://a.com/", "x=1; Secure", 1);
        j.set("https://u.co.uk/", "x=1; Domain=co.uk", 1);
        assert!(!j.0.iter().any(|c| c.name == "x"));
    }

    #[test]
    fn sites_and_dates() {
        assert_eq!((site("a.b.example.com"), site("shop.example.co.uk"), site("example.com"), site("10.0.0.1")), ("example.com", "example.co.uk", "example.com", "10.0.0.1"));
        assert!(same_site("https://hub.p.com/x", "https://p.com") && !same_site("https://p.com", "https://q.com"));
        assert_eq!((date("Thu, 01 Jan 1970 00:00:10 GMT"), date("Wed, 21-Oct-2026 07:28:00 GMT")), (Some(10), Some(1_792_567_680)));
    }
}
