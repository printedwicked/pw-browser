//! Sign-ins. His own sites keep their cookies between runs, encrypted by Windows and opened with Windows Hello; private
//! mode keeps any site's until the mode is left; every other site gets none at all.

use super::{archive, hello, private, shelf, wire};
use crate::jar::{self, Jar};
use std::sync::Mutex;

static OWN: Mutex<Option<Jar>> = Mutex::new(None);
static SECRET: Mutex<Option<Jar>> = Mutex::new(None);

fn file() -> Option<std::path::PathBuf> {
    Some(wire::path()?.join("sign-ins"))
}

fn write(j: &Jar) {
    // Only behind a lock: without Hello they last until the browser closes.
    if !hello::ready() {
        return;
    }
    if let (Some(f), Some(b)) = (file(), archive::sealed(j.to_text().as_bytes(), false)) {
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(&f));
        let t = f.with_extension("new");
        if std::fs::write(&t, b).is_ok() {
            let _ = std::fs::rename(t, f);
        }
    }
}

fn own<R>(f: impl FnOnce(&mut Jar) -> R) -> R {
    let mut l = OWN.lock().unwrap_or_else(|e| e.into_inner());
    if l.is_none() {
        let kept = file().and_then(|f| std::fs::read(f).ok()).and_then(|b| archive::sealed(&b, true)).map(|b| Jar::from_text(&String::from_utf8_lossy(&b))).unwrap_or_default();
        // Asked once a run, and only when there is something to open.
        let open = !kept.0.is_empty() && hello::ready() && hello::ask("Open your saved sign-ins for your own sites");
        *l = Some(if open { kept } else { Jar::default() });
    }
    f(l.as_mut().expect("just filled"))
}

/// May this request carry cookies at all? `page` is the page asking, none when it's the visit itself.
pub fn allowed(to: &str, page: Option<&str>) -> bool {
    (private::on() || wire::mine(to)) && page.map_or(true, |p| jar::same_site(p, to))
}

pub fn header(to: &str) -> String {
    if private::on() {
        return SECRET.lock().ok().and_then(|s| s.as_ref().map(|j| j.header(to, shelf::now()))).unwrap_or_default();
    }
    own(|j| j.header(to, shelf::now()))
}

pub fn take(from: &str, head: &str) {
    let lines: Vec<&str> = head.lines().filter_map(|l| l.split_once(':')).filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")).map(|x| x.1.trim()).collect();
    if lines.is_empty() {
        return;
    }
    let now = shelf::now();
    if private::on() {
        if let Ok(mut s) = SECRET.lock() {
            let j = s.get_or_insert_with(Jar::default);
            lines.iter().for_each(|l| j.set(from, l, now));
        }
        return;
    }
    let changed = own(|j| {
        let before = j.to_text();
        lines.iter().for_each(|l| j.set(from, l, now));
        (j.to_text() != before).then(|| j.clone())
    });
    if let Some(j) = changed {
        write(&j);
    }
}

/// What a page's script may see of them.
pub fn for_script(to: &str) -> String {
    if private::on() {
        return SECRET.lock().ok().and_then(|s| s.as_ref().map(|j| j.read(to, shelf::now(), false))).unwrap_or_default();
    }
    own(|j| j.read(to, shelf::now(), false))
}

pub fn from_script(from: &str, line: &str) {
    let now = shelf::now();
    if private::on() {
        if let Ok(mut s) = SECRET.lock() {
            s.get_or_insert_with(Jar::default).set_by_script(from, line, now);
        }
        return;
    }
    let changed = own(|j| {
        let before = j.to_text();
        j.set_by_script(from, line, now);
        (j.to_text() != before).then(|| j.clone())
    });
    if let Some(j) = changed {
        write(&j);
    }
}

/// Leaving private mode.
pub fn drop_secret() {
    if let Ok(mut s) = SECRET.lock() {
        *s = None;
    }
}

/// Sign out everywhere.
pub fn clear() {
    if let Ok(mut l) = OWN.lock() {
        *l = Some(Jar::default());
    }
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}
