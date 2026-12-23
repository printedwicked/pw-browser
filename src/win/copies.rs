//! Locker films kept on this computer too, whole and encrypted for this Windows sign-in. The player reads only from
//! here: what isn't here yet is fetched first, from the place it's playing, and the rest follows in the background.

use super::{archive, locker, net, private};
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(dir: *const u16, free: *mut u64, total: *mut u64, all: *mut u64) -> i32;
    fn DeviceIoControl(f: *mut std::ffi::c_void, code: u32, a: *const u8, n: u32, b: *mut u8, m: u32, got: *mut u32, o: *mut u8) -> i32;
}

/// Each piece is encrypted by itself, in a slot with room for what that adds.
pub const PIECE: u64 = 1 << 20;
const SLOT: u64 = PIECE + 4096;
const TOP: u64 = 4096;
const MARK: &[u8; 8] = b"pwbfilm1";

fn path(id: &str) -> PathBuf {
    private::dir().join(format!("{id}.film"))
}

pub struct Copy {
    f: File,
    pub total: u64,
}

impl Copy {
    pub fn at(id: &str) -> Option<Copy> {
        let f = File::options().read(true).write(true).open(path(id)).ok()?;
        let mut b = [0u8; 16];
        f.seek_read(&mut b, 0).ok().filter(|n| *n == 16 && &b[..8] == MARK)?;
        Some(Copy { f, total: u64::from_le_bytes(b[8..].try_into().ok()?) })
    }

    fn make(id: &str, total: u64) -> Option<Copy> {
        use std::os::windows::io::AsRawHandle;
        let f = File::options().read(true).write(true).create(true).truncate(true).open(path(id)).ok()?;
        // Sparse: a piece near the end doesn't have to wait for zeros to be written up to it.
        unsafe { DeviceIoControl(f.as_raw_handle() as _, 0x0009_00C4, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut 0, std::ptr::null_mut()) };
        f.seek_write(&[&MARK[..], &total.to_le_bytes(), &[0; 8]].concat(), 0).ok()?;
        Some(Copy { f, total })
    }

    fn pieces(&self) -> u64 {
        self.total.div_ceil(PIECE)
    }

    fn size(&self, n: u64) -> usize {
        PIECE.min(self.total - n * PIECE) as usize
    }

    fn len(&self, n: u64) -> usize {
        let mut b = [0u8; 4];
        match self.f.seek_read(&mut b, TOP + n * SLOT) {
            Ok(4) => u32::from_le_bytes(b) as usize,
            _ => 0,
        }
    }

    pub fn get(&self, n: u64) -> Option<Vec<u8>> {
        let len = self.len(n);
        if len == 0 || len as u64 > SLOT - 4 {
            return None;
        }
        let (mut b, mut at) = (vec![0; len], 0);
        while at < len {
            at += self.f.seek_read(&mut b[at..], TOP + n * SLOT + 4 + at as u64).ok().filter(|g| *g > 0)?;
        }
        match archive::sealed(&b, true) {
            Some(b) if b.len() == self.size(n) => Some(b),
            // Damaged: it is fetched again.
            _ => {
                let _ = self.f.seek_write(&[0; 4], TOP + n * SLOT);
                None
            }
        }
    }

    fn put(&self, n: u64, data: &[u8]) -> Option<()> {
        let b = archive::sealed(data, false).filter(|b| (b.len() as u64) < SLOT - 4)?;
        let at = TOP + n * SLOT;
        let mut done = 0;
        while done < b.len() {
            done += self.f.seek_write(&b[done..], at + 4 + done as u64).ok().filter(|g| *g > 0)?;
        }
        // Last, so a piece cut short doesn't count.
        self.f.seek_write(&(b.len() as u32).to_le_bytes(), at).ok().map(|_| ())
    }

    fn missing(&self, from: u64) -> Option<u64> {
        (from..self.pieces()).chain(0..from.min(self.pieces())).find(|n| self.len(*n) == 0)
    }

    pub fn whole(&self) -> bool {
        let mut b = [0u8; 1];
        self.f.seek_read(&mut b, 16).is_ok_and(|n| n == 1) && b[0] == 1
    }
}

/// What the player is at: film, piece, and when it asked.
static WANT: Mutex<Option<(String, u64, Instant)>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static KICK: AtomicBool = AtomicBool::new(false);
/// The film being fetched, and how far it is, in hundredths.
static NOW: Mutex<(String, u64)> = Mutex::new((String::new(), 0));

fn wanted() -> Option<(String, u64)> {
    let w = WANT.lock().ok()?;
    w.as_ref().filter(|w| w.2.elapsed() < Duration::from_secs(60)).map(|w| (w.0.clone(), w.1))
}

/// The piece, as soon as it is here.
pub fn piece(id: &str, n: u64) -> Option<(u64, Vec<u8>)> {
    let start = Instant::now();
    let mut copy = None;
    while private::on() && start.elapsed() < Duration::from_secs(120) {
        if let Ok(mut w) = WANT.lock() {
            *w = Some((id.into(), n, Instant::now()));
        }
        copy = copy.or_else(|| Copy::at(id));
        if let Some(c) = &copy {
            if n >= c.pieces() {
                return Some((c.total, vec![]));
            }
            if let Some(b) = c.get(n) {
                if !c.whole() {
                    go();
                }
                return Some((c.total, b));
            }
        }
        go();
        std::thread::sleep(Duration::from_millis(15));
    }
    None
}

/// Start fetching, or have another look at once.
pub fn go() {
    if BUSY.swap(true, SeqCst) {
        KICK.store(true, SeqCst);
        return;
    }
    std::thread::spawn(|| {
        let (mut skip, mut bad): (Vec<String>, u32) = (vec![], 0);
        while private::on() {
            let Some((id, from)) = next(&skip) else { break };
            if run(&id, from) > 0 {
                bad = 0;
                continue;
            }
            bad += 1;
            let asked = wanted().is_some_and(|w| w.0 == id);
            if !asked {
                skip.push(id);
            }
            // Locked, away, or not signed in: not again at once.
            KICK.store(false, SeqCst);
            for _ in 0..if asked { 10 } else if bad >= 3 { 300 } else { 0 } {
                if !private::on() || !asked && KICK.swap(false, SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            if bad >= 3 {
                skip.clear();
            }
        }
        if let Ok(mut n) = NOW.lock() {
            n.0.clear();
        }
        BUSY.store(false, SeqCst);
    });
}

/// What to fetch: first what the player lacks, from where it is on; then every other film.
fn next(skip: &[String]) -> Option<(String, u64)> {
    let look = |id: &str, from: u64| match Copy::at(id) {
        None => Some(from),
        Some(c) if c.whole() => None,
        Some(c) => c.missing(from).or_else(|| {
            let _ = c.f.seek_write(&[1], 16);
            None
        }),
    };
    if let Some((id, n)) = wanted().filter(|_| room() > 5 << 30) {
        if let Some(n) = look(&id, n) {
            return Some((id, n));
        }
    }
    if !private::copying() || room() < 50 << 30 {
        return None;
    }
    private::films().into_iter().filter(|id| !skip.contains(id)).find_map(|id| look(&id, 0).map(|n| (id, n)))
}

/// Fetch from this piece on, until one that's here already or something more pressing. How many came.
fn run(id: &str, from: u64) -> u64 {
    let film = locker::address(id);
    let (mut copy, mut buf, mut n, mut got) = (Copy::at(id), Vec::with_capacity(PIECE as usize), from, 0);
    let ask = format!("Accept-Encoding: identity\r\nRange: bytes={}-\r\n{}", from * PIECE, locker::sign(&film));
    let _ = net::stream("GET", &film, &ask, b"", None, archive::OFF, &mut String::new(), &mut |status, _, head, mut b| {
        let stop = || String::from("enough");
        if status != 206 {
            return Err(stop());
        }
        if copy.is_none() {
            let l = head.lines().filter_map(|l| l.split_once(':')).find(|l| l.0.eq_ignore_ascii_case("content-range"));
            let total = l.and_then(|l| l.1.rsplit('/').next()?.trim().parse().ok()).filter(|t| *t > 0).ok_or_else(stop)?;
            copy = Copy::make(id, total);
        }
        let c = copy.as_ref().ok_or_else(stop)?;
        while !b.is_empty() {
            let take = (c.size(n) - buf.len()).min(b.len());
            buf.extend_from_slice(&b[..take]);
            b = &b[take..];
            if buf.len() < c.size(n) {
                break;
            }
            c.put(n, &buf).ok_or_else(stop)?;
            buf.clear();
            (n, got) = (n + 1, got + 1);
            if let Ok(mut now) = NOW.lock() {
                *now = (id.into(), n * 100 / c.pieces());
            }
            let pressing = wanted().is_some_and(|(w, at)| if w == id { (at < n || at > n + 8) && at < c.pieces() && c.len(at) == 0 } else { !Copy::at(&w).is_some_and(|c| c.whole()) });
            if n >= c.pieces() || c.len(n) > 0 || pressing || !private::on() || got % 64 == 0 && room() < 5 << 30 {
                return Err(stop());
            }
        }
        Ok(())
    });
    got
}

fn room() -> u64 {
    let mut free = 0;
    let dir = super::ffi::wide(&private::dir().display().to_string());
    unsafe { GetDiskFreeSpaceExW(dir.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    free
}

pub fn drop(id: &str) {
    let _ = std::fs::remove_file(path(id));
}

/// Remove every copy here. The locker keeps the films.
pub fn clear() {
    for f in std::fs::read_dir(private::dir()).into_iter().flatten().flatten() {
        if f.path().extension().is_some_and(|e| e == "film" || e == "open") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// For the Status page: how many are here whole, their size, and what's coming.
pub fn line() -> String {
    let films = private::films();
    let here: Vec<u64> = films.iter().filter_map(|id| Copy::at(id)).filter(|c| c.whole()).map(|c| c.total).collect();
    if !private::copying() {
        return "Videos play from the archive, so they may wait for the network. <a href='about:status?copies=on'>Keep full copies on this computer too</a>".into();
    }
    let now = NOW.lock().map(|n| n.clone()).unwrap_or_default();
    let now = if room() < 50 << 30 { " Paused: less than 50 GB is free here.".into() } else if now.0.is_empty() { String::new() } else { format!(" One is coming now, {}%.", now.1) };
    format!("Copied to this computer, encrypted: {} of {}, {}.{now} Those play without the network. <a href='about:status?copies=off'>Remove the copies</a>", here.len(), films.len(), crate::site::weight(here.iter().sum()))
}
