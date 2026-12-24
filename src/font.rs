//! Fonts a page brings along: which ones its style sheets name, and turning a font file into one plain face that Windows'
//! text drawing takes. A variable font (one file, every weight) is worked out at the weight that's wanted.

use crate::css::split_top;

/// One `@font-face`.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub family: String,
    /// The lightest and heaviest it covers.
    pub weight: (u16, u16),
    pub italic: bool,
    pub src: Vec<String>,
}

/// Every face a style sheet offers that can write plain Latin.
pub fn faces(css: &str) -> Vec<Face> {
    let mut out: Vec<Face> = vec![];
    for part in css.split("@font-face").skip(1) {
        let Some(body) = part.trim_start().strip_prefix('{').and_then(|b| b.split('}').next()) else { continue };
        let mut f = Face { family: String::new(), weight: (400, 400), italic: false, src: vec![] };
        let mut latin = true;
        for d in split_top(body, ';') {
            let Some((k, v)) = d.split_once(':') else { continue };
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "font-family" => f.family = crate::css::plain(v.trim_matches(['"', '\''])).to_lowercase(),
                "font-style" => f.italic = v.starts_with("italic") || v.starts_with("oblique"),
                "font-weight" => {
                    let w: Vec<u16> = v.split_whitespace().filter_map(|w| match w { "normal" => Some(400), "bold" => Some(700), w => w.parse::<f32>().ok().map(|w| w as u16) }).collect();
                    if let Some(a) = w.first() {
                        f.weight = (*a, *w.last().unwrap_or(a));
                    }
                }
                "src" => {
                    for s in split_top(v, ',') {
                        let s = s.trim();
                        if s.contains("embedded-opentype") || s.contains("format(\"svg") || s.contains("format('svg") {
                            continue;
                        }
                        if let Some(u) = s.strip_prefix("url(").and_then(|u| u.split(')').next()) {
                            f.src.push(u.trim().trim_matches(['"', '\'']).to_string());
                        }
                    }
                }
                "unicode-range" => latin = v.split(',').any(|r| has(r.trim(), 'A' as u32)),
                _ => {}
            }
        }
        if latin && !f.family.is_empty() && !f.src.is_empty() && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// Is a character in `U+0000-00FF`, or `U+4??`?
fn has(range: &str, c: u32) -> bool {
    let Some(r) = range.get(2..).filter(|_| range[..2].eq_ignore_ascii_case("u+")) else { return false };
    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
    let (a, b) = r.split_once('-').map_or_else(|| (hex(&r.replace('?', "0")), hex(&r.replace('?', "F"))), |(a, b)| (hex(a), hex(b)));
    a.zip(b).is_some_and(|(a, b)| (a..=b).contains(&c))
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?))
}
fn i16_at(b: &[u8], i: usize) -> Option<i16> {
    u16_at(b, i).map(|v| v as i16)
}
fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}

type Tables<'a> = Vec<([u8; 4], std::borrow::Cow<'a, [u8]>)>;

fn tables(b: &[u8]) -> Option<Tables<'_>> {
    if !matches!(b.get(..4)?, [0, 1, 0, 0] | b"OTTO" | b"true") {
        return None;
    }
    (0..u16_at(b, 4)? as usize)
        .map(|i| {
            let r = b.get(12 + i * 16..28 + i * 16)?;
            let (at, n) = (u32_at(r, 8)?, u32_at(r, 12)?);
            Some((r[..4].try_into().ok()?, b.get(at..at.checked_add(n)?)?.into()))
        })
        .collect()
}

fn get<'a>(t: &'a Tables, name: &[u8; 4]) -> Option<&'a [u8]> {
    t.iter().find(|x| &x.0 == name).map(|x| &x.1[..])
}

/// The characters a font can draw, as ranges in order.
pub fn covered(b: &[u8]) -> Vec<(u32, u32)> {
    let read = || -> Option<Vec<(u32, u32)>> {
        let t = tables(b)?;
        let c = get(&t, b"cmap")?;
        let mut best: Option<(u16, usize)> = None;
        for i in 0..u16_at(c, 2)? as usize {
            let (platform, at) = (u16_at(c, 4 + i * 8)?, u32_at(c, 8 + i * 8)?);
            let kind = u16_at(c, at)?;
            // Symbol fonts (3, 0) keep their signs where no text goes.
            if matches!(kind, 4 | 12) && matches!((platform, u16_at(c, 6 + i * 8)?), (0, _) | (3, 1 | 10)) && best.is_none_or(|b| kind > b.0) {
                best = Some((kind, at));
            }
        }
        let (kind, at) = best?;
        let c = &c[at..];
        let mut out = vec![];
        if kind == 12 {
            for i in 0..u32_at(c, 12)?.min(100_000) {
                out.push((u32_at(c, 16 + i * 12)? as u32, u32_at(c, 20 + i * 12)? as u32));
            }
        } else {
            let n = u16_at(c, 6)? as usize / 2;
            for i in 0..n {
                let (end, start) = (u16_at(c, 14 + i * 2)?, u16_at(c, 16 + n * 2 + i * 2)?);
                if start != 0xFFFF && start <= end {
                    out.push((start as u32, end as u32));
                }
            }
        }
        Some(out)
    };
    read().unwrap_or_default()
}

#[derive(Clone, Debug, Default)]
struct Glyph {
    /// Points: across, up, on the curve. For a glyph made of others, one per part: where it goes.
    points: Vec<(f32, f32, bool)>,
    ends: Vec<usize>,
    /// Flags, which glyph, and the bytes that scale it.
    parts: Vec<(u16, u16, Vec<u8>)>,
}

fn glyph(b: &[u8]) -> Option<Glyph> {
    let mut g = Glyph::default();
    if b.is_empty() {
        return Some(g);
    }
    let n = i16_at(b, 0)?;
    let mut at = 10;
    if n < 0 {
        loop {
            let (flags, id) = (u16_at(b, at)?, u16_at(b, at + 2)?);
            at += 4;
            let (x, y) = if flags & 1 != 0 { at += 4; (i16_at(b, at - 4)?, i16_at(b, at - 2)?) } else { at += 2; (*b.get(at - 2)? as i8 as i16, *b.get(at - 1)? as i8 as i16) };
            let more = if flags & 8 != 0 { 2 } else if flags & 0x40 != 0 { 4 } else if flags & 0x80 != 0 { 8 } else { 0 };
            g.parts.push((flags, id, b.get(at..at + more)?.to_vec()));
            g.points.push((x as f32, y as f32, true));
            at += more;
            if flags & 0x20 == 0 {
                return Some(g);
            }
        }
    }
    for i in 0..n as usize {
        g.ends.push(u16_at(b, at + i * 2)? as usize);
    }
    let count = g.ends.last().map_or(0, |e| e + 1);
    at += n as usize * 2;
    at += 2 + u16_at(b, at)? as usize;
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let f = *b.get(at)?;
        at += 1;
        let again = if f & 8 != 0 { at += 1; *b.get(at - 1)? as usize } else { 0 };
        (0..=again).for_each(|_| flags.push(f));
    }
    flags.truncate(count);
    let mut axis = |short: u8, same: u8| -> Option<Vec<f32>> {
        let mut v = 0i32;
        flags.iter().map(|f| {
            if f & short != 0 {
                let d = *b.get(at)? as i32;
                at += 1;
                v += if f & same != 0 { d } else { -d };
            } else if f & same == 0 {
                v += i16_at(b, at)? as i32;
                at += 2;
            }
            Some(v as f32)
        }).collect()
    };
    let (xs, ys) = (axis(2, 16)?, axis(4, 32)?);
    g.points = (0..count).map(|i| (xs[i], ys[i], flags[i] & 1 != 0)).collect();
    Some(g)
}

/// Point numbers, packed; nothing means every point.
fn numbers(b: &[u8], at: &mut usize) -> Option<Option<Vec<usize>>> {
    let mut n = *b.get(*at)? as usize;
    *at += 1;
    if n & 0x80 != 0 {
        n = (n & 0x7F) << 8 | *b.get(*at)? as usize;
        *at += 1;
    }
    if n == 0 {
        return Some(None);
    }
    let (mut out, mut last) = (Vec::with_capacity(n), 0usize);
    while out.len() < n {
        let c = *b.get(*at)?;
        *at += 1;
        for _ in 0..=(c & 0x7F) {
            last += if c & 0x80 != 0 { *at += 2; u16_at(b, *at - 2)? as usize } else { *at += 1; *b.get(*at - 1)? as usize };
            out.push(last);
        }
    }
    out.truncate(n);
    Some(Some(out))
}

fn deltas(b: &[u8], at: &mut usize, n: usize) -> Option<Vec<f32>> {
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let c = *b.get(*at)?;
        *at += 1;
        for _ in 0..=(c & 0x3F) {
            out.push(if c & 0x80 != 0 { 0.0 } else if c & 0x40 != 0 { *at += 2; i16_at(b, *at - 2)? as f32 } else { *at += 1; *b.get(*at - 1)? as i8 as f32 });
        }
    }
    out.truncate(n);
    Some(out)
}

/// Move a glyph's points (and the four that carry its width) to a place on the font's axes, given from -1 to 1 each.
fn vary(gvar: &[u8], id: usize, coords: &[f32], g: &Glyph, all: &mut [(f32, f32)]) -> Option<()> {
    let axes = u16_at(gvar, 4)? as usize;
    let (shared, data) = (u32_at(gvar, 8)?, u32_at(gvar, 16)?);
    let place = |i: usize| if gvar.get(15)? & 1 != 0 { u32_at(gvar, 20 + i * 4) } else { u16_at(gvar, 20 + i * 2).map(|v| v as usize * 2) };
    if id >= u16_at(gvar, 12)? as usize {
        return Some(());
    }
    let b = gvar.get(data + place(id)?..data + place(id + 1)?)?;
    if b.is_empty() {
        return Some(());
    }
    let count = u16_at(b, 0)?;
    let mut body = u16_at(b, 2)? as usize;
    let common = if count & 0x8000 != 0 { numbers(b, &mut body)? } else { None };
    let was = all.to_vec();
    let mut head = 4;
    let unit = |b: &[u8], i: usize| i16_at(b, i).map(|v| v as f32 / 16384.0);
    for _ in 0..count & 0xFFF {
        let (size, index) = (u16_at(b, head)? as usize, u16_at(b, head + 2)?);
        head += 4;
        let tuple = |from: &[u8], at: usize| (0..axes).map(|a| unit(from, at + a * 2)).collect::<Option<Vec<f32>>>();
        let peak = if index & 0x8000 != 0 { head += axes * 2; tuple(b, head - axes * 2)? } else { tuple(gvar, shared + (index & 0xFFF) as usize * axes * 2)? };
        let span = if index & 0x4000 != 0 { head += axes * 4; Some((tuple(b, head - axes * 4)?, tuple(b, head - axes * 2)?)) } else { None };
        let mut k = 1.0f32;
        for a in 0..axes {
            let (p, c) = (peak[a], coords[a]);
            if p == 0.0 || c == p {
                continue;
            }
            let (lo, hi) = span.as_ref().map_or((p.min(0.0), p.max(0.0)), |s| (s.0[a], s.1[a]));
            k *= if c <= lo || c >= hi { 0.0 } else if c < p { (c - lo) / (p - lo) } else { (hi - c) / (hi - p) };
        }
        let mut at = body;
        body += size;
        if k == 0.0 {
            continue;
        }
        let own = if index & 0x2000 != 0 { numbers(b, &mut at)? } else { common.clone() };
        let n = own.as_ref().map_or(all.len(), Vec::len);
        let (dx, dy) = (deltas(b, &mut at, n)?, deltas(b, &mut at, n)?);
        let Some(own) = own else {
            for (i, p) in all.iter_mut().enumerate() {
                *p = (p.0 + dx[i] * k, p.1 + dy[i] * k);
            }
            continue;
        };
        let mut moved: Vec<Option<(f32, f32)>> = vec![None; all.len()];
        for (i, &p) in own.iter().enumerate() {
            if let Some(m) = moved.get_mut(p) {
                *m = Some((dx[i], dy[i]));
            }
        }
        // Points not named go along with their neighbours on the same outline.
        let mut from = 0;
        for &end in &g.ends {
            let named: Vec<usize> = (from..=end).filter(|&i| moved[i].is_some()).collect();
            let given = moved.clone();
            for (j, &a) in named.iter().enumerate() {
                let z = named[(j + 1) % named.len()];
                let (da, dz) = (given[a].unwrap_or_default(), given[z].unwrap_or_default());
                let mut i = if a == end { from } else { a + 1 };
                while i != z && given[i].is_none() {
                    let f = |p: f32, a: f32, z: f32, da: f32, dz: f32| {
                        let (a, z, da, dz) = if a <= z { (a, z, da, dz) } else { (z, a, dz, da) };
                        if a == z { if da == dz { da } else { 0.0 } } else if p <= a { da } else if p >= z { dz } else { da + (dz - da) * (p - a) / (z - a) }
                    };
                    moved[i] = Some((f(was[i].0, was[a].0, was[z].0, da.0, dz.0), f(was[i].1, was[a].1, was[z].1, da.1, dz.1)));
                    i = if i == end { from } else { i + 1 };
                }
            }
            from = end + 1;
        }
        for (p, m) in all.iter_mut().zip(moved) {
            let m = m.unwrap_or_default();
            *p = (p.0 + m.0 * k, p.1 + m.1 * k);
        }
    }
    Some(())
}

/// Where a weight is on the font's axes; every other axis stays at its usual place. Nothing for an ordinary font.
fn place(t: &Tables, weight: f32) -> Option<Vec<f32>> {
    let f = get(t, b"fvar")?;
    let (at, n, size) = (u16_at(f, 4)? as usize, u16_at(f, 8)? as usize, u16_at(f, 10)? as usize);
    let fixed = |i: usize| u32_at(f, i).map(|v| v as u32 as i32 as f32 / 65536.0);
    let mut out = vec![];
    for a in 0..n {
        let i = at + a * size;
        let (lo, usual, hi) = (fixed(i + 4)?, fixed(i + 8)?, fixed(i + 12)?);
        let v = if f.get(i..i + 4)? == b"wght" { weight.clamp(lo, hi) } else { usual };
        out.push(if v < usual { (v - usual) / (usual - lo) } else if v > usual { (v - usual) / (hi - usual) } else { 0.0 });
    }
    if let Some(m) = get(t, b"avar") {
        let mut i = 8;
        for v in &mut out {
            let n = u16_at(m, i)? as usize;
            let at = |j: usize| Some((i16_at(m, i + 2 + j * 4)? as f32 / 16384.0, i16_at(m, i + 4 + j * 4)? as f32 / 16384.0));
            for j in 1..n {
                let (a, b) = (at(j - 1)?, at(j)?);
                if *v >= a.0 && *v <= b.0 && b.0 > a.0 {
                    *v = a.1 + (b.1 - a.1) * (*v - a.0) / (b.0 - a.0);
                    break;
                }
            }
            i += 2 + n * 4;
        }
    }
    // Two decimals of a hair, as the format itself keeps them.
    Some(out.into_iter().map(|v: f32| (v * 16384.0).round() / 16384.0).collect())
}

/// One plain face at this weight, under a name of its own.
pub fn plain(b: &[u8], weight: u16, name: &str) -> Option<Vec<u8>> {
    let mut t = tables(b)?;
    // Any site can send a font, and Windows runs what's inside. So the shapes are written out afresh, and nothing else goes
    // along but what drawing needs: no small programs, no tables nobody reads.
    let coords = place(&t, weight as f32).filter(|_| get(&t, b"gvar").is_some());
    let made = if get(&t, b"glyf").is_some() { still(&t, coords.as_deref())? } else { get(&t, b"CFF ").map(|_| vec![])? };
    t.retain(|x| matches!(&x.0, b"head" | b"hhea" | b"hmtx" | b"maxp" | b"OS/2" | b"cmap" | b"post" | b"CFF ") && !made.iter().any(|m| m.0 == x.0));
    t.extend(made);
    let mut names = vec![];
    let mut words = vec![];
    for (id, s) in [(1u16, name), (2, "Regular"), (3, name), (4, name), (6, name)] {
        let w: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for v in [3, 1, 0x409, id, w.len() as u16, words.len() as u16] {
            names.extend(v.to_be_bytes());
        }
        words.extend(w);
    }
    let mut table = [0u16, 5, 6 + 60].iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
    table.extend(names);
    table.extend(words);
    t.retain(|x| &x.0 != b"name");
    t.push((*b"name", table.into()));
    for (n, d) in &mut t {
        let d = match &*n {
            b"OS/2" | b"head" => d.to_mut(),
            // Glyph names aren't used: version 3 has none.
            b"post" if d.len() >= 32 => {
                let d = d.to_mut();
                d.truncate(32);
                d[..4].copy_from_slice(&[0, 3, 0, 0]);
                continue;
            }
            _ => continue,
        };
        // Weight and slant are chosen by picking the face, so each calls itself plain: nothing gets thickened twice.
        if &*n == b"OS/2" && d.len() >= 64 {
            d[4..6].copy_from_slice(&400u16.to_be_bytes());
            let f = u16::from_be_bytes([d[62], d[63]]) & !0x21 | 0x40;
            d[62..64].copy_from_slice(&f.to_be_bytes());
        } else if &*n == b"head" && d.len() >= 54 {
            d[44..46].fill(0);
            d[8..12].fill(0);
        }
    }
    Some(file(b.get(..4)?, t))
}

/// Put a font file together.
fn file(kind: &[u8], mut t: Tables) -> Vec<u8> {
    t.sort_by_key(|x| x.0);
    let n = t.len() as u16;
    let top = 1u16 << (15 - n.leading_zeros().min(15));
    let mut out = kind.to_vec();
    for v in [n, top * 16, top.trailing_zeros() as u16, (n - top) * 16] {
        out.extend(v.to_be_bytes());
    }
    let sum = |b: &[u8]| b.chunks(4).fold(0u32, |s, c| s.wrapping_add(c.iter().enumerate().fold(0, |v, (i, x)| v | (*x as u32) << (24 - i * 8))));
    let mut at = 12 + 16 * t.len();
    let mut head = 0;
    for (name, d) in &t {
        if name == b"head" {
            head = at;
        }
        out.extend(name);
        for v in [sum(d), at as u32, d.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        at += d.len().next_multiple_of(4);
    }
    for (_, d) in &t {
        out.extend(d.iter());
        out.resize(out.len().next_multiple_of(4), 0);
    }
    if head > 0 {
        let all = 0xB1B0_AFBAu32.wrapping_sub(sum(&out));
        out[head + 8..head + 12].copy_from_slice(&all.to_be_bytes());
    }
    out
}

/// Every glyph written out again, for a variable font at one place on its axes: the tables that change.
fn still(t: &Tables, coords: Option<&[f32]>) -> Option<Tables<'static>> {
    let (glyf, loca, hmtx) = (get(t, b"glyf")?, get(t, b"loca")?, get(t, b"hmtx")?);
    let (mut head, mut hhea) = (get(t, b"head")?.to_vec(), get(t, b"hhea")?.to_vec());
    let count = u16_at(get(t, b"maxp")?, 4)? as usize;
    let (long, metrics) = (u16_at(&head, 50)? != 0, u16_at(&hhea, 34)? as usize);
    let at = |i: usize| if long { u32_at(loca, i * 4) } else { u16_at(loca, i * 2).map(|v| v as usize * 2) };
    let (mut all, mut wide) = (Vec::with_capacity(count), Vec::with_capacity(count));
    for id in 0..count {
        let raw = glyf.get(at(id)?..at(id + 1)?)?;
        let mut g = glyph(raw)?;
        let adv = u16_at(hmtx, id.min(metrics.checked_sub(1)?) * 4)? as f32;
        let side = if id < metrics { i16_at(hmtx, id * 4 + 2)? } else { i16_at(hmtx, metrics * 4 + (id - metrics) * 2)? } as f32;
        let left = if raw.is_empty() { 0.0 } else { i16_at(raw, 2)? as f32 } - side;
        let mut p: Vec<(f32, f32)> = g.points.iter().map(|p| (p.0, p.1)).collect();
        p.extend([(left, 0.0), (left + adv, 0.0), (0.0, 0.0), (0.0, 0.0)]);
        if let Some(coords) = coords {
            vary(get(t, b"gvar")?, id, coords, &g, &mut p)?;
        }
        let n = g.points.len();
        for (o, p) in g.points.iter_mut().zip(&p) {
            (o.0, o.1) = ((p.0 + 0.5).floor(), (p.1 + 0.5).floor());
        }
        wide.push(((p[n + 1].0 - p[n].0 + 0.5).floor().max(0.0), (p[n].0 + 0.5).floor()));
        all.push(g);
    }
    let (mut body, mut places, mut across) = (vec![], vec![0u32], vec![]);
    for (id, g) in all.iter().enumerate() {
        let b = bounds(&all, id, 0);
        let left = b.map_or(0.0, |b| b[0]);
        across.extend((wide[id].0 as u16).to_be_bytes());
        across.extend(((left - wide[id].1) as i16).to_be_bytes());
        if let Some(b) = b.filter(|_| !g.points.is_empty()) {
            body.extend((if g.parts.is_empty() { g.ends.len() as i16 } else { -1 }).to_be_bytes());
            b.iter().for_each(|v| body.extend((*v as i16).to_be_bytes()));
            if g.parts.is_empty() {
                g.ends.iter().for_each(|e| body.extend((*e as u16).to_be_bytes()));
                body.extend([0, 0]);
                body.extend(g.points.iter().map(|p| p.2 as u8));
                for axis in [0, 1] {
                    let mut last = 0;
                    for p in &g.points {
                        let v = if axis == 0 { p.0 } else { p.1 } as i32;
                        body.extend(((v - last) as i16).to_be_bytes());
                        last = v;
                    }
                }
            }
            for ((flags, part, how), p) in g.parts.iter().zip(&g.points) {
                // Places as two whole numbers; no instructions follow.
                body.extend(((flags | 1) & !0x100).to_be_bytes());
                body.extend(part.to_be_bytes());
                body.extend((p.0 as i16).to_be_bytes());
                body.extend((p.1 as i16).to_be_bytes());
                body.extend(how);
            }
            body.resize(body.len().next_multiple_of(4), 0);
        }
        places.push(body.len() as u32);
    }
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    hhea[34..36].copy_from_slice(&(count as u16).to_be_bytes());
    let most = wide.iter().fold(0.0f32, |m, w| m.max(w.0)) as u16;
    hhea[10..12].copy_from_slice(&most.to_be_bytes());
    Some(vec![(*b"glyf", body.into()), (*b"loca", places.iter().flat_map(|p| p.to_be_bytes()).collect::<Vec<u8>>().into()), (*b"hmtx", across.into()), (*b"head", head.into()), (*b"hhea", hhea.into())])
}

/// Left, bottom, right, top of all a glyph's points.
fn bounds(all: &[Glyph], id: usize, depth: u8) -> Option<[f32; 4]> {
    let g = all.get(id).filter(|_| depth < 8)?;
    let mut out: Option<[f32; 4]> = None;
    let mut add = |x: f32, y: f32| out = Some(out.map_or([x, y, x, y], |o| [o[0].min(x), o[1].min(y), o[2].max(x), o[3].max(y)]));
    if g.parts.is_empty() {
        g.points.iter().for_each(|p| add(p.0, p.1));
    }
    for ((_, part, how), p) in g.parts.iter().zip(&g.points) {
        let k = |i: usize| i16_at(how, i * 2).map_or(0.0, |v| v as f32 / 16384.0);
        let m = match how.len() { 2 => [k(0), 0.0, 0.0, k(0)], 4 => [k(0), 0.0, 0.0, k(1)], 8 => [k(0), k(1), k(2), k(3)], _ => [1.0, 0.0, 0.0, 1.0] };
        if let Some(b) = bounds(all, *part as usize, depth + 1) {
            for (x, y) in [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])] {
                add((x * m[0] + y * m[2] + p.0).round(), (x * m[1] + y * m[3] + p.1).round());
            }
        }
    }
    out
}

/// Which of the weights on offer to use: the nearest, looking the way CSS says to look first.
pub fn nearest(have: &[u16], want: u16) -> Option<usize> {
    let score = |w: u16| {
        let far = w.abs_diff(want) as u32;
        let right = if (400..=500).contains(&want) { (want..=500).contains(&w) || w < want } else if want < 400 { w <= want } else { w >= want };
        far + if right || w == want { 0 } else { 10_000 }
    };
    (0..have.len()).min_by_key(|&i| score(have[i]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_font_faces() {
        let f = faces("a{b:c} @font-face { font-family: 'Cinzel'; font-weight: 600; src: url(https://x.y/a.woff2) format('woff2'); unicode-range: U+0100-02BA, U+0304 } @font-face{font-family:\"Cinzel\";font-weight:600;src:local('Cinzel'),url('https://x.y/b.woff2?a=1') format(\"woff2\"),url(c.eot) format('embedded-opentype');unicode-range:U+0000-00FF,U+4??} @font-face{font-family:Inter;font-weight:100 900;font-style:italic;src:url(i.woff)}");
        assert_eq!(f, vec![Face { family: "cinzel".into(), weight: (600, 600), italic: false, src: vec!["https://x.y/b.woff2?a=1".into()] }, Face { family: "inter".into(), weight: (100, 900), italic: true, src: vec!["i.woff".into()] }]);
    }
    #[test]
    fn picks_the_nearest_weight() {
        let p = |want| [400, 600, 900][nearest(&[400, 600, 900], want).unwrap()];
        assert_eq!([100, 400, 500, 650, 700, 900].map(p), [400, 400, 400, 900, 900, 900]);
        assert_eq!(nearest(&[], 400), None);
    }
    #[test]
    fn broken_fonts_are_refused() {
        let mut b = vec![0, 1, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0];
        assert!(plain(&b, 400, "x").is_none() && covered(&b).is_empty());
        b.extend([0xFF; 200]);
        assert!(plain(&b, 400, "x").is_none() && plain(b"wOF2", 400, "x").is_none());
    }
}
