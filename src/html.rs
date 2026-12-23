//! Stage 1: HTML text -> document tree.
//!
//! A forgiving parser in the spirit of the HTML standard: void elements, raw-text elements,
//! character references, and the common "implied end tag" rules (a new <p> closes the open one,
//! a new <li> closes the previous <li>, and so on). It never fails; bad markup becomes a tree anyway.

use crate::dom::{Dom, NodeData, NodeId};

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
const RAW_TEXT: &[&str] = &["script", "style", "textarea", "title"];
/// Starting one of these closes an open <p>.
const CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "details", "div", "dl", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3",
    "h4", "h5", "h6", "header", "hr", "main", "menu", "nav", "ol", "p", "pre", "section", "table", "ul",
];

pub fn parse(input: &str) -> Dom {
    Parser { src: input, pos: 0, dom: Dom::default(), open: vec![Dom::ROOT] }.run()
}

/// Parse a whole page: like [`parse`], but always with an `<html>` holding a `<body>`, as every browser builds it.
pub fn parse_document(input: &str) -> Dom {
    let dom = parse(input);
    if dom.find_tag("body").first().is_some() || dom.find_tag("frameset").first().is_some() {
        return dom;
    }
    let html = dom.nodes[Dom::ROOT].children.iter().copied().find(|&c| dom.tag(c) == Some("html"));
    let mut out = Dom::default();
    let root = out.append(Dom::ROOT, html.map_or(NodeData::Element { tag: "html".into(), attrs: vec![] }, |h| dom.nodes[h].data.clone()));
    let top: Vec<NodeId> = dom.nodes[Dom::ROOT].children.iter().flat_map(|&c| if Some(c) == html { dom.nodes[c].children.clone() } else { vec![c] }).collect();
    let is_head = |c: NodeId| matches!(dom.tag(c), Some("head" | "title" | "meta" | "link" | "style" | "script" | "base")) || (!dom.is_element(c) && dom.text_content(c).trim().is_empty());
    let split = top.iter().position(|&c| !is_head(c)).unwrap_or(top.len());
    let body_at = |out: &mut Dom| out.append(root, NodeData::Element { tag: "body".into(), attrs: vec![] });
    // Copy depth first: a parent always lands before its children.
    let copy = |out: &mut Dom, from: NodeId, to: NodeId| {
        let mut stack = vec![(from, to)];
        while let Some((n, p)) = stack.pop() {
            let id = out.append(p, dom.nodes[n].data.clone());
            stack.extend(dom.nodes[n].children.iter().rev().map(|&c| (c, id)));
        }
    };
    for &c in &top[..split] {
        copy(&mut out, c, root);
    }
    let body = body_at(&mut out);
    for &c in &top[split..] {
        copy(&mut out, c, body);
    }
    out
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    dom: Dom,
    /// Stack of open elements; the last one is where new nodes go.
    open: Vec<NodeId>,
}

impl<'a> Parser<'a> {
    fn run(mut self) -> Dom {
        while self.pos < self.src.len() {
            let rest = &self.src[self.pos..];
            if rest.starts_with("<!--") {
                let end = rest[4..].find("-->").map(|i| i + 4);
                let body = &rest[4..end.unwrap_or(rest.len())];
                self.add(NodeData::Comment(body.to_string()));
                self.pos += end.map_or(rest.len(), |e| e + 3);
            } else if rest.starts_with("<!") || rest.starts_with("<?") {
                self.dom.strict |= rest.get(2..9).is_some_and(|d| d.eq_ignore_ascii_case("doctype"));
                self.pos += rest.find('>').map_or(rest.len(), |i| i + 1); // doctype, processing instruction
            } else if rest.starts_with("</") && rest[2..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                let end = rest.find('>').unwrap_or(rest.len());
                let name = rest[2..end].trim().split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
                self.close(&name);
                self.pos += (end + 1).min(rest.len());
            } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                self.start_tag();
            } else {
                let end = rest.char_indices().skip(1).find(|c| c.1 == '<').map_or(rest.len(), |c| c.0);
                self.add_text(&decode_entities(&rest[..end]));
                self.pos += end;
            }
        }
        self.dom
    }

    fn top(&self) -> NodeId {
        *self.open.last().unwrap()
    }

    fn add(&mut self, data: NodeData) -> NodeId {
        let top = self.top();
        self.dom.append(top, data)
    }

    fn add_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let top = self.top();
        if let Some(&last) = self.dom.nodes[top].children.last() {
            if let NodeData::Text(t) = &mut self.dom.nodes[last].data {
                t.push_str(text);
                return;
            }
        }
        self.dom.append(top, NodeData::Text(text.to_string()));
    }

    /// Close the nearest open element called `name`; an end tag with no match is ignored.
    fn close(&mut self, name: &str) {
        if let Some(i) = self.open.iter().rposition(|&n| self.dom.tag(n) == Some(name)) {
            self.open.truncate(i.max(1));
        }
    }

    /// Close the nearest open `targets` element, unless one of `stops` is met first.
    fn close_within(&mut self, targets: &[&str], stops: &[&str]) {
        for i in (1..self.open.len()).rev() {
            let tag = self.dom.tag(self.open[i]).unwrap_or("");
            if targets.contains(&tag) {
                self.open.truncate(i);
                return;
            }
            if stops.contains(&tag) {
                return;
            }
        }
    }

    fn implied_end_tags(&mut self, tag: &str) {
        const P_STOPS: &[&str] = &["button", "td", "th", "table", "caption", "object", "template", "html"];
        if CLOSES_P.contains(&tag) {
            self.close_within(&["p"], P_STOPS);
        }
        match tag {
            "li" => self.close_within(&["li"], &["ul", "ol", "menu"]),
            "dt" | "dd" => self.close_within(&["dt", "dd"], &["dl"]),
            "option" => self.close_within(&["option"], &["select", "datalist"]),
            "optgroup" => self.close_within(&["option", "optgroup"], &["select"]),
            "tr" => self.close_within(&["tr"], &["table", "tbody", "thead", "tfoot"]),
            "td" | "th" => self.close_within(&["td", "th"], &["tr", "table"]),
            "tbody" | "thead" | "tfoot" => self.close_within(&["tbody", "thead", "tfoot"], &["table"]),
            _ => {}
        }
    }

    fn in_foreign(&self) -> bool {
        self.open.iter().any(|&n| matches!(self.dom.tag(n), Some("svg") | Some("math")))
    }

    fn start_tag(&mut self) {
        let bytes = self.src.as_bytes();
        let mut i = self.pos + 1;
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
            i += 1;
        }
        let tag = self.src[name_start..i].to_ascii_lowercase();
        let mut attrs: Vec<(String, String)> = vec![];
        let mut self_closing = false;
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'>' {
                i += 1;
                break;
            }
            if bytes[i] == b'/' {
                self_closing = bytes.get(i + 1) == Some(&b'>');
                i += 1;
                continue;
            }
            let k0 = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/') {
                i += 1;
            }
            let key = self.src[k0..i].to_ascii_lowercase();
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let mut value = String::new();
            if i < bytes.len() && bytes[i] == b'=' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                    let q = bytes[i];
                    let v0 = i + 1;
                    i = v0;
                    while i < bytes.len() && bytes[i] != q {
                        i += 1;
                    }
                    value = decode_entities(&self.src[v0..i]);
                    i = (i + 1).min(bytes.len());
                } else {
                    let v0 = i;
                    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                        i += 1;
                    }
                    value = decode_entities(&self.src[v0..i]);
                }
            }
            if !key.is_empty() && !attrs.iter().any(|(k, _)| *k == key) {
                attrs.push((key, value));
            }
        }
        self.pos = i;
        let foreign = self.in_foreign();
        if !foreign {
            self.implied_end_tags(&tag);
        }
        let id = self.add(NodeData::Element { tag: tag.clone(), attrs });
        if VOID.contains(&tag.as_str()) || (self_closing && foreign) {
            return;
        }
        if RAW_TEXT.contains(&tag.as_str()) && !foreign {
            // Everything up to the matching end tag is text, tags and all.
            let rest = &self.src[self.pos..];
            let lower = rest.to_ascii_lowercase();
            let end = lower.find(&format!("</{tag}")).unwrap_or(rest.len());
            let raw = &rest[..end];
            let text = if tag == "script" || tag == "style" { raw.to_string() } else { decode_entities(raw) };
            if !text.is_empty() {
                self.dom.append(id, NodeData::Text(text));
            }
            self.pos += end;
            self.pos += self.src[self.pos..].find('>').map_or(self.src.len() - self.pos, |i| i + 1);
            return;
        }
        self.open.push(id);
    }
}

const ENTITIES: &[(&str, &str)] = &[
    ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", "\u{a0}"), ("copy", "\u{a9}"), ("reg", "\u{ae}"),
    ("trade", "\u{2122}"), ("mdash", "\u{2014}"), ("ndash", "\u{2013}"), ("hellip", "\u{2026}"), ("lsquo", "\u{2018}"), ("rsquo", "\u{2019}"),
    ("ldquo", "\u{201c}"), ("rdquo", "\u{201d}"), ("bull", "\u{2022}"), ("middot", "\u{b7}"), ("times", "\u{d7}"), ("rarr", "\u{2192}"),
    ("larr", "\u{2190}"), ("raquo", "\u{bb}"), ("laquo", "\u{ab}"), ("deg", "\u{b0}"), ("sect", "\u{a7}"), ("frac12", "\u{bd}"),
    ("minus", "\u{2212}"), ("uarr", "\u{2191}"), ("darr", "\u{2193}"), ("harr", "\u{2194}"), ("lsaquo", "\u{2039}"), ("rsaquo", "\u{203a}"),
    ("sbquo", "\u{201a}"), ("bdquo", "\u{201e}"), ("euro", "\u{20ac}"), ("pound", "\u{a3}"), ("yen", "\u{a5}"), ("cent", "\u{a2}"),
    ("para", "\u{b6}"), ("plusmn", "\u{b1}"), ("divide", "\u{f7}"), ("frac14", "\u{bc}"), ("frac34", "\u{be}"), ("check", "\u{2713}"),
    ("ensp", "\u{2002}"), ("emsp", "\u{2003}"), ("thinsp", "\u{2009}"), ("shy", "\u{ad}"), ("zwj", "\u{200d}"), ("zwnj", "\u{200c}"),
    ("eacute", "\u{e9}"), ("egrave", "\u{e8}"), ("agrave", "\u{e0}"), ("aacute", "\u{e1}"), ("oacute", "\u{f3}"), ("iacute", "\u{ed}"),
    ("uacute", "\u{fa}"), ("ntilde", "\u{f1}"), ("ccedil", "\u{e7}"), ("uuml", "\u{fc}"), ("ouml", "\u{f6}"), ("auml", "\u{e4}"),
    ("szlig", "\u{df}"), ("le", "\u{2264}"), ("ge", "\u{2265}"), ("ne", "\u{2260}"), ("asymp", "\u{2248}"), ("infin", "\u{221e}"),
];

/// Replace `&amp;`, `&#169;`, `&#xA9;` and friends. Anything unrecognised is left as written.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map_or(rest.len(), |e| e + 1);
        let name = &rest[1..end];
        let has_semi = rest[end..].starts_with(';');
        let decoded: Option<String> = if let Some(num) = name.strip_prefix('#') {
            let code = match num.strip_prefix(|c| c == 'x' || c == 'X') {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => num.parse::<u32>().ok(),
            };
            code.and_then(char::from_u32).map(|c| c.to_string())
        } else {
            ENTITIES.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string())
        };
        match decoded {
            Some(d) => {
                out.push_str(&d);
                rest = &rest[end + has_semi as usize..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(html: &str) -> String {
        let dom = parse(html);
        let mut s = String::new();
        dom.outline(Dom::ROOT, 0, &mut s);
        s
    }

    #[test]
    fn nests_and_reads_attributes() {
        let s = outline("<!doctype html><html><body class=a id='b' hidden><p>Hi <b>there</b></p></body></html>");
        assert_eq!(s, "<html>\n  <body class=\"a\" id=\"b\" hidden=\"\">\n    <p>\n      \"Hi\"\n      <b>\n        \"there\"\n");
    }

    #[test]
    fn void_elements_take_no_children() {
        let s = outline("<div><img src=a.png><br>text<input type=text></div>");
        assert_eq!(s, "<div>\n  <img src=\"a.png\">\n  <br>\n  \"text\"\n  <input type=\"text\">\n");
    }

    #[test]
    fn a_new_paragraph_or_list_item_closes_the_open_one() {
        assert_eq!(outline("<p>one<p>two<div>three</div>"), "<p>\n  \"one\"\n<p>\n  \"two\"\n<div>\n  \"three\"\n");
        assert_eq!(outline("<ul><li>a<li>b<ul><li>c</ul><li>d</ul>"), "<ul>\n  <li>\n    \"a\"\n  <li>\n    \"b\"\n    <ul>\n      <li>\n        \"c\"\n  <li>\n    \"d\"\n");
        assert_eq!(outline("<table><tr><td>1<td>2<tr><td>3</table>"), "<table>\n  <tr>\n    <td>\n      \"1\"\n    <td>\n      \"2\"\n  <tr>\n    <td>\n      \"3\"\n");
    }

    #[test]
    fn script_and_style_are_raw_text() {
        let dom = parse("<style>a > b { color: red }</style><script>if (a < b && c) { x = '</div>'; }</script><p>after</p>");
        assert_eq!(dom.text_content(dom.find_tag("style")[0]), "a > b { color: red }");
        assert_eq!(dom.text_content(dom.find_tag("script")[0]), "if (a < b && c) { x = '</div>'; }");
        assert_eq!(dom.find_tag("p").len(), 1);
        assert!(dom.find_tag("div").is_empty());
    }

    #[test]
    fn entities_and_stray_markup() {
        assert_eq!(decode_entities("Tom &amp; Jerry &copy; &#169; &#xA9; &bogus; 5 &lt; 6"), "Tom & Jerry \u{a9} \u{a9} \u{a9} &bogus; 5 < 6");
        assert_eq!(outline("<p>1 < 2</b></p><span>ok"), "<p>\n  \"1 < 2\"\n<span>\n  \"ok\"\n");
        let dom = parse("<a href=\"?a=1&amp;b=2\">x</a>");
        assert_eq!(dom.attr(dom.find_tag("a")[0], "href"), Some("?a=1&b=2"));
    }

    #[test]
    fn text_starting_with_a_wide_character() {
        assert_eq!(outline("<b>\u{627}\u{644}</b>\u{65e5}<i>x"), "<b>\n  \"\u{627}\u{644}\"\n\"\u{65e5}\"\n<i>\n  \"x\"\n");
    }

    #[test]
    fn a_document_always_has_a_body() {
        let show = |h: &str| {
            let d = parse_document(h);
            assert!(d.nodes.iter().enumerate().skip(1).all(|(i, n)| n.parent.unwrap() < i));
            let mut s = String::new();
            d.outline(Dom::ROOT, 0, &mut s);
            s
        };
        assert_eq!(show("<title>t</title><p>a<p>b"), "<html>\n  <title>\n    \"t\"\n  <body>\n    <p>\n      \"a\"\n    <p>\n      \"b\"\n");
        assert_eq!(show("<html lang=en><head></head>hi"), "<html lang=\"en\">\n  <head>\n  <body>\n    \"hi\"\n");
        assert_eq!(show("<body>x"), "<body>\n  \"x\"\n");
    }

    #[test]
    fn svg_self_closing_and_comments() {
        let s = outline("<svg viewBox='0 0 1 1'><path d='M0 0'/><circle r=1 /></svg><!-- note --><p>x</p>");
        assert_eq!(s, "<svg viewbox=\"0 0 1 1\">\n  <path d=\"M0 0\">\n  <circle r=\"1\">\n<p>\n  \"x\"\n");
    }
}
