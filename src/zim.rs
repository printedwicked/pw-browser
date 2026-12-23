//! A ZIM writer (format 6.1, uncompressed clusters), laid out the way libzim's own creator does it, so Kiwix opens the
//! result. Content is written as it arrives; only the index stays in memory.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Result, Seek, SeekFrom, Write};
use std::path::Path;

const MIME_ROOM: usize = 32768;
const CLUSTER: usize = 2 << 20;

struct Dirent {
    ns: u8,
    path: String,
    title: String,
    what: What,
}

enum What {
    /// mime, cluster, blob
    Item(u16, u32, u32),
    To(u8, String),
}

pub struct Zim {
    f: File,
    pos: u64,
    mimes: Vec<String>,
    entries: Vec<Dirent>,
    known: HashSet<(u8, String)>,
    clusters: Vec<u64>,
    open: Vec<Vec<u8>>,
    size: usize,
}

impl Zim {
    pub fn create(path: &Path) -> Result<Zim> {
        let mut f = File::options().read(true).write(true).create(true).truncate(true).open(path)?;
        f.write_all(&vec![0u8; 80 + MIME_ROOM])?;
        Ok(Zim { f, pos: (80 + MIME_ROOM) as u64, mimes: vec![], entries: vec![], known: HashSet::new(), clusters: vec![], open: vec![], size: 0 })
    }

    pub fn has(&self, path: &str) -> bool {
        self.known.contains(&(b'C', path.to_string()))
    }

    pub fn add(&mut self, path: &str, title: &str, mime: &str, data: Vec<u8>) -> Result<()> {
        self.put(b'C', path, title, mime, data)
    }

    fn put(&mut self, ns: u8, path: &str, title: &str, mime: &str, data: Vec<u8>) -> Result<()> {
        if !self.known.insert((ns, path.to_string())) {
            return Ok(());
        }
        let m = match self.mimes.iter().position(|m| m == mime) {
            Some(i) => i,
            None => {
                self.mimes.push(mime.to_string());
                self.mimes.len() - 1
            }
        };
        self.size += data.len();
        self.entries.push(Dirent { ns, path: path.into(), title: title.replace('\0', ""), what: What::Item(m as u16, self.clusters.len() as u32, self.open.len() as u32) });
        self.open.push(data);
        if self.size >= CLUSTER {
            self.flush()?;
        }
        Ok(())
    }

    fn write(&mut self, b: &[u8]) -> Result<()> {
        self.pos += b.len() as u64;
        self.f.write_all(b)
    }

    fn flush(&mut self) -> Result<()> {
        if self.open.is_empty() {
            return Ok(());
        }
        let blobs = std::mem::take(&mut self.open);
        self.clusters.push(self.pos);
        // 1: stored as it is. 0x10: 8-byte offsets, for clusters past 4 GB.
        let table = blobs.len() + 1;
        let long = self.size as u64 + table as u64 * 8 > u32::MAX as u64;
        let width = if long { 8 } else { 4 };
        let mut at = (table * width) as u64;
        let mut head = vec![if long { 0x11 } else { 1u8 }];
        for i in 0..table {
            head.extend_from_slice(&at.to_le_bytes()[..width]);
            at += blobs.get(i).map_or(0, |b| b.len() as u64);
        }
        self.write(&head)?;
        for b in blobs {
            self.write(&b)?;
        }
        self.size = 0;
        Ok(())
    }

    /// Write the index and close the file. `main` is the path of the page it opens on; `day` is YYYY-MM-DD.
    pub fn finish(mut self, main: &str, title: &str, about: &str, name: &str, day: &str, icon: Vec<u8>) -> Result<u64> {
        let mut counts: HashMap<u16, usize> = HashMap::new();
        for e in &self.entries {
            if let What::Item(m, ..) = e.what {
                *counts.entry(m).or_insert(0) += 1;
            }
        }
        let mut counter: Vec<String> = counts.iter().map(|(m, n)| format!("{}={n}", self.mimes[*m as usize])).collect();
        counter.sort();
        let short: String = about.chars().take(80).collect();
        for (k, v) in [("Title", title), ("Description", &short), ("Language", "eng"), ("Creator", name), ("Publisher", "pwb"), ("Name", name), ("Date", day), ("Counter", &counter.join(";"))] {
            self.put(b'M', k, "", "text/plain", v.as_bytes().to_vec())?;
        }
        self.put(b'M', "Illustration_48x48@1", "", "image/png", icon)?;
        self.known.insert((b'W', "mainPage".into()));
        self.entries.push(Dirent { ns: b'W', path: "mainPage".into(), title: String::new(), what: What::To(b'C', main.into()) });

        // The title lists are entries too, and their contents are positions in the finished path order: add them empty
        // to fix the order, then fill them in.
        let listing = b"application/octet-stream+zimlisting";
        self.flush()?;
        let html = self.mimes.iter().position(|m| m == "text/html").map(|i| i as u16);
        let m = self.mimes.len() as u16;
        self.mimes.push(String::from_utf8_lossy(listing).into_owned());
        let c = self.clusters.len() as u32;
        for (i, v) in ["v0", "v1"].iter().enumerate() {
            self.entries.push(Dirent { ns: b'X', path: format!("listing/titleOrdered/{v}"), title: String::new(), what: What::Item(m, c, i as u32) });
        }
        self.entries.sort_by(|a, b| (a.ns, a.path.as_bytes()).cmp(&(b.ns, b.path.as_bytes())));
        let place: HashMap<(u8, &str), u32> = self.entries.iter().enumerate().map(|(i, e)| ((e.ns, e.path.as_str()), i as u32)).collect();
        let shown = |e: &Dirent| if e.title.is_empty() { e.path.clone() } else { e.title.clone() };
        let mut order: Vec<u32> = (0..self.entries.len() as u32).collect();
        order.sort_by_cached_key(|&i| {
            let e = &self.entries[i as usize];
            (e.ns, shown(e).into_bytes(), i)
        });
        let bytes = |v: &mut dyn Iterator<Item = u32>| v.flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>();
        let v0 = bytes(&mut order.iter().copied());
        let v1 = bytes(&mut order.iter().copied().filter(|&i| {
            let e = &self.entries[i as usize];
            e.ns == b'C' && matches!(e.what, What::Item(m, ..) if Some(m) == html)
        }));
        let mut dirents: Vec<Vec<u8>> = vec![];
        for e in &self.entries {
            let mut d = vec![];
            match &e.what {
                What::Item(m, c, b) => {
                    d.extend(m.to_le_bytes());
                    d.extend([0, e.ns]);
                    d.extend([0; 4]);
                    d.extend(c.to_le_bytes());
                    d.extend(b.to_le_bytes());
                }
                What::To(ns, p) => {
                    d.extend(0xffffu16.to_le_bytes());
                    d.extend([0, e.ns]);
                    d.extend([0; 4]);
                    d.extend(place.get(&(*ns, p.as_str())).copied().unwrap_or(0).to_le_bytes());
                }
            }
            d.extend(e.path.as_bytes());
            d.push(0);
            d.extend(e.title.as_bytes());
            d.push(0);
            dirents.push(d);
        }
        let main_at = place.get(&(b'W', "mainPage")).copied().unwrap_or(u32::MAX);
        let count = self.entries.len() as u32;
        self.size = v0.len() + v1.len();
        self.open = vec![v0.clone(), v1];
        self.flush()?;
        let mut spots = vec![];
        for d in dirents {
            spots.extend(self.pos.to_le_bytes());
            self.write(&d)?;
        }
        while self.pos % 8 != 0 {
            self.write(&[0])?;
        }
        let paths = self.pos;
        self.write(&spots)?;
        let titles = self.pos;
        self.write(&v0)?;
        while self.pos % 8 != 0 {
            self.write(&[0])?;
        }
        let clusters = self.pos;
        let table: Vec<u8> = self.clusters.iter().flat_map(|c| c.to_le_bytes()).collect();
        self.write(&table)?;
        let end = self.pos;
        let mut head = vec![];
        head.extend(72173914u32.to_le_bytes());
        head.extend(6u16.to_le_bytes());
        head.extend(1u16.to_le_bytes());
        head.extend(md5(&mut format!("{name}{title}{day}{end}{count}").as_bytes())?);
        head.extend(count.to_le_bytes());
        head.extend((self.clusters.len() as u32).to_le_bytes());
        for v in [paths, titles, clusters, 80] {
            head.extend(v.to_le_bytes());
        }
        head.extend(main_at.to_le_bytes());
        head.extend(u32::MAX.to_le_bytes());
        head.extend(end.to_le_bytes());
        for m in &self.mimes {
            head.extend(m.as_bytes());
            head.push(0);
        }
        head.push(0);
        if head.len() > 80 + MIME_ROOM {
            return Err(std::io::Error::other("too many kinds of file"));
        }
        self.f.seek(SeekFrom::Start(0))?;
        self.f.write_all(&head)?;
        self.f.seek(SeekFrom::Start(0))?;
        let sum = md5(&mut self.f)?;
        self.f.seek(SeekFrom::End(0))?;
        self.f.write_all(&sum)?;
        self.f.sync_all()?;
        Ok(end + 16)
    }
}

/// The checksum the format asks for.
pub fn md5(r: &mut dyn Read) -> Result<[u8; 16]> {
    const S: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let k: Vec<u32> = (1..=64).map(|i| ((i as f64).sin().abs() * 4294967296.0) as u32).collect();
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut block = |b: &[u8]| {
        let w: Vec<u32> = b.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), 7 * i % 16),
            };
            let t = a.wrapping_add(f).wrapping_add(k[i]).wrapping_add(w[g]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(t.rotate_left(S[i / 16][i % 4])));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d]) {
            *x = x.wrapping_add(y);
        }
    };
    let (mut buf, mut have, mut total) = (vec![0u8; 1 << 20], 0usize, 0u64);
    loop {
        let n = r.read(&mut buf[have..])?;
        total += n as u64;
        have += n;
        let whole = have / 64 * 64;
        buf[..whole].chunks(64).for_each(&mut block);
        buf.copy_within(whole..have, 0);
        have -= whole;
        if n == 0 {
            break;
        }
    }
    let mut tail = buf[..have].to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend((total * 8).to_le_bytes());
    tail.chunks(64).for_each(&mut block);
    let mut out = [0; 16];
    for (o, v) in out.chunks_mut(4).zip(h) {
        o.copy_from_slice(&v.to_le_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn md5_matches_the_standard() {
        let hex = |s: &str| super::md5(&mut s.as_bytes()).unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex("abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hex("12345678901234567890123456789012345678901234567890123456789012345678901234567890"), "57edf4a22be3c955ac49da2e2107b67a");
    }
}
