//! Brotli, the squeezing much of the web is sent in (RFC 7932). Windows' own downloader only opens gzip, and some sites send
//! Brotli whether or not it was asked for.

/// The words both ends know by heart: the RFC's appendix A.
static WORDS: &[u8; 122784] = include_bytes!("brotli.bin");
/// How many words there are of each length, as a power of two.
const WORD_BITS: [u8; 25] = [0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5];
/// What goes in front of a word, what happens to it (0-9: that many letters off its end, 10: a capital first, 11: all capitals,
/// 12-20: letters off its front), and what follows it.
#[rustfmt::skip]
static CHANGES: [(&[u8], u8, &[u8]); 121] = [
    (b"", 0, b""), (b"", 0, b" "), (b" ", 0, b" "), (b"", 12, b""), (b"", 10, b" "), (b"", 0, b" the "), (b" ", 0, b""), (b"s ", 0, b" "),
    (b"", 0, b" of "), (b"", 10, b""), (b"", 0, b" and "), (b"", 13, b""), (b"", 1, b""), (b", ", 0, b" "), (b"", 0, b", "), (b" ", 10, b" "),
    (b"", 0, b" in "), (b"", 0, b" to "), (b"e ", 0, b" "), (b"", 0, b"\""), (b"", 0, b"."), (b"", 0, b"\">"), (b"", 0, b"\n"), (b"", 3, b""),
    (b"", 0, b"]"), (b"", 0, b" for "), (b"", 14, b""), (b"", 2, b""), (b"", 0, b" a "), (b"", 0, b" that "), (b" ", 10, b""), (b"", 0, b". "),
    (b".", 0, b""), (b" ", 0, b", "), (b"", 15, b""), (b"", 0, b" with "), (b"", 0, b"'"), (b"", 0, b" from "), (b"", 0, b" by "), (b"", 16, b""),
    (b"", 17, b""), (b" the ", 0, b""), (b"", 4, b""), (b"", 0, b". The "), (b"", 11, b""), (b"", 0, b" on "), (b"", 0, b" as "), (b"", 0, b" is "),
    (b"", 7, b""), (b"", 1, b"ing "), (b"", 0, b"\n\t"), (b"", 0, b":"), (b" ", 0, b". "), (b"", 0, b"ed "), (b"", 20, b""), (b"", 18, b""),
    (b"", 6, b""), (b"", 0, b"("), (b"", 10, b", "), (b"", 8, b""), (b"", 0, b" at "), (b"", 0, b"ly "), (b" the ", 0, b" of "), (b"", 5, b""),
    (b"", 9, b""), (b" ", 10, b", "), (b"", 10, b"\""), (b".", 0, b"("), (b"", 11, b" "), (b"", 10, b"\">"), (b"", 0, b"=\""), (b" ", 0, b"."),
    (b".com/", 0, b""), (b" the ", 0, b" of the "), (b"", 10, b"'"), (b"", 0, b". This "), (b"", 0, b","), (b".", 0, b" "), (b"", 10, b"("),
    (b"", 10, b"."), (b"", 0, b" not "), (b" ", 0, b"=\""), (b"", 0, b"er "), (b" ", 11, b" "), (b"", 0, b"al "), (b" ", 11, b""), (b"", 0, b"='"),
    (b"", 11, b"\""), (b"", 10, b". "), (b" ", 0, b"("), (b"", 0, b"ful "), (b" ", 10, b". "), (b"", 0, b"ive "), (b"", 0, b"less "), (b"", 11, b"'"),
    (b"", 0, b"est "), (b" ", 10, b"."), (b"", 11, b"\">"), (b" ", 0, b"='"), (b"", 10, b","), (b"", 0, b"ize "), (b"", 11, b"."),
    (b"\xc2\xa0", 0, b""), (b" ", 0, b","), (b"", 10, b"=\""), (b"", 11, b"=\""), (b"", 0, b"ous "), (b"", 11, b", "), (b"", 10, b"='"),
    (b" ", 10, b","), (b" ", 11, b"=\""), (b" ", 11, b", "), (b"", 11, b","), (b"", 11, b"("), (b"", 11, b". "), (b" ", 11, b"."), (b"", 11, b"='"),
    (b" ", 11, b". "), (b" ", 10, b"=\""), (b" ", 11, b"='"), (b" ", 10, b"='"),
];
/// For text: what the last letter, and the one before, say about the next.
#[rustfmt::skip]
static LAST: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    8, 12, 16, 12, 12, 20, 12, 16, 24, 28, 12, 12, 32, 12, 36, 12, 44, 44, 44, 44, 44, 44, 44, 44, 44, 44, 32, 32, 24, 40, 28, 12,
    12, 48, 52, 52, 52, 48, 52, 52, 52, 48, 52, 52, 52, 52, 52, 48, 52, 52, 52, 52, 52, 48, 52, 52, 52, 52, 52, 24, 12, 28, 12, 12,
    12, 56, 60, 60, 60, 56, 60, 60, 60, 56, 60, 60, 60, 60, 60, 56, 60, 60, 60, 60, 60, 56, 60, 60, 60, 60, 60, 24, 12, 28, 12, 0,
    0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1,
    0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1,
    2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3,
    2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3,
];
#[rustfmt::skip]
static BEFORE: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1,
    1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1,
    1, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 1, 1, 1, 1, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
];

/// Smallest value and extra bits of each code: letters to insert, letters to copy, and how long a block lasts.
#[rustfmt::skip]
const INSERT: [(u32, u32); 24] = [(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 1), (8, 1), (10, 2), (14, 2), (18, 3), (26, 3), (34, 4), (50, 4), (66, 5), (98, 5), (130, 6), (194, 7), (322, 8), (578, 9), (1090, 10), (2114, 12), (6210, 14), (22594, 24)];
#[rustfmt::skip]
const COPY: [(u32, u32); 24] = [(2, 0), (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 1), (12, 1), (14, 2), (18, 2), (22, 3), (30, 3), (38, 4), (54, 4), (70, 5), (102, 5), (134, 6), (198, 7), (326, 8), (582, 9), (1094, 10), (2118, 24)];
#[rustfmt::skip]
const LASTS: [(u32, u32); 26] = [(1, 2), (5, 2), (9, 2), (13, 2), (17, 3), (25, 3), (33, 3), (41, 3), (49, 4), (65, 4), (81, 4), (97, 4), (113, 5), (145, 5), (177, 5), (209, 5), (241, 6), (305, 6), (369, 7), (497, 8), (753, 9), (1265, 10), (2289, 11), (4337, 12), (8433, 13), (16625, 24)];

struct Bits<'a> {
    b: &'a [u8],
    at: usize,
    held: u64,
    n: u32,
}

impl Bits<'_> {
    /// Past the end it gives noughts; `take` notices.
    fn fill(&mut self) {
        while self.n <= 56 {
            self.held |= (self.b.get(self.at).copied().unwrap_or(0) as u64) << self.n;
            self.at += 1;
            self.n += 8;
        }
    }

    fn skip(&mut self, n: u32) -> Option<()> {
        self.held >>= n;
        self.n -= n;
        // Nothing real is left in hand once more has been used than there was.
        (self.at * 8 - self.n as usize <= self.b.len() * 8).then_some(())
    }

    fn take(&mut self, n: u32) -> Option<u32> {
        self.fill();
        let v = (self.held & ((1 << n) - 1)) as u32;
        self.skip(n)?;
        Some(v)
    }

    /// Move to a whole byte; the bits passed over must be nought.
    fn whole(&mut self) -> Option<usize> {
        let odd = self.n % 8;
        (self.take(odd)? == 0).then(|| self.at - self.n as usize / 8)
    }

    fn go(&mut self, at: usize) {
        (self.at, self.held, self.n) = (at, 0, 0);
    }

    /// 1 to 256, small ones in few bits.
    fn small(&mut self) -> Option<usize> {
        if self.take(1)? == 0 {
            return Some(1);
        }
        let n = self.take(3)?;
        Some(1 + (1 << n) + self.take(n)? as usize)
    }

    fn ranged(&mut self, (base, n): (u32, u32)) -> Option<u32> {
        Some(base + self.take(n)?)
    }
}

const QUICK: u32 = 9;

/// A prefix code: short codes are looked up, long ones worked out.
struct Code {
    quick: Vec<(u16, u8)>,
    count: [u16; 16],
    sorted: Vec<u16>,
}

impl Code {
    fn new(lengths: &[u8]) -> Option<Code> {
        let mut count = [0u16; 16];
        lengths.iter().for_each(|&l| count[l as usize] += 1);
        count[0] = 0;
        let mut sorted: Vec<u16> = (0..lengths.len() as u16).filter(|&s| lengths[s as usize] > 0).collect();
        sorted.sort_by_key(|&s| lengths[s as usize]);
        let mut quick = vec![(0u16, 0u8); 1 << QUICK];
        let (mut code, mut last) = (0u32, 0);
        for &s in &sorted {
            let l = lengths[s as usize] as u32;
            code <<= l - last;
            last = l;
            if code >> l != 0 {
                return None;
            }
            if l <= QUICK {
                let from = (code.reverse_bits() >> (32 - l)) as usize;
                quick.iter_mut().skip(from).step_by(1 << l).for_each(|q| *q = (s, l as u8));
            }
            code += 1;
        }
        Some(Code { quick, count, sorted })
    }

    /// One symbol, which takes no bits at all.
    fn only(s: u16) -> Code {
        Code { quick: vec![(s, 0); 1 << QUICK], count: [0; 16], sorted: vec![] }
    }

    #[inline]
    fn read(&self, b: &mut Bits) -> Option<usize> {
        b.fill();
        let (s, l) = self.quick[(b.held & ((1 << QUICK) - 1)) as usize];
        if l > 0 || self.sorted.is_empty() {
            b.skip(l as u32)?;
            return Some(s as usize);
        }
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for l in 1..16 {
            code |= (b.held >> (l - 1)) as u32 & 1;
            let n = self.count[l] as u32;
            if code < first + n {
                b.skip(l as u32)?;
                return self.sorted.get((index + code - first) as usize).map(|s| *s as usize);
            }
            index += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        None
    }

    /// Read a code for `size` symbols.
    fn of(b: &mut Bits, size: usize) -> Option<Code> {
        let mut lengths = vec![0u8; size];
        let skip = b.take(2)? as usize;
        if skip == 1 {
            let n = b.take(2)? as usize + 1;
            let wide = usize::BITS - (size - 1).leading_zeros();
            let mut s = vec![];
            for _ in 0..n {
                let v = b.take(wide)? as usize;
                if v >= size || s.contains(&v) {
                    return None;
                }
                s.push(v);
            }
            let how: &[u8] = match n {
                1 => return Some(Code::only(s[0] as u16)),
                2 => &[1, 1],
                3 => &[1, 2, 2],
                _ if b.take(1)? == 0 => &[2, 2, 2, 2],
                _ => &[1, 2, 3, 3],
            };
            s.iter().zip(how).for_each(|(s, l)| lengths[*s] = *l);
            return Code::new(&lengths);
        }
        // The lengths are themselves written in a code, whose lengths come first.
        let (mut first, mut space, mut used, mut one) = ([0u8; 18], 32i32, 0, 0);
        for &i in [1usize, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15].iter().skip(skip) {
            if space <= 0 {
                break;
            }
            b.fill();
            let (l, n) = [(0, 2), (4, 2), (3, 2), (2, 3), (0, 2), (4, 2), (3, 2), (1, 4), (0, 2), (4, 2), (3, 2), (2, 3), (0, 2), (4, 2), (3, 2), (5, 4)][(b.held & 15) as usize];
            b.skip(n)?;
            first[i] = l;
            if l > 0 {
                space -= 32 >> l;
                used += 1;
                one = i as u16;
            }
        }
        if used == 0 || (used > 1 && space != 0) {
            return None;
        }
        let first = if used == 1 { Code::only(one) } else { Code::new(&first)? };
        let (mut at, mut space, mut last, mut run, mut run_of) = (0, 32768i32, 8u8, 0usize, 0u8);
        while at < size && space > 0 {
            let c = first.read(b)? as u8;
            if c < 16 {
                lengths[at] = c;
                at += 1;
                run = 0;
                if c > 0 {
                    last = c;
                    space -= 32768 >> c;
                }
                continue;
            }
            let (extra, l) = if c == 16 { (2, last) } else { (3, 0) };
            if run_of != l {
                (run, run_of) = (0, l);
            }
            let old = run;
            if run > 0 {
                run = (run - 2) << extra;
            }
            run += b.take(extra)? as usize + 3;
            let more = run - old;
            lengths.get_mut(at..at + more)?.fill(l);
            at += more;
            if l > 0 {
                space -= (more as i32) << (15 - l);
            }
        }
        if space != 0 {
            return None;
        }
        Code::new(&lengths)
    }
}

/// Which of several codes is in use, for letters, commands or distances, and how much longer.
struct Block {
    kinds: usize,
    now: usize,
    was: usize,
    left: u32,
    codes: Option<(Code, Code)>,
}

impl Block {
    fn read(b: &mut Bits) -> Option<Block> {
        let kinds = b.small()?;
        let mut k = Block { kinds, now: 0, was: 1, left: u32::MAX, codes: None };
        if kinds > 1 {
            let (which, long) = (Code::of(b, kinds + 2)?, Code::of(b, 26)?);
            let n = long.read(b)?;
            k.left = b.ranged(LASTS[n])?;
            k.codes = Some((which, long));
        }
        Some(k)
    }

    #[inline]
    fn step(&mut self, b: &mut Bits) -> Option<usize> {
        if self.left == 0 {
            let (which, long) = self.codes.as_ref()?;
            let next = match which.read(b)? {
                0 => self.was,
                1 => (self.now + 1) % self.kinds,
                n => n - 2,
            };
            (self.was, self.now) = (self.now, next);
            let n = long.read(b)?;
            self.left = b.ranged(LASTS[n])?;
        }
        // One kind lasts for good.
        self.left -= (self.kinds > 1) as u32;
        Some(self.now)
    }
}

/// Which code goes with which surroundings, and how many codes there are.
fn chart(b: &mut Bits, size: usize) -> Option<(Vec<u8>, usize)> {
    let codes = b.small()?;
    let mut out = vec![0u8; size];
    if codes == 1 {
        return Some((out, 1));
    }
    let runs = if b.take(1)? == 1 { b.take(4)? as usize + 1 } else { 0 };
    let code = Code::of(b, codes + runs)?;
    let mut at = 0;
    while at < size {
        match code.read(b)? {
            0 => at += 1,
            s if s <= runs => at += (1 << s) + b.take(s as u32)? as usize,
            s => {
                out[at] = (s - runs) as u8;
                at += 1;
            }
        }
    }
    if at > size {
        return None;
    }
    if b.take(1)? == 1 {
        let mut order: Vec<u8> = (0..=255).collect();
        for v in &mut out {
            let i = *v as usize;
            *v = order[i];
            order[..=i].rotate_right(1);
        }
    }
    Some((out, codes))
}

/// Undo it. `None` if it's damaged, cut short, or comes to more than `most` bytes.
pub fn open(data: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut b = Bits { b: data, at: 0, held: 0, n: 0 };
    let window = match b.take(1)? {
        0 => 16,
        _ => match b.take(3)? {
            0 => match b.take(3)? { 0 => 17, 1 => return None, n => 8 + n },
            n => 17 + n,
        },
    };
    let window = (1usize << window) - 16;
    let mut out: Vec<u8> = vec![];
    // The last four distances, latest first.
    let mut ring = [4usize, 11, 15, 16];
    loop {
        let last = b.take(1)? == 1;
        if last && b.take(1)? == 1 {
            break;
        }
        let n = match b.take(2)? {
            3 => {
                if last || b.take(1)? != 0 {
                    return None;
                }
                let n = b.take(2)? * 8;
                let skip = if n == 0 { 0 } else { b.take(n)? as usize + 1 };
                let at = b.whole()? + skip;
                b.go(at);
                continue;
            }
            n => (0..4 + n).try_fold(0, |v, i| Some(v | (b.take(4)? as usize) << (i * 4)))? + 1,
        };
        let end = out.len() + n;
        if end > most {
            return None;
        }
        if !last && b.take(1)? == 1 {
            let at = b.whole()?;
            out.extend(data.get(at..at + n)?);
            b.go(at + n);
            continue;
        }
        let (mut letters, mut commands, mut gaps) = (Block::read(&mut b)?, Block::read(&mut b)?, Block::read(&mut b)?);
        let post = b.take(2)?;
        let direct = (b.take(4)? << post) as usize;
        let modes = (0..letters.kinds).map(|_| b.take(2)).collect::<Option<Vec<_>>>()?;
        let (letter_map, trees) = chart(&mut b, letters.kinds * 64)?;
        let (gap_map, gap_trees) = chart(&mut b, gaps.kinds * 4)?;
        let mut codes = |n: usize, size: usize| (0..n).map(|_| Code::of(&mut b, size)).collect::<Option<Vec<_>>>();
        let letter_codes = codes(trees, 256)?;
        let command_codes = codes(commands.kinds, 704)?;
        let gap_codes = codes(gap_trees, 16 + direct + (48 << post))?;
        while out.len() < end {
            let c = command_codes.get(commands.step(&mut b)?)?.read(&mut b)?;
            let (same, cell) = if c < 128 { (true, c >> 6) } else { (false, (c >> 6) - 2) };
            let insert = b.ranged(INSERT[[0, 0, 8, 8, 0, 16, 8, 16, 16][cell] + (c >> 3 & 7)])? as usize;
            let copy = b.ranged(COPY[[0, 8, 0, 8, 16, 0, 16, 8, 16][cell] + (c & 7)])? as usize;
            if insert > end - out.len() {
                return None;
            }
            for _ in 0..insert {
                let kind = letters.step(&mut b)?;
                let n = out.len();
                let (p, q) = (if n > 0 { out[n - 1] } else { 0 }, if n > 1 { out[n - 2] } else { 0 });
                let signed = |v: u8| match v { 0 => 0, 1..=15 => 1, 16..=63 => 2, 64..=127 => 3, 128..=191 => 4, 192..=239 => 5, 240..=254 => 6, _ => 7u8 };
                let around = match *modes.get(kind)? {
                    0 => p & 63,
                    1 => p >> 2,
                    2 => LAST[p as usize] | BEFORE[q as usize],
                    _ => signed(p) << 3 | signed(q),
                };
                let tree = letter_map[kind * 64 + around as usize] as usize;
                out.push(letter_codes.get(tree)?.read(&mut b)? as u8);
            }
            if out.len() == end {
                break;
            }
            let g = if same {
                0
            } else {
                let kind = gaps.step(&mut b)?;
                let tree = *gap_map.get(kind * 4 + (copy - 2).min(3))? as usize;
                gap_codes.get(tree)?.read(&mut b)?
            };
            let gap = match g {
                0..=3 => ring[g],
                4..=15 => {
                    let (from, by) = (ring[(g > 9) as usize], [-1isize, 1, -2, 2, -3, 3][(g - 4) % 6]);
                    from.checked_add_signed(by).filter(|g| *g > 0)?
                }
                _ if g < 16 + direct => g - 15,
                _ => {
                    let g = g - 16 - direct;
                    let n = 1 + (g >> (post + 1)) as u32;
                    let base = ((2 + (g >> post & 1)) << n) - 4;
                    ((base + b.take(n)? as usize) << post) + (g & ((1 << post) - 1)) + direct + 1
                }
            };
            let reach = window.min(out.len());
            if gap > reach {
                // Further back than there is anything: a word known by heart.
                let bits = *WORD_BITS.get(copy).filter(|b| **b > 0)?;
                let id = gap - reach - 1;
                let (front, how, back) = CHANGES.get(id >> bits)?;
                let start = (0..copy).filter(|l| WORD_BITS[*l] > 0).map(|l| l << WORD_BITS[l]).sum::<usize>() + (id & ((1 << bits) - 1)) * copy;
                let how = *how as usize;
                let (off, cut) = if how > 11 { (how - 11, 0) } else { (0, if how < 10 { how } else { 0 }) };
                let word = WORDS.get(start + off.min(copy)..start + copy - cut.min(copy)).unwrap_or(&[]);
                out.extend(*front);
                let at = out.len();
                out.extend(word);
                if matches!(how, 10 | 11) {
                    let mut i = at;
                    while i < out.len() {
                        let (step, by) = match out[i] { b'a'..=b'z' => (1, 32), 0..=0xBF => (1, 0), 0xC0..=0xDF => (2, 32), _ => (3, 5) };
                        if let Some(c) = out.get_mut(i + step - 1) {
                            *c ^= by;
                        }
                        i += if how == 10 { usize::MAX / 2 } else { step };
                    }
                }
                out.extend(*back);
            } else {
                if g != 0 {
                    ring = [gap, ring[0], ring[1], ring[2]];
                }
                if copy > end - out.len() {
                    return None;
                }
                let from = out.len() - gap;
                if gap >= copy {
                    out.extend_from_within(from..from + copy);
                } else {
                    (from..from + copy).for_each(|i| out.push(out[i]));
                }
            }
            if out.len() > end {
                return None;
            }
        }
        if last {
            break;
        }
    }
    b.whole()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_what_was_squeezed_and_survives_damage() {
        let small = b"\x0b\x02\x80hello\x03";
        assert_eq!(open(small, 100).as_deref(), Some(&b"hello"[..]));
        assert_eq!(open(small, 4), None);
        let page = include_bytes!("../fixtures/page.br");
        let whole = open(page, 1 << 20).unwrap();
        assert!(whole.starts_with(b"<!doctype html>") && whole.ends_with(b"</html>\n"), "{}", String::from_utf8_lossy(&whole));
        for i in 0..page.len() {
            assert_eq!(open(&page[..i], 1 << 20).filter(|o| o.len() > whole.len()), None);
            let mut bad = page.to_vec();
            bad[i] ^= 1 << (i % 8);
            let _ = open(&bad, 1 << 20);
        }
    }
}
