//! Workspaces: a named set of pages, opened together in the everyday browser, since many of them need scripts that this
//! one doesn't run. The list is a plain text file he can edit.

use super::{brain, wire};

const FIRST: &str = "Engraving\nhttps://www.pinterest.com/\nhttps://firefly.adobe.com/\nhttp://larian-home:8090\n\nShop and sites\nhttps://hub.printedwicked.com/\nhttps://printedwicked.com/admin/\nhttps://printedwicked.com/admin/security/\nhttps://standardcontraband.com/\nhttps://brasslighter.com/\n";

fn list() -> Vec<(String, Vec<String>)> {
    let Some(f) = wire::path().map(|p| p.join("workspaces.txt")) else { return vec![] };
    let text = std::fs::read_to_string(&f).unwrap_or_else(|_| {
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(&f));
        let _ = std::fs::write(&f, FIRST.replace('\n', "\r\n"));
        FIRST.into()
    });
    let mut out: Vec<(String, Vec<String>)> = vec![];
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match out.last_mut() {
            Some(o) if l.starts_with("http://") || l.starts_with("https://") => o.1.push(l.into()),
            _ => out.push((l.into(), vec![])),
        }
    }
    out
}

pub fn page(open: Option<String>) -> String {
    let all = list();
    let mut said = String::new();
    if open.as_deref() == Some("edit") {
        if let Some(p) = wire::path() {
            brain::play(&p.join("workspaces.txt"));
        }
    } else if let Some(w) = open.and_then(|o| o.parse::<usize>().ok()).and_then(|i| all.get(i)) {
        for u in &w.1 {
            brain::browse(u);
        }
        said = format!("<p>Opened {} in your everyday browser.</p>", w.0.replace('<', "&lt;"));
    }
    let mut h = format!("<!doctype html><title>Workspaces</title><style>body{{margin:0;background:#16130f;color:#e9dfcf;font-family:'Segoe UI',sans-serif}}main{{max-width:760px;margin:44px auto;padding:0 28px}}h1{{margin:0 0 8px;font-family:Georgia,serif;font-weight:normal;font-size:36px;color:#d9b36a}}p{{color:#a99c88;line-height:1.6;margin:0 0 14px}}.b{{display:block;margin:0 0 12px;padding:16px 18px;background:#221d17;border:1px solid #3a3127;border-radius:8px;color:#f0e6d6;text-decoration:none;font-weight:600}}.b span{{display:block;color:#9a8d7a;font-size:13px;font-weight:normal;margin-top:4px}}p a{{color:#d9b36a}}</style><main><h1>Workspaces</h1><p>One click opens the whole set. <a href='about:work?open=edit'>Edit the list</a></p>{said}");
    for (i, w) in all.iter().enumerate() {
        let names: Vec<&str> = w.1.iter().filter_map(|u| crate::url::split(u)).map(|u| u.1.trim_start_matches("www.")).collect();
        h.push_str(&format!("<a class=b href='about:work?open={i}'>{}<span>{}</span></a>", w.0.replace('<', "&lt;"), names.join(", ").replace('<', "&lt;")));
    }
    h + "</main>"
}
