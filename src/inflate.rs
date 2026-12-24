//! Unpacks gzip, zlib and bare deflate. Windows does this for downloads it asked for; this is for what comes squeezed unasked.

struct Bits<'a> { b: &'a [u8], at: usize, hold: u32, n: u32 }

impl Bits<'_> {
    fn take(&mut self, n: u32) -> Option<u32> {
        while self.n < n {
            self.hold |= (*self.b.get(self.at)? as u32) << self.n;
            self.at += 1;
            self.n += 8;
        }
        let v = self.hold & ((1u32 << n) - 1);
        self.hold >>= n;
        self.n -= n;
        Some(v)
    }
}

/// How many codes there are of each length, and what they stand for, in order.
struct Codes { count: [u16; 16], of: Vec<u16> }

impl Codes {
    fn new(len: &[u8]) -> Option<Codes> {
        let mut count = [0u16; 16];
        for &l in len { count[l as usize] += 1; }
        count[0] = 0;
        let mut left = 1i32;
        for c in &count[1..] {
            left = left * 2 - *c as i32;
            if left < 0 { return None; }
        }
        let mut next = [0usize; 16];
        for i in 1..15 { next[i + 1] = next[i] + count[i] as usize; }
        let mut of = vec![0; len.len()];
        for (s, &l) in len.iter().enumerate().filter(|x| *x.1 > 0) { of[next[l as usize]] = s as u16; next[l as usize] += 1; }
        Some(Codes { count, of })
    }
    fn read(&self, b: &mut Bits) -> Option<u16> {
        let (mut code, mut first, mut at) = (0i32, 0i32, 0i32);
        for c in &self.count[1..] {
            code |= b.take(1)? as i32;
            let c = *c as i32;
            if code - c < first { return self.of.get((at + code - first) as usize).copied(); }
            at += c;
            first = (first + c) << 1;
            code <<= 1;
        }
        None
    }
}

const LEN: [(u16, u8); 29] = [(3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0)];
const FAR: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

fn raw(b: &[u8], max: usize) -> Option<(Vec<u8>, usize)> {
    let mut s = Bits { b, at: 0, hold: 0, n: 0 };
    let mut out: Vec<u8> = Vec::with_capacity(b.len().saturating_mul(4).min(max));
    loop {
        let last = s.take(1)? == 1;
        let (lit, dist) = match s.take(2)? {
            0 => {
                // Bytes as they are, starting on a whole byte.
                s.at -= (s.n / 8) as usize;
                (s.hold, s.n) = (0, 0);
                let h = b.get(s.at..s.at + 4)?;
                let n = u16::from_le_bytes([h[0], h[1]]) as usize;
                if n != !u16::from_le_bytes([h[2], h[3]]) as usize { return None; }
                out.extend_from_slice(b.get(s.at + 4..s.at + 4 + n)?);
                s.at += 4 + n;
                if out.len() > max { return None; }
                if last { return Some((out, s.at)); }
                continue;
            }
            1 => {
                let l: Vec<u8> = (0..288).map(|i| match i { 0..=143 => 8, 144..=255 => 9, 256..=279 => 7, _ => 8 }).collect();
                (Codes::new(&l)?, Codes::new(&[5; 30])?)
            }
            2 => {
                let (nl, nd, nc) = (s.take(5)? as usize + 257, s.take(5)? as usize + 1, s.take(4)? as usize + 4);
                let mut l = [0u8; 19];
                for &i in &ORDER[..nc] { l[i] = s.take(3)? as u8; }
                let c = Codes::new(&l)?;
                let mut all: Vec<u8> = vec![];
                while all.len() < nl + nd {
                    let (v, n) = match c.read(&mut s)? {
                        16 => (*all.last()?, 3 + s.take(2)?),
                        17 => (0, 3 + s.take(3)?),
                        18 => (0, 11 + s.take(7)?),
                        v => (v as u8, 1),
                    };
                    all.resize(all.len() + n as usize, v);
                }
                if all.len() > nl + nd { return None; }
                (Codes::new(&all[..nl])?, Codes::new(&all[nl..])?)
            }
            _ => return None,
        };
        loop {
            match lit.read(&mut s)? {
                v @ 0..=255 => out.push(v as u8),
                256 => break,
                v => {
                    let (base, more) = *LEN.get(v as usize - 257)?;
                    let n = base as usize + s.take(more as u32)? as usize;
                    let d = dist.read(&mut s)? as usize;
                    let far = *FAR.get(d)? as usize + s.take(d.saturating_sub(2) as u32 / 2)? as usize;
                    let from = out.len().checked_sub(far)?;
                    for i in from..from + n { out.push(out[i]); }
                }
            }
            if out.len() > max { return None; }
        }
        if last { return Some((out, s.at - (s.n / 8) as usize)); }
    }
}

/// Does this look squeezed with gzip?
pub fn gzipped(b: &[u8]) -> bool { b.starts_with(&[0x1f, 0x8b, 8]) }

/// Does this look like zlib, or like deflate rather than text?
pub fn looks(b: &[u8]) -> bool { zlib(b) || b.iter().take(64).any(|c| *c < 9 || (14..32).contains(c)) }

fn zlib(b: &[u8]) -> bool { b.len() > 2 && b[0] & 15 == 8 && (b[0] as u16 * 256 + b[1] as u16) % 31 == 0 && b[1] & 32 == 0 }

/// Open gzip (every part of it), zlib or bare deflate, up to `max` bytes. None when it's damaged or too big.
pub fn open(b: &[u8], max: usize) -> Option<Vec<u8>> {
    if !gzipped(b) {
        return if zlib(b) { raw(&b[2..], max).or_else(|| raw(b, max)) } else { raw(b, max) }.map(|x| x.0);
    }
    let (mut b, mut out) = (b, vec![]);
    while gzipped(b) {
        let f = *b.get(3)?;
        let mut at = 10;
        if f & 4 != 0 { at += 2 + u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]) as usize; }
        for bit in [8, 16] {
            if f & bit != 0 { at += b.get(at..)?.iter().position(|c| *c == 0)? + 1; }
        }
        if f & 2 != 0 { at += 2; }
        let (part, used) = raw(b.get(at..)?, max - out.len())?;
        out.extend(part);
        b = b.get(at + used + 8..).unwrap_or(&[]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opens_each_kind() {
        // From Python: b"wicked " * 5 + b"brass", as gzip, zlib and bare deflate.
        let bare = BARE;
        let want = [b"wicked ".repeat(5).as_slice(), b"brass"].concat();
        assert_eq!(open(bare, 999).unwrap(), want);
        assert_eq!(open(&[&[0x78, 0x9c], bare, &[0, 0, 0, 0]].concat(), 999).unwrap(), want);
        let gz = [&[0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3, b'a', 0], bare, &[0; 8]].concat();
        assert_eq!(open(&gz, 999).unwrap(), want);
        assert_eq!(open(&[gz.clone(), gz.clone()].concat(), 999).unwrap().len(), want.len() * 2);
        assert!(open(&gz, 10).is_none() && open(&gz[..20], 999).is_none());
        let stored = [1, 3, 0, 252, 255, b'a', b'b', b'c'];
        assert_eq!(open(&stored, 9).unwrap(), b"abc");
        for i in 0..bare.len() { let mut b = bare.to_vec(); b[i] ^= 0x55; let _ = open(&b, 999); }
    }
    const BARE: &[u8] = &[43, 207, 76, 206, 78, 77, 81, 40, 199, 67, 37, 21, 37, 22, 23, 3, 0];
}
