//! Getting things off a page: its videos, and whole branches of a site as a ZIM.

use super::bench::{folder, tidy_name};
use super::{load, net, wire};
use crate::site::{self, Found, Got, Made, Playlist, Reach};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const ICON: &[u8] = include_bytes!("icon48.png");

pub fn off(page: &str) -> u32 {
    if wire::mine(page) { 0 } else { net::NO_COOKIES }
}

/// Copy a video into Videos, exactly as the site serves it. `tell` hears how much has arrived.
pub fn video(address: &str, page: &str, tell: &dyn Fn(String)) -> Result<String, String> {
    let name = tidy_name(address);
    let name = name.rsplit_once('.').map_or(name.as_str(), |x| x.0);
    let f = video_into(address, page, &folder("Videos"), name, tell, &|| true)?;
    let size = std::fs::metadata(&f).map_or(0, |m| m.len());
    Ok(format!("Saved {} ({:.1} MB)", f.display(), size as f64 / 1048576.0))
}

/// The same, to a folder and name of the caller's choosing, for as long as `go` says so.
pub fn video_into(address: &str, page: &str, dir: &Path, base: &str, tell: &dyn Fn(String), go: &dyn Fn() -> bool) -> Result<PathBuf, String> {
    let _ = std::fs::create_dir_all(dir);
    let mut address = address.to_string();
    let get = |u: &str| net::exchange("GET", u, "", b"", Some(page), off(page), &mut String::new());
    if address.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().ends_with(".m3u8") {
        for _ in 0..3 {
            let r = get(&address)?;
            match site::playlist(&String::from_utf8_lossy(&r.body), &r.url) {
                Playlist::Best(u) => address = u,
                Playlist::No(why) => return Err(why.into()),
                Playlist::Pieces(p, end) => {
                    let out = free(dir, base, end);
                    let part = out.with_extension("part");
                    let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
                    let mut size = 0;
                    // Six pieces at a time, written in order.
                    for (i, six) in p.chunks(6).enumerate() {
                        if !go() {
                            let _ = std::fs::remove_file(&part);
                            return Err("Stopped.".into());
                        }
                        tell(format!("Video: piece {} of {} ({} MB)", i * 6, p.len(), size >> 20));
                        let got: Vec<_> = std::thread::scope(|s| {
                            let jobs: Vec<_> = six.iter().map(|u| s.spawn(|| get(u).ok().filter(|r| r.status < 300).or_else(|| get(u).ok().filter(|r| r.status < 300)))).collect();
                            jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
                        });
                        for g in got {
                            let Some(g) = g else {
                                let _ = std::fs::remove_file(&part);
                                return Err("The site stopped sending the video part way.".into());
                            };
                            size += g.body.len();
                            f.write_all(&g.body).map_err(|e| e.to_string())?;
                        }
                    }
                    drop(f);
                    std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
                    return Ok(out);
                }
            }
        }
        return Err("Its playlists only point at each other.".into());
    }
    let end = tidy_name(&address).rsplit_once('.').map_or("mp4".to_string(), |x| x.1.to_ascii_lowercase());
    let out = free(dir, base, if end.len() < 6 { &end } else { "mp4" });
    let part = out.with_extension("part");
    let mut f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let (mut size, mut said) = (0u64, 0u64);
    let r = net::stream("GET", &address, "", b"", Some(page), off(page), &mut String::new(), &mut |status, kind, head, bytes| {
        if status >= 400 || kind.contains("html") {
            return Err(format!("The site wouldn't hand over that video (status {status})."));
        }
        if !go() {
            return Err("Stopped.".into());
        }
        size += bytes.len() as u64;
        if size - said > 4 << 20 {
            said = size;
            let all = head.lines().filter_map(|l| l.split_once(':')).find(|l| l.0.trim().eq_ignore_ascii_case("content-length")).and_then(|l| l.1.trim().parse::<u64>().ok()).filter(|a| *a > 0);
            tell(match all {
                Some(a) => format!("Video: {} of {} ({}%)", site::weight(size), site::weight(a), size * 100 / a),
                None => format!("Video: {} so far", site::weight(size)),
            });
        }
        f.write_all(bytes).map_err(|e| e.to_string())
    });
    drop(f);
    match r {
        Ok(_) if size > 0 => {
            std::fs::rename(&part, &out).map_err(|e| e.to_string())?;
            Ok(out)
        }
        r => {
            let _ = std::fs::remove_file(&part);
            Err(r.err().unwrap_or("The video was empty.".into()))
        }
    }
}

/// A name in this folder that nothing has yet.
fn free(d: &Path, stem: &str, end: &str) -> PathBuf {
    (1..).map(|i| d.join(if i == 1 { format!("{stem}.{end}") } else { format!("{stem} ({i}).{end}") })).find(|p| !p.exists()).unwrap_or_default()
}

/// One fetch for the site mapper and the folder: unlogged, and pages decoded to UTF-8.
pub fn got(u: &str, page: &str) -> Option<Got> {
    let r = net::exchange("GET", u, net::ACCEPT, b"", None, off(page), &mut String::new()).ok()?;
    let body = if r.kind.contains("html") { load::to_html(&r)?.into_bytes() } else { r.body };
    Some(Got { url: r.url, kind: r.kind, status: r.status, body })
}

pub fn reach(up: Option<usize>, down: Option<usize>, start: &str) -> Reach {
    Reach { up, down, most: 2000, polite: !wire::mine(start) }
}

pub fn zim(pages: &[Found], films: bool, out: &Path, tell: &mut dyn FnMut(usize, usize) -> bool) -> Result<Made, String> {
    let page = pages.first().map_or(String::new(), |p| p.url.clone());
    site::fold(pages, films, &super::shelf::today(), ICON.to_vec(), out, &|u| got(u, &page), tell)
}

/// `pwb zim <address> <layers up|all> <layers down|all> <out.zim>`
pub fn command(a: &[String]) -> i32 {
    let [address, up, down, out] = a else {
        eprintln!("usage: pwb zim <address> <layers up|all> <layers down|all> <out.zim>");
        return 2;
    };
    wire::load_sites();
    let start = crate::url::from_typed(address);
    let mut pages = vec![];
    site::map(&start, &reach(up.parse().ok(), down.parse().ok(), &start), &|u| got(u, &start), &mut |f| {
        println!("{}{}  {}", "  ".repeat(f.layer), f.url, f.title);
        pages.push(f);
        true
    });
    match zim(&pages, false, Path::new(out), &mut |_, _| true) {
        Ok(m) => {
            println!("{} pages, {} files, {} missed, {} bytes", m.pages, m.files, m.missed, m.bytes);
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
