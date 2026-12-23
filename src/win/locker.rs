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

/// The film's name there, if this address is one of the locker's.
pub fn id(address: &str) -> Option<&str> {
    address.strip_prefix(&self::address("")).filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_hexdigit()))
}
