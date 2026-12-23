//! Numbers to text and back, exactly as the language spells them.

pub fn blank(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// The shortest digits that read back as the same number, and where the point goes.
fn digits(n: f64) -> (String, i32) {
    let s = format!("{n:e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    (m.replace('.', ""), e.parse::<i32>().unwrap_or(0) + 1)
}
pub fn text(n: f64) -> String {
    if n.is_nan() { return "NaN".into(); }
    if n.is_infinite() { return if n > 0.0 { "Infinity" } else { "-Infinity" }.into(); }
    if n == 0.0 { return "0".into(); }
    if n.fract() == 0.0 && n.abs() < 1e15 { return (n as i64).to_string(); }
    let sign = if n < 0.0 { "-" } else { "" };
    let (d, p) = digits(n.abs());
    let k = d.len() as i32;
    if k <= p && p <= 21 { return format!("{sign}{d}{}", "0".repeat((p - k) as usize)); }
    if 0 < p && p <= 21 { return format!("{sign}{}.{}", &d[..p as usize], &d[p as usize..]); }
    if -6 < p && p <= 0 { return format!("{sign}0.{}{d}", "0".repeat(-p as usize)); }
    let e = p - 1;
    let es = if e < 0 { "-" } else { "+" };
    if k == 1 { format!("{sign}{d}e{es}{}", e.abs()) } else { format!("{sign}{}.{}e{es}{}", &d[..1], &d[1..], e.abs()) }
}
/// `f` digits after the point, halves rounded up from the exact value.
pub fn fixed(n: f64, f: usize) -> String {
    if n.abs() >= 1e21 { return text(n); }
    let (sign, n) = if n < 0.0 { ("-", -n) } else { ("", n) };
    let exact = format!("{n:.1100}");
    let dot = exact.find('.').unwrap_or(exact.len());
    let mut d: Vec<u8> = exact.bytes().filter(|c| *c != b'.').collect();
    let up = d[dot + f] >= b'5';
    d.truncate(dot + f);
    let mut at = dot;
    if up { at += bump(&mut d); }
    let s = String::from_utf8(d).unwrap_or_default();
    if f == 0 { format!("{sign}{s}") } else { format!("{sign}{}.{}", &s[..at], &s[at..]) }
}
fn bump(d: &mut Vec<u8>) -> usize {
    for x in d.iter_mut().rev() { if *x == b'9' { *x = b'0' } else { *x += 1; return 0; } }
    d.insert(0, b'1');
    1
}
/// The first `p` significant digits and the exponent, halves rounded up.
fn significant(n: f64, p: usize) -> (String, i32) {
    let s = format!("{n:.1100e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let mut e: i32 = e.parse().unwrap_or(0);
    let mut d: Vec<u8> = m.bytes().filter(|c| *c != b'.').collect();
    let up = d[p] >= b'5';
    d.truncate(p);
    if up && bump(&mut d) == 1 { d.pop(); e += 1; }
    (String::from_utf8(d).unwrap_or_default(), e)
}
pub fn exponential(n: f64, f: Option<usize>) -> String {
    let (sign, n) = if n < 0.0 { ("-", -n) } else { ("", n) };
    let (d, e) = match f { None if n == 0.0 => ("0".into(), 0), None => { let (d, p) = digits(n); (d, p - 1) } Some(f) if n == 0.0 => ("0".repeat(f + 1), 0), Some(f) => significant(n, f + 1) };
    format!("{sign}{}{}{}e{}{}", &d[..1], if d.len() > 1 { "." } else { "" }, &d[1..], if e < 0 { "-" } else { "+" }, e.abs())
}
pub fn precision(n: f64, p: usize) -> String {
    let (sign, n) = if n < 0.0 { ("-", -n) } else { ("", n) };
    let (d, e) = if n == 0.0 { ("0".repeat(p), 0) } else { significant(n, p) };
    if e < -6 || e >= p as i32 { return format!("{sign}{}{}{}e{}{}", &d[..1], if p > 1 { "." } else { "" }, &d[1..], if e < 0 { "-" } else { "+" }, e.abs()); }
    if e == p as i32 - 1 { return format!("{sign}{d}"); }
    if e >= 0 { return format!("{sign}{}.{}", &d[..e as usize + 1], &d[e as usize + 1..]); }
    format!("{sign}0.{}{d}", "0".repeat((-e - 1) as usize))
}
pub fn radix(n: f64, r: u32) -> String {
    if !n.is_finite() || r == 10 { return text(n); }
    let (sign, n) = if n < 0.0 { ("-", -n) } else { ("", n) };
    let whole = super::big::Big::from_f64(n.trunc()).text(r);
    let mut f = n.fract();
    let mut out = format!("{sign}{whole}");
    if f > 0.0 {
        out.push('.');
        let mut delta = (0.5 * (f64::from_bits(n.to_bits() + 1) - n)).max(f64::from_bits(1));
        let mut ds: Vec<u32> = vec![];
        loop {
            f *= r as f64;
            delta *= r as f64;
            let d = f as u32;
            ds.push(d);
            f -= d as f64;
            if f > 0.5 || (f == 0.5 && d & 1 == 1) {
                if f + delta > 1.0 {
                    let mut i = ds.len();
                    loop { if i == 0 { break; } i -= 1; if ds[i] + 1 < r { ds[i] += 1; ds.truncate(i + 1); break; } }
                    break;
                }
            }
            if f < delta { break; }
        }
        out.extend(ds.iter().filter_map(|&d| char::from_digit(d, r)));
    }
    out
}
/// The longest number at the front of `s`.
pub fn prefix(s: &str) -> Option<(f64, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) { i = 1; }
    if s[i..].starts_with("Infinity") { return Some((if b[0] == b'-' { f64::NEG_INFINITY } else { f64::INFINITY }, i + 8)); }
    let start = i;
    let run = |mut i: usize| { while i < b.len() && b[i].is_ascii_digit() { i += 1; } i };
    i = run(i);
    let mut any = i > start;
    if b.get(i) == Some(&b'.') { let j = run(i + 1); if j > i + 1 || any { any |= j > i + 1; i = j; } }
    if !any { return None; }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let j = i + 1 + matches!(b.get(i + 1), Some(b'+' | b'-')) as usize;
        let e = run(j);
        if e > j { i = e; }
    }
    s[..i].parse().ok().map(|n| (n, i))
}
/// Text the way `Number("...")` reads it.
pub fn parse(s: &str) -> f64 {
    let t = s.trim_matches(blank);
    if t.is_empty() { return 0.0; }
    let b = t.as_bytes();
    if b[0] == b'0' && b.len() > 2 {
        let r = match b[1] | 32 { b'x' => 16, b'o' => 8, b'b' => 2, _ => 0 };
        if r > 0 { return super::big::Big::digits(&t[2..], r).map_or(f64::NAN, |b| b.to_f64()); }
    }
    match prefix(t) { Some((n, i)) if i == t.len() => n, _ => f64::NAN }
}
#[inline]
pub fn to_i32(n: f64) -> i32 {
    let i = n as i32;
    if i as f64 == n { return i; }
    if !n.is_finite() { return 0; }
    if n.abs() < 9e18 { return n as i64 as i32; }
    (n.trunc() % 4294967296.0) as i64 as i32
}
