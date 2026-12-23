//! A page as plain text with numbered links, for reading it without eyes.

use crate::dom::{Dom, NodeData, NodeId};

pub struct Link {
    pub text: String,
    pub href: String,
}

/// The words of a page in order. `[3]` before a link's words is its number in the returned list, counting from 1.
pub fn read(dom: &Dom, hidden: impl Fn(NodeId) -> bool, block: impl Fn(NodeId) -> bool) -> (String, Vec<Link>) {
    enum Step {
        Enter(NodeId),
        Break,
        EndLink(usize, usize),
    }
    let mut out = String::new();
    let mut links: Vec<Link> = vec![];
    let mut stack = vec![Step::Enter(Dom::ROOT)];
    while let Some(s) = stack.pop() {
        let n = match s {
            Step::Break => {
                line(&mut out);
                continue;
            }
            Step::EndLink(i, from) => {
                links[i].text = out.get(from..).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
                continue;
            }
            Step::Enter(n) => n,
        };
        match &dom.nodes[n].data {
            NodeData::Text(t) => {
                if t.starts_with(char::is_whitespace) {
                    space(&mut out);
                }
                for (i, w) in t.split_whitespace().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    out.push_str(w);
                }
                if t.ends_with(char::is_whitespace) {
                    space(&mut out);
                }
            }
            NodeData::Element { tag, .. } => {
                if matches!(tag.as_str(), "head" | "title" | "script" | "style" | "template" | "svg") || hidden(n) {
                    continue;
                }
                match tag.as_str() {
                    "br" => {
                        line(&mut out);
                        continue;
                    }
                    "img" => {
                        if let Some(a) = dom.attr(n, "alt").filter(|a| !a.trim().is_empty()) {
                            out.push_str(&format!("(picture: {})", a.trim()));
                        }
                        continue;
                    }
                    _ => {}
                }
                if block(n) {
                    line(&mut out);
                    stack.push(Step::Break);
                }
                if tag == "li" {
                    out.push_str("- ");
                }
                if let Some(h) = tag.strip_prefix('h').and_then(|d| d.parse::<usize>().ok()).filter(|d| (1..=6).contains(d)) {
                    out.push_str(&"#".repeat(h));
                    out.push(' ');
                }
                if let Some(href) = dom.attr(n, "href").filter(|_| tag == "a") {
                    links.push(Link { text: String::new(), href: href.to_string() });
                    out.push_str(&format!("[{}] ", links.len()));
                    stack.push(Step::EndLink(links.len() - 1, out.len()));
                }
                stack.extend(dom.nodes[n].children.iter().rev().map(|&c| Step::Enter(c)));
            }
            _ => stack.extend(dom.nodes[n].children.iter().rev().map(|&c| Step::Enter(c))),
        }
    }
    (out.trim().to_string(), links)
}

fn space(out: &mut String) {
    if !out.is_empty() && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }
}

fn line(out: &mut String) {
    out.truncate(out.trim_end_matches(' ').len());
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

/// Pick a link by number, or by the words on it: an exact match first, then one that contains them.
pub fn find<'a>(links: &'a [Link], want: &str) -> Option<&'a Link> {
    if let Ok(n) = want.trim().parse::<usize>() {
        return links.get(n.checked_sub(1)?);
    }
    let w = want.trim().to_lowercase();
    if w.is_empty() {
        return None;
    }
    links.iter().find(|l| l.text.to_lowercase() == w).or_else(|| links.iter().find(|l| l.text.to_lowercase().contains(&w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_words_and_links() {
        let d = crate::html::parse_document("<title>t</title><h1>Hi  there</h1><p>Go <a href=/a>to <b>shop</b></a> now.<script>x</script><ul><li><a href='#b'><img alt=Cart></a><li>two</ul>");
        let (t, l) = read(&d, |_| false, |n| matches!(d.tag(n), Some("h1" | "p" | "ul" | "li")));
        assert_eq!(t, "# Hi there\nGo [1] to shop now.\n- [2] (picture: Cart)\n- two");
        assert_eq!((find(&l, "2").unwrap().href.as_str(), find(&l, "SHOP").unwrap().href.as_str()), ("#b", "/a"));
        assert!(find(&l, "0").is_none() && find(&l, "9").is_none() && find(&l, "").is_none());
    }
}
