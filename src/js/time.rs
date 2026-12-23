//! Dates.

use super::builtins::F;
use super::heap::{Val::*, *};
use super::{Vm, R};

const DAY: f64 = 86400000.0;
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Days since 1970 for a year, month (0 to 11) and day, any of which may overflow.
fn days(y: f64, m: f64, d: f64) -> f64 {
    let y = y + (m / 12.0).floor();
    let m = m.rem_euclid(12.0) + 1.0;
    let y = if m <= 2.0 { y - 1.0 } else { y };
    let era = (y / 400.0).floor();
    let yoe = y - era * 400.0;
    let doy = ((153.0 * (m + if m > 2.0 { -3.0 } else { 9.0 }) + 2.0) / 5.0).floor();
    era * 146097.0 + yoe * 365.0 + (yoe / 4.0).floor() - (yoe / 100.0).floor() + doy + d - 1.0 - 719468.0
}
/// Year, month, day, hour, minute, second, millisecond, weekday.
pub fn parts(t: f64) -> [f64; 8] {
    let d = (t / DAY).floor();
    let ms = t - d * DAY;
    let z = d + 719468.0;
    let era = (z / 146097.0).floor();
    let doe = z - era * 146097.0;
    let yoe = ((doe - (doe / 1460.0).floor() + (doe / 36524.0).floor() - (doe / 146096.0).floor()) / 365.0).floor();
    let doy = doe - (365.0 * yoe + (yoe / 4.0).floor() - (yoe / 100.0).floor());
    let mp = ((5.0 * doy + 2.0) / 153.0).floor();
    let day = doy - ((153.0 * mp + 2.0) / 5.0).floor() + 1.0;
    let m = if mp < 10.0 { mp + 2.0 } else { mp - 10.0 };
    let y = yoe + era * 400.0 + if m < 2.0 { 1.0 } else { 0.0 };
    [y, m, day, (ms / 3600000.0).floor(), (ms / 60000.0).floor() % 60.0, (ms / 1000.0).floor() % 60.0, ms % 1000.0, (d + 4.0).rem_euclid(7.0)]
}
fn make(p: &[f64; 7]) -> f64 {
    if p.iter().any(|x| !x.is_finite()) { return f64::NAN; }
    let p = p.map(f64::trunc);
    if p[0].abs() > 400000.0 || p[1].abs() > 1e7 { return f64::NAN; }
    days(p[0], p[1], 1.0) * DAY + (p[2] - 1.0) * DAY + p[3] * 3600000.0 + p[4] * 60000.0 + p[5] * 1000.0 + p[6]
}
fn clip(t: f64) -> f64 { if t.abs() <= 8.64e15 { t.trunc() + 0.0 } else { f64::NAN } }

impl Vm {
    /// Minutes the local clock is ahead of UTC at a moment.
    fn ahead(&self, t: f64) -> f64 { (self.offset)(t) * 60000.0 }
    fn utc(&self, local: f64) -> f64 { let g = local - self.ahead(local); let a = self.ahead(g); let r = local - a; if self.ahead(r) == a { r } else { local - self.ahead(local - a.min(self.ahead(local))) } }
    pub fn iso(&self, t: f64) -> Option<String> {
        if t.is_nan() { return None; }
        let p = parts(t);
        let y = if (0.0..10000.0).contains(&p[0]) { format!("{:04}", p[0]) } else { format!("{}{:06}", if p[0] < 0.0 { '-' } else { '+' }, p[0].abs()) };
        Some(format!("{y}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", p[1] + 1.0, p[2], p[3], p[4], p[5], p[6]))
    }
    fn date_text(&self, t: f64, m: i32) -> String {
        if t.is_nan() { return "Invalid Date".into(); }
        let off = if m == 3 { 0.0 } else { self.ahead(t) };
        let p = parts(t + off);
        let y = if p[0] < 0.0 { format!("-{:06}", -p[0]) } else { format!("{:04}", p[0]) };
        let (wd, mo) = (DAYS[p[7] as usize], MONTHS[p[1] as usize]);
        if m == 3 { return format!("{wd}, {:02} {mo} {y} {:02}:{:02}:{:02} GMT", p[2], p[3], p[4], p[5]); }
        let date = format!("{wd} {mo} {:02} {y}", p[2]);
        let o = off / 60000.0;
        let time = format!("{:02}:{:02}:{:02} GMT{}{:02}{:02} ({})", p[3], p[4], p[5], if o < 0.0 { '-' } else { '+' }, (o.abs() / 60.0).floor(), o.abs() % 60.0, self.zone);
        match m { 1 => date, 2 => time, _ => format!("{date} {time}") }
    }
    pub fn parse_date(&self, s: &str) -> f64 {
        let s = s.trim();
        if let Some(t) = self.parse_iso(s) { return clip(t); }
        // Anything a person might write: "Jan 5, 2026 3:04 PM GMT-0800", "5 January 2026", "1/5/2026".
        let (mut y, mut mo, mut d, mut time, mut off, mut pm): (Option<f64>, Option<f64>, Option<f64>, [f64; 3], Option<f64>, Option<bool>) = (None, None, None, [0.0; 3], None, None);
        let b: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if c == '(' { while i < b.len() && b[i] != ')' { i += 1; } i += 1; continue; }
            if c.is_ascii_digit() {
                let st = i;
                while i < b.len() && b[i].is_ascii_digit() { i += 1; }
                let n: f64 = b[st..i].iter().collect::<String>().parse().unwrap_or(f64::NAN);
                if b.get(i) == Some(&':') {
                    time[0] = n;
                    for t in time.iter_mut().skip(1) { if b.get(i) != Some(&':') { break; } i += 1; let st = i; while i < b.len() && b[i].is_ascii_digit() { i += 1; } *t = b[st..i].iter().collect::<String>().parse().unwrap_or(f64::NAN); }
                    if b.get(i) == Some(&'.') { i += 1; while i < b.len() && b[i].is_ascii_digit() { i += 1; } }
                } else if matches!(b.get(i), Some('/' | '-')) && mo.is_none() && d.is_none() && i - st < 3 { let sep = b[i]; if sep == '/' || b.get(i + 1).is_some_and(|c| c.is_ascii_digit()) { mo = Some(n - 1.0); } else { d = Some(n); } i += 1; }
                else if i - st >= 3 { if y.is_some() { return f64::NAN; } y = Some(n); if matches!(b.get(i), Some('/' | '-')) { i += 1; } }
                else if d.is_none() { d = Some(n); if matches!(b.get(i), Some('/' | '-')) { i += 1; } } else if y.is_none() { y = Some(if n < 50.0 { 2000.0 + n } else { 1900.0 + n }); } else { return f64::NAN; }
                continue;
            }
            if c.is_alphabetic() {
                let st = i;
                while i < b.len() && b[i].is_alphabetic() { i += 1; }
                let w = b[st..i].iter().collect::<String>().to_ascii_lowercase();
                match w.as_str() {
                    "am" => pm = Some(false), "pm" => pm = Some(true), "z" | "gmt" | "ut" | "utc" => off = Some(off.unwrap_or(0.0)), "t" if d.is_some() => {}
                    "est" => off = Some(-300.0), "edt" => off = Some(-240.0), "cst" => off = Some(-360.0), "cdt" => off = Some(-300.0), "mst" => off = Some(-420.0), "mdt" => off = Some(-360.0), "pst" => off = Some(-480.0), "pdt" => off = Some(-420.0),
                    _ => if let Some(m) = (w.len() >= 3).then(|| MONTHS.iter().position(|m| w.starts_with(&m.to_ascii_lowercase()))).flatten() { mo = Some(m as f64); } else if !(w.len() >= 3 && DAYS.iter().any(|d| w.starts_with(&d.to_ascii_lowercase()))) && !matches!(w.as_str(), "at" | "of" | "th" | "st" | "nd" | "rd") { return f64::NAN; },
                }
                continue;
            }
            if (c == '+' || c == '-') && y.is_some() && b.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
                let st = i + 1;
                i += 1;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == ':') { i += 1; }
                let n: f64 = b[st..i].iter().filter(|c| **c != ':').collect::<String>().parse().unwrap_or(0.0);
                let n = if i - st <= 2 { n * 60.0 } else { (n / 100.0).floor() * 60.0 + n % 100.0 };
                off = Some(if c == '-' { -n } else { n });
                continue;
            }
            i += 1;
        }
        let (Some(y), Some(mo)) = (y, mo) else { return f64::NAN };
        if let Some(pm) = pm { if time[0] > 12.0 || time[0] == 0.0 { return f64::NAN; } time[0] = time[0] % 12.0 + if pm { 12.0 } else { 0.0 }; }
        let d = d.unwrap_or(1.0);
        if !(0.0..12.0).contains(&mo) || !(1.0..=31.0).contains(&d) || time[0] > 24.0 || time[1] > 59.0 || time[2] > 59.0 { return f64::NAN; }
        let t = make(&[y, mo, d, time[0], time[1], time[2], 0.0]);
        clip(match off { Some(o) => t - o * 60000.0, None => self.utc(t) })
    }
    fn parse_iso(&self, s: &str) -> Option<f64> {
        let b = s.as_bytes();
        let num = |a: usize, n: usize| -> Option<f64> { let p = b.get(a..a + n)?; p.iter().all(u8::is_ascii_digit).then(|| std::str::from_utf8(p).ok()?.parse().ok())? };
        let (y, mut i) = if matches!(b.first(), Some(b'+' | b'-')) { let y = num(1, 6)?; if b[0] == b'-' && y == 0.0 { return None; } (if b[0] == b'-' { -y } else { y }, 7) } else { (num(0, 4)?, 4) };
        let (mut m, mut d, mut t, mut off) = (1.0, 1.0, [0.0; 4], Some(0.0));
        if b.get(i) == Some(&b'-') { m = num(i + 1, 2)?; i += 3; if b.get(i) == Some(&b'-') { d = num(i + 1, 2)?; i += 3; } }
        if matches!(b.get(i), Some(b'T' | b't' | b' ')) && i + 1 < b.len() {
            t[0] = num(i + 1, 2)?;
            if b.get(i + 3) != Some(&b':') { return None; }
            t[1] = num(i + 4, 2)?;
            i += 6;
            if b.get(i) == Some(&b':') { t[2] = num(i + 1, 2)?; i += 3; if matches!(b.get(i), Some(b'.' | b',')) { let st = i + 1; i += 1; while b.get(i).is_some_and(u8::is_ascii_digit) { i += 1; } if i == st { return None; } t[3] = (format!("0.{}", &s[st..i]).parse::<f64>().ok()? * 1000.0 + 1e-9).floor(); } }
            off = match b.get(i) { Some(b'Z' | b'z') => { i += 1; Some(0.0) } Some(c @ (b'+' | b'-')) => { let h = num(i + 1, 2)?; let k = if b.get(i + 3) == Some(&b':') { 4 } else { 3 }; let mi = num(i + k, 2)?; i += k + 2; Some((h * 60.0 + mi) * if *c == b'-' { -1.0 } else { 1.0 }) } _ => None };
        }
        if i != b.len() || !(1.0..=12.0).contains(&m) || d < 1.0 || d > days(y, m, 1.0) - days(y, m - 1.0, 1.0) || t[0] > 24.0 || t[1] > 59.0 || t[2] > 59.0 || (t[0] == 24.0 && t[1] + t[2] + t[3] > 0.0) { return None; }
        let x = make(&[y, m - 1.0, d, t[0], t[1], t[2], t[3]]);
        Some(match off { Some(o) => x - o * 60000.0, None => self.utc(x) })
    }
    pub fn now(&self) -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64) }
    fn this_date(&mut self, a: A) -> R<(O, f64)> { if let Obj(o) = a.this { if let Kind::Date(t) = self.h.o(o).kind { return Ok((o, t)); } } Err(self.te("this is not a Date object.")) }
    fn fields(&mut self, a: A) -> R<[f64; 7]> {
        let mut p = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        for i in 0..a.n.min(7) { let x = self.arg(a, i); p[i as usize] = self.to_num(x)?; }
        let y = p[0].trunc();
        if (0.0..=99.0).contains(&y) { p[0] = 1900.0 + y; }
        Ok(p)
    }
    pub fn setup_time(&mut self) {
        let p = self.h.obj(self.p.object, Kind::Plain);
        self.p.date = p;
        let c = self.ctor("Date", 7, |v, a| {
            if a.nt == Undef { let t = v.now(); let s = v.date_text(t, 0); return Ok(v.h.str(&s)); }
            let t = match a.n {
                0 => v.now(),
                1 => { let x = v.arg(a, 0); if let Obj(o) = x { if let Kind::Date(t) = v.h.o(o).kind { let p = v.proto_from(a.nt, v.p.date)?; return Ok(Obj(v.h.obj(p, Kind::Date(t)))); } } let x = v.to_prim(x, k::default)?; if let Str(s) = x { let s = v.h.flat(s).to_string(); v.parse_date(&s) } else { clip(v.to_num(x)?) } }
                _ => { let p = v.fields(a)?; clip(v.utc(make(&p))) }
            };
            let p = v.proto_from(a.nt, v.p.date)?;
            Ok(Obj(v.h.obj(p, Kind::Date(t))))
        }, p, 0);
        self.fns(c, &[("now", 0, |v, _| Ok(Num(v.now())), 0), ("parse", 1, |v, a| { let x = v.arg(a, 0); let s = v.to_string(x)?; Ok(Num(v.parse_date(&s))) }, 0), ("UTC", 7, |v, a| { let p = v.fields(a)?; Ok(Num(clip(make(&p)))) }, 0)]);
        for (i, (n, len)) in [("FullYear", 3), ("Month", 2), ("Date", 1), ("Hours", 4), ("Minutes", 3), ("Seconds", 2), ("Milliseconds", 1), ("Day", 0)].iter().enumerate() {
            for u in 0..2 {
                let z = if u == 1 { "UTC" } else { "" };
                self.fns(p, &[(&format!("get{z}{n}"), 0, get, i as i32 + u * 16)]);
                if *len > 0 { self.fns(p, &[(&format!("set{z}{n}"), *len, set, i as i32 + u * 16)]); }
            }
        }
        const LIST: &[(&str, u32, F, i32)] = &[
            ("getTime", 0, |v, a| Ok(Num(v.this_date(a)?.1)), 0), ("valueOf", 0, |v, a| Ok(Num(v.this_date(a)?.1)), 0), ("getTimezoneOffset", 0, |v, a| { let t = v.this_date(a)?.1; Ok(Num(if t.is_nan() { t } else { -v.ahead(t) / 60000.0 + 0.0 })) }, 0),
            ("setTime", 1, |v, a| { let (o, _) = v.this_date(a)?; let x = v.arg(a, 0); let t = clip(v.to_num(x)?); v.h.m(o).kind = Kind::Date(t); Ok(Num(t)) }, 0),
            ("getYear", 0, |v, a| { let t = v.this_date(a)?.1; Ok(Num(if t.is_nan() { t } else { parts(t + v.ahead(t))[0] - 1900.0 })) }, 0),
            ("setYear", 1, |v, a| { let (o, t) = v.this_date(a)?; let x = v.arg(a, 0); let y = v.to_num(x)?; let l = if t.is_nan() { 0.0 } else { t + v.ahead(t) }; let q = parts(l); let y = if (0.0..=99.0).contains(&y.trunc()) { 1900.0 + y.trunc() } else { y }; let t = clip(v.utc(make(&[y, q[1], q[2], q[3], q[4], q[5], q[6]]))); v.h.m(o).kind = Kind::Date(t); Ok(Num(t)) }, 0),
            ("toString", 0, text, 0), ("toDateString", 0, text, 1), ("toTimeString", 0, text, 2), ("toUTCString", 0, text, 3), 
            ("toISOString", 0, |v, a| { let t = v.this_date(a)?.1; match v.iso(t) { Some(s) => Ok(v.h.str(&s)), None => Err(v.re("Invalid time value")) } }, 0),
            ("toJSON", 1, |v, a| { let o = v.to_obj(a.this)?; if let Num(n) = v.to_prim(Obj(o), k::number)? { if !n.is_finite() { return Ok(Null); } } let key = v.h.atom("toISOString"); v.invoke(Obj(o), key, &[]) }, 0),
        ];
        self.fns(p, LIST);
        let (u, g) = (self.h.atom("toUTCString"), self.h.atom("toGMTString"));
        let f = self.h.find(p, u).map_or(Undef, |x| self.h.o(p).slots[x.0 as usize]);
        self.h.add(p, g, f, HID);
        let tp = self.native_fn("[Symbol.toPrimitive]", 1, |v, a| {
            let Obj(o) = a.this else { return Err(v.te("Date.prototype[Symbol.toPrimitive] called on non-object")) };
            let h = match v.arg(a, 0) { Str(s) => v.h.flat(s).to_string(), _ => String::new() };
            let order = match h.as_str() { "string" | "default" => [k::toString, k::valueOf], "number" => [k::valueOf, k::toString], _ => return Err(v.te("Invalid hint")) };
            for key in order { let f = v.get(o, key)?; if v.callable(f) { let r = v.call(f, a.this, &[])?; if !matches!(r, Obj(_)) { return Ok(r); } } }
            Err(v.te("Cannot convert object to primitive value"))
        }, 0, vec![]);
        self.h.add(p, k::toPrimitive, Obj(tp), CF);
    }
}
fn text(v: &mut Vm, a: A) -> R<Val> { let t = v.this_date(a)?.1; let s = v.date_text(t, v.magic(a)); Ok(v.h.str(&s)) }
fn get(v: &mut Vm, a: A) -> R<Val> { let t = v.this_date(a)?.1; let m = v.magic(a); if t.is_nan() { return Ok(Num(t)); } Ok(Num(parts(if m >= 16 { t } else { t + v.ahead(t) })[(m & 15) as usize])) }
fn set(v: &mut Vm, a: A) -> R<Val> {
    let (o, t) = v.this_date(a)?;
    let m = v.magic(a);
    let (utc, f) = (m >= 16, (m & 15) as usize);
    let mut n = vec![];
    for i in 0..a.n.max(1).min(if f == 0 { 3 } else if f <= 2 { 3 - f as u32 } else { 7 - f as u32 }) { let x = v.arg(a, i); n.push(v.to_num(x)?); }
    if t.is_nan() && f != 0 { return Ok(Num(t)); }
    let t = if t.is_nan() { 0.0 } else if utc { t } else { t + v.ahead(t) };
    let q = parts(t);
    let mut p = [q[0], q[1], q[2], q[3], q[4], q[5], q[6]];
    for (i, x) in n.into_iter().enumerate() { p[f + i] = x; }
    let t = make(&p);
    let t = clip(if utc { t } else { v.utc(t) });
    v.h.m(o).kind = Kind::Date(t);
    Ok(Num(t))
}
