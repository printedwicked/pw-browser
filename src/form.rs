//! Forms: what a control belongs to, what it holds, and what is sent when a form goes.

use crate::dom::{Dom, NodeData, NodeId};
use crate::url;

#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    pub url: String,
    /// For a POST: the body and its kind.
    pub body: Option<(String, Vec<u8>)>,
}

pub fn kind(d: &Dom, n: NodeId) -> String {
    match d.tag(n) {
        Some("input") => d.attr(n, "type").unwrap_or("text").trim().to_ascii_lowercase(),
        Some("button") => match d.attr(n, "type").unwrap_or("submit").trim().to_ascii_lowercase().as_str() {
            k @ ("button" | "reset") => k.into(),
            _ => "submit".into(),
        },
        t => t.unwrap_or("").into(),
    }
}

/// Can words be typed into it?
pub fn typed(d: &Dom, n: NodeId) -> bool {
    match d.tag(n) {
        Some("textarea") => true,
        Some("input") => !matches!(kind(d, n).as_str(), "hidden" | "checkbox" | "radio" | "submit" | "button" | "reset" | "image" | "file" | "range" | "color"),
        _ => false,
    }
}

pub fn off(d: &Dom, n: NodeId) -> bool {
    d.attr(n, "disabled").is_some()
}

pub fn set_attr(d: &mut Dom, n: NodeId, k: &str, v: Option<&str>) {
    if let NodeData::Element { attrs, .. } = &mut d.nodes[n].data {
        attrs.retain(|a| a.0 != k);
        if let Some(v) = v {
            attrs.push((k.into(), v.into()));
        }
    }
}

pub fn value(d: &Dom, n: NodeId) -> String {
    match d.attr(n, "value") {
        Some(v) => v.into(),
        None if d.tag(n) == Some("textarea") => {
            let t = d.text_content(n);
            t.strip_prefix('\n').unwrap_or(&t).to_string()
        }
        None => String::new(),
    }
}

fn above(d: &Dom, n: NodeId, tag: &str) -> Option<NodeId> {
    let mut at = d.nodes[n].parent;
    while let Some(p) = at {
        if d.tag(p) == Some(tag) {
            return Some(p);
        }
        at = d.nodes[p].parent;
    }
    None
}

fn by_id(d: &Dom, id: &str) -> Option<NodeId> {
    d.descendants(Dom::ROOT).into_iter().find(|&n| d.attr(n, "id") == Some(id))
}

pub fn owner(d: &Dom, n: NodeId) -> Option<NodeId> {
    match d.attr(n, "form") {
        Some(id) => by_id(d, id).filter(|&f| d.tag(f) == Some("form")),
        None => above(d, n, "form"),
    }
}

/// The control a label speaks for.
pub fn labelled(d: &Dom, label: NodeId) -> Option<NodeId> {
    match d.attr(label, "for") {
        Some(id) => by_id(d, id),
        None => d.descendants(label).into_iter().find(|&n| matches!(d.tag(n), Some("input" | "select" | "textarea" | "button")) && kind(d, n) != "hidden"),
    }
}

pub fn options(d: &Dom, select: NodeId) -> Vec<NodeId> {
    d.descendants(select).into_iter().filter(|&n| d.tag(n) == Some("option")).collect()
}

pub fn chosen(d: &Dom, select: NodeId) -> Option<NodeId> {
    let o = options(d, select);
    o.iter().rev().find(|&&n| d.attr(n, "selected").is_some()).or(o.first()).copied()
}

pub fn choose(d: &mut Dom, select: NodeId, option: NodeId) {
    for o in options(d, select) {
        set_attr(d, o, "selected", (o == option).then_some(""));
    }
}

/// Click a checkbox or a radio button.
pub fn tick(d: &mut Dom, n: NodeId) {
    if kind(d, n) == "radio" {
        let (name, form) = (d.attr(n, "name").map(str::to_string), owner(d, n));
        for o in d.find_tag("input") {
            if kind(d, o) == "radio" && d.attr(o, "name").map(str::to_string) == name && owner(d, o) == form {
                set_attr(d, o, "checked", None);
            }
        }
        set_attr(d, n, "checked", Some(""));
    } else {
        let on = d.attr(n, "checked").is_some();
        set_attr(d, n, "checked", (!on).then_some(""));
    }
}

fn members(d: &Dom, form: NodeId) -> Vec<NodeId> {
    d.descendants(Dom::ROOT).into_iter().filter(|&n| matches!(d.tag(n), Some("input" | "select" | "textarea" | "button")) && owner(d, n) == Some(form)).collect()
}

/// The first box that must be filled in and isn't.
pub fn missing(d: &Dom, form: NodeId) -> Option<NodeId> {
    if d.attr(form, "novalidate").is_some() {
        return None;
    }
    let all = members(d, form);
    all.iter().copied().find(|&n| {
        d.attr(n, "required").is_some()
            && !off(d, n)
            && match kind(d, n).as_str() {
                "checkbox" => d.attr(n, "checked").is_none(),
                "radio" => !all.iter().any(|&o| kind(d, o) == "radio" && d.attr(o, "name") == d.attr(n, "name") && d.attr(o, "checked").is_some()),
                _ => typed(d, n) && value(d, n).is_empty(),
            }
    })
}

/// The button Enter presses.
pub fn default_button(d: &Dom, form: NodeId) -> Option<NodeId> {
    members(d, form).into_iter().find(|&n| matches!(kind(d, n).as_str(), "submit" | "image") && !off(d, n))
}

/// What sending this form asks for. `by` is the button that did it.
pub fn send(d: &Dom, form: NodeId, by: Option<NodeId>, base: &str, page: &str) -> Option<Sent> {
    let of = |own: &str, form_attr: &str| by.and_then(|b| d.attr(b, own)).or(d.attr(form, form_attr)).unwrap_or("").trim().to_string();
    let mut pairs: Vec<(String, String)> = vec![];
    for n in members(d, form) {
        let Some(name) = d.attr(n, "name").filter(|x| !x.is_empty() && !off(d, n)) else { continue };
        let k = kind(d, n);
        let v = match k.as_str() {
            "submit" | "image" if by != Some(n) => continue,
            "button" | "reset" | "file" => continue,
            "checkbox" | "radio" if d.attr(n, "checked").is_none() => continue,
            "checkbox" | "radio" => d.attr(n, "value").unwrap_or("on").to_string(),
            "select" => match chosen(d, n) {
                Some(o) => d.attr(o, "value").map_or_else(|| d.text_content(o).trim().to_string(), str::to_string),
                None => continue,
            },
            // The web sends line ends as CR LF.
            "textarea" => value(d, n).replace("\r\n", "\n").replace('\n', "\r\n"),
            _ => value(d, n),
        };
        pairs.push((name.into(), v));
    }
    let action = of("formaction", "action");
    let to = if action.is_empty() { url::without_fragment(page).to_string() } else { url::join(base, &action) };
    if !to.starts_with("http") {
        return None;
    }
    let plain = pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&");
    if !of("formmethod", "method").eq_ignore_ascii_case("post") {
        let bare = url::without_fragment(&to).split('?').next().unwrap_or("").to_string();
        return Some(Sent { url: format!("{bare}?{plain}"), body: None });
    }
    if of("formenctype", "enctype").eq_ignore_ascii_case("multipart/form-data") {
        let mut line = String::from("----pwb7d1c");
        while pairs.iter().any(|p| p.1.contains(&line)) {
            line.push('x');
        }
        let q = |s: &str| s.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
        let mut b: String = pairs.iter().map(|(k, v)| format!("--{line}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{v}\r\n", q(k))).collect();
        b.push_str(&format!("--{line}--\r\n"));
        return Some(Sent { url: to, body: Some((format!("multipart/form-data; boundary={line}"), b.into_bytes())) });
    }
    Some(Sent { url: to, body: Some(("application/x-www-form-urlencoded".into(), plain.into_bytes())) })
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b' ' => "+".to_string(),
            b if b.is_ascii_alphanumeric() || b"-_.*".contains(&b) => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_goes() {
        let mut d = crate::html::parse_document("<form action=/go?old=1 method=post><input type=hidden name=do value=login><input type=password name=p required><input type=checkbox name=c><label id=l>x<input type=radio name=r value=1 checked></label><input type=radio name=r value=2><select name=s><option value=a>A<option selected>B b</select><textarea name=t>\nhi</textarea><input name=dis disabled><button name=b value=1>Go</button><button name=b value=2>No</button></form><input name=out>");
        let f = d.find_tag("form")[0];
        let i = d.find_tag("input");
        assert_eq!(missing(&d, f), Some(i[1]));
        set_attr(&mut d, i[1], "value", Some("a&b =\u{e9}"));
        assert_eq!(missing(&d, f), None);
        tick(&mut d, i[2]);
        tick(&mut d, i[4]);
        let b = default_button(&d, f);
        let s = send(&d, f, b, "https://a.com/x/", "https://a.com/x/").unwrap();
        assert_eq!((s.url.as_str(), String::from_utf8(s.body.unwrap().1).unwrap().as_str()), ("https://a.com/go?old=1", "do=login&p=a%26b+%3D%C3%A9&c=on&r=2&s=B+b&t=hi&b=1"));
        assert_eq!(labelled(&d, d.find_tag("label")[0]), Some(i[3]));
        assert!(typed(&d, i[1]) && !typed(&d, i[2]));
    }

    #[test]
    fn searches_and_parts() {
        let d = crate::html::parse_document("<form><input name=q value='x y'></form><form method=POST enctype=multipart/form-data action='javascript:x'></form><form method=post enctype=multipart/form-data action=/u><input name=q value=1></form>");
        let f = d.find_tag("form");
        assert_eq!(send(&d, f[0], None, "https://a.com/", "https://a.com/s?q=old#f").unwrap(), Sent { url: "https://a.com/s?q=x+y".into(), body: None });
        assert!(send(&d, f[1], None, "https://a.com/", "https://a.com/").is_none());
        let s = send(&d, f[2], None, "https://a.com/", "https://a.com/").unwrap().body.unwrap();
        assert!(s.0.contains("boundary=----pwb") && String::from_utf8(s.1).unwrap().contains("name=\"q\"\r\n\r\n1\r\n------pwb"));
    }
}
