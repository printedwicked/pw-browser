//! Private films kept in PW Archive's locker: encrypted object storage, fetched there by the server itself and played
//! from there. Only private mode comes here, and only over the VPN with the archive's own sign-in.

use super::archive::{self, home, OFF};
use super::net;
use crate::json::Json;

pub enum No {
    /// Locked, or the VPN is off.
    Away,
    /// It wants its passphrase.
    Key,
    /// The archive on the server is older than its locker.
    Old,
    Said(String),
}

#[derive(Clone)]
pub struct Kept {
    pub id: String,
    pub key: String,
    /// `queued`, `running`, `done` or `failed`.
    pub status: String,
    pub bytes: u64,
    pub error: String,
}

/// Where the player finds one.
pub fn address(id: &str) -> String {
    format!("{}/locker/{id}", home())
}

/// The sign-in to send along, if this address is one of the locker's films.
pub fn sign(address: &str) -> String {
    match address.strip_prefix(&home()).filter(|a| a.starts_with("/locker/")).and_then(|_| archive::kept()) {
        Some(s) => format!("Cookie: pwa={s}\r\n"),
        None => String::new(),
    }
}

fn call(method: &str, path: &str, body: &str) -> Result<Json, No> {
    let session = archive::kept().ok_or(No::Key)?;
    let head = format!("Content-Type: application/json\r\nX-PW-Archive: 1\r\nCookie: pwa={session}\r\n");
    let r = net::exchange(method, &format!("{}{path}", home()), &head, body.as_bytes(), None, OFF, &mut String::new()).map_err(|_| No::Away)?;
    match r.status {
        200 => Json::read(&String::from_utf8_lossy(&r.body)).ok_or(No::Old),
        401 => Err(No::Key),
        404 => Err(No::Old),
        s => Err(No::Said(format!("PW Archive answered {s}."))),
    }
}

fn items(j: &Json) -> Vec<Kept> {
    let Some(Json::List(l)) = j.get("items") else { return vec![] };
    l.iter().map(|i| Kept { id: i.str("id").into(), key: i.str("key").into(), status: i.str("status").into(), bytes: if let Some(Json::Num(n)) = i.get("bytes") { *n as u64 } else { 0 }, error: i.str("error").into() }).collect()
}

pub fn list() -> Result<Vec<Kept>, No> {
    call("GET", "/api/locker", "").map(|j| items(&j))
}

/// Have the server fetch this film. Its name there.
pub fn put(key: &str, film: &str, page: &str, title: &str) -> Result<String, No> {
    let q = archive::quote;
    let j = call("POST", "/api/locker", &format!("{{\"items\":[{{\"key\":{},\"url\":{},\"referer\":{},\"title\":{}}}]}}", q(key), q(film), q(page), q(title)))?;
    match items(&j).into_iter().next() {
        // Its names are plain hex; anything else has no business in an address.
        Some(k) if k.error.is_empty() && !k.id.is_empty() && k.id.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(k.id),
        Some(k) => Err(No::Said(k.error)),
        None => Err(No::Old),
    }
}

pub fn drop(id: &str) -> bool {
    matches!(call("DELETE", &format!("/api/locker/{id}"), ""), Ok(_) | Err(No::Old))
}

// ---- the opening of each film, kept here encrypted, so it plays at once

/// The first bytes, and the index when it stands at the end: what a player reads before it can show anything.
pub struct Opening {
    pub total: u64,
    pub head: Vec<u8>,
    pub from: u64,
    pub tail: Vec<u8>,
}
const HEAD: u64 = 3 << 20;

fn opening_file(id: &str) -> std::path::PathBuf {
    super::private::dir().join(format!("{id}.open"))
}

pub fn has_opening(id: &str) -> bool {
    opening_file(id).is_file()
}

pub fn drop_opening(id: &str) {
    let _ = std::fs::remove_file(opening_file(id));
}

fn part(id: &str, a: u64, z: u64) -> Option<(u64, Vec<u8>)> {
    let film = address(id);
    let mut total = 0;
    let mut body = vec![];
    net::stream("GET", &film, &format!("Accept-Encoding: identity\r\nRange: bytes={a}-{z}\r\n{}", sign(&film)), b"", None, OFF, &mut String::new(), &mut |status, _, head, b| {
        if status != 206 {
            return Err("refused".into());
        }
        if total == 0 {
            let l = head.lines().filter_map(|l| l.split_once(':')).find(|l| l.0.eq_ignore_ascii_case("content-range"));
            total = l.and_then(|l| l.1.rsplit('/').next()?.trim().parse().ok()).ok_or("no length")?;
        }
        body.extend_from_slice(b);
        Ok(())
    })
    .ok()?;
    Some((total, body))
}

/// Fetch and keep a film's opening.
pub fn keep_opening(id: &str) -> bool {
    let kept = (|| {
        let (total, mut head) = part(id, 0, HEAD - 1)?;
        let (mut from, mut tail) = (total, vec![]);
        match crate::site::index_at(&head, total) {
            Some((at, _)) if at >= head.len() as u64 && total - at < 24 << 20 => (from, tail) = (at, part(id, at, total - 1)?.1),
            // A long index in front: all of it, and a little of the film.
            Some((at, n)) if at + n > head.len() as u64 && at < head.len() as u64 && n < 24 << 20 => {
                let more = part(id, head.len() as u64, (at + n + HEAD / 2).min(total) - 1)?.1;
                head.extend(more);
            }
            _ => {}
        }
        let mut b = vec![];
        for n in [total, head.len() as u64, from] {
            b.extend(n.to_le_bytes());
        }
        b.extend(head);
        b.extend(tail);
        std::fs::write(opening_file(id), archive::sealed(&b, false)?).ok()
    })();
    kept.is_some()
}

/// The kept opening of the film at this address.
pub fn opening(film: &str) -> Option<Opening> {
    let id = film.strip_prefix(&address(""))?;
    if !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let b = archive::sealed(&std::fs::read(opening_file(id)).ok()?, true)?;
    let n = |i: usize| b.get(i * 8..i * 8 + 8).and_then(|x| x.try_into().ok()).map(u64::from_le_bytes);
    let (total, len, from) = (n(0)?, n(1)? as usize, n(2)?);
    let o = Opening { total, head: b.get(24..24 + len)?.to_vec(), from, tail: b[24 + len..].to_vec() };
    (o.from + o.tail.len() as u64 == total && o.head.len() as u64 <= o.from).then_some(o)
}
