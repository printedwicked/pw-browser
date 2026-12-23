//! Whole numbers of any size: sign and magnitude, 32 bits a digit.

use std::cmp::Ordering;

#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Big { pub neg: bool, pub d: Vec<u32> }

fn trim(d: &mut Vec<u32>) { while d.last() == Some(&0) { d.pop(); } }
fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering { a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev())) }
fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let (mut out, mut c) = (Vec::with_capacity(a.len() + 1), 0u64);
    for i in 0..a.len() { c += a[i] as u64 + *b.get(i).unwrap_or(&0) as u64; out.push(c as u32); c >>= 32; }
    if c > 0 { out.push(c as u32); }
    out
}
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (mut out, mut c) = (Vec::with_capacity(a.len()), 0i64);
    for i in 0..a.len() { c += a[i] as i64 - *b.get(i).unwrap_or(&0) as i64; out.push(c as u32); c >>= 32; }
    trim(&mut out);
    out
}
fn small_div(d: &mut Vec<u32>, by: u32) -> u32 {
    let mut r = 0u64;
    for x in d.iter_mut().rev() { r = r << 32 | *x as u64; *x = (r / by as u64) as u32; r %= by as u64; }
    trim(d);
    r as u32
}
impl Big {
    fn make(neg: bool, mut d: Vec<u32>) -> Big { trim(&mut d); Big { neg: neg && !d.is_empty(), d } }
    pub fn from_i64(n: i64) -> Big { Big { neg: n < 0, ..Big::from_u64(n.unsigned_abs()) } }
    pub fn from_u64(n: u64) -> Big { Big::make(false, vec![n as u32, (n >> 32) as u32]) }
    /// A whole float, exactly.
    pub fn from_f64(n: f64) -> Big {
        let bits = n.abs().to_bits();
        let e = (bits >> 52) as i32 - 1075;
        let m = Big::from_u64(bits & ((1 << 52) - 1) | 1 << 52);
        let mut b = if n == 0.0 { Big::default() } else if e >= 0 { m.shl(e as usize) } else { m.shr_trunc(-e as usize) };
        b.neg = n < 0.0 && !b.d.is_empty();
        b
    }
    pub fn is_zero(&self) -> bool { self.d.is_empty() }
    pub fn neg(&self) -> Big { Big::make(!self.neg, self.d.clone()) }
    pub fn add(&self, o: &Big) -> Big {
        if self.neg == o.neg { return Big::make(self.neg, add_mag(&self.d, &o.d)); }
        match cmp_mag(&self.d, &o.d) { Ordering::Less => Big::make(o.neg, sub_mag(&o.d, &self.d)), _ => Big::make(self.neg, sub_mag(&self.d, &o.d)) }
    }
    pub fn sub(&self, o: &Big) -> Big { self.add(&o.neg()) }
    pub fn mul(&self, o: &Big) -> Big {
        let mut out = vec![0u32; self.d.len() + o.d.len()];
        for (i, &a) in self.d.iter().enumerate() {
            let mut c = 0u64;
            for (j, &b) in o.d.iter().enumerate() { c += a as u64 * b as u64 + out[i + j] as u64; out[i + j] = c as u32; c >>= 32; }
            out[i + o.d.len()] = c as u32;
        }
        Big::make(self.neg != o.neg, out)
    }
    /// Quotient and remainder, rounding toward zero. The divisor must not be zero.
    pub fn divrem(&self, o: &Big) -> (Big, Big) {
        if cmp_mag(&self.d, &o.d) == Ordering::Less { return (Big::default(), self.clone()); }
        if o.d.len() == 1 {
            let mut q = self.d.clone();
            let r = small_div(&mut q, o.d[0]);
            return (Big::make(self.neg != o.neg, q), Big::make(self.neg, vec![r]));
        }
        // Knuth's algorithm D.
        let s = o.d[o.d.len() - 1].leading_zeros() as usize;
        let v = Big::make(false, o.d.clone()).shl(s).d;
        let mut u = Big::make(false, self.d.clone()).shl(s).d;
        u.resize(self.d.len() + 1, 0);
        let (n, m) = (v.len(), u.len() - v.len());
        let mut q = vec![0u32; m];
        for j in (0..m).rev() {
            let top = (u[j + n] as u64) << 32 | u[j + n - 1] as u64;
            let (mut qh, mut rh) = (top / v[n - 1] as u64, top % v[n - 1] as u64);
            while qh >> 32 != 0 || qh * v[n - 2] as u64 > (rh << 32 | u[j + n - 2] as u64) { qh -= 1; rh += v[n - 1] as u64; if rh >> 32 != 0 { break; } }
            let (mut b, mut c) = (0i64, 0u64);
            for i in 0..n { c += qh * v[i] as u64; b += u[i + j] as i64 - (c as u32) as i64; u[i + j] = b as u32; b >>= 32; c >>= 32; }
            b += u[j + n] as i64 - c as i64;
            u[j + n] = b as u32;
            if b < 0 {
                qh -= 1;
                let mut c = 0u64;
                for i in 0..n { c += u[i + j] as u64 + v[i] as u64; u[i + j] = c as u32; c >>= 32; }
                u[j + n] = u[j + n].wrapping_add(c as u32);
            }
            q[j] = qh as u32;
        }
        (Big::make(self.neg != o.neg, q), Big::make(self.neg, Big::make(false, u).shr_trunc(s).d))
    }
    pub fn pow(&self, mut e: u64) -> Big {
        let (mut b, mut r) = (self.clone(), Big::from_u64(1));
        while e > 0 { if e & 1 == 1 { r = r.mul(&b); } e >>= 1; if e > 0 { b = b.mul(&b); } }
        r
    }
    pub fn shl(&self, n: usize) -> Big {
        let (w, b) = (n / 32, n % 32);
        let mut out = vec![0; w];
        let mut c = 0u64;
        for &x in &self.d { c |= (x as u64) << b; out.push(c as u32); c >>= 32; }
        out.push(c as u32);
        Big::make(self.neg, out)
    }
    fn shr_trunc(&self, n: usize) -> Big {
        let (w, b) = (n / 32, n % 32);
        let d = self.d.get(w..).unwrap_or(&[]);
        Big::make(self.neg, (0..d.len()).map(|i| ((d[i] as u64 | (*d.get(i + 1).unwrap_or(&0) as u64) << 32) >> b) as u32).collect())
    }
    /// Shift right, rounding down.
    pub fn shr(&self, n: usize) -> Big {
        let q = self.shr_trunc(n);
        if self.neg && q.shl(n) != *self { q.sub(&Big::from_u64(1)) } else { q }
    }
    /// Two's complement digits, `n` of them.
    fn twos(&self, n: usize) -> Vec<u32> {
        let mut d = self.d.clone();
        d.resize(n, 0);
        if self.neg { let mut c = 1u64; for x in &mut d { c += !*x as u64; *x = c as u32; c >>= 32; } }
        d
    }
    fn from_twos(mut d: Vec<u32>) -> Big {
        let neg = d.last().is_some_and(|x| x >> 31 == 1);
        if neg { let mut c = 1u64; for x in &mut d { c += !*x as u64; *x = c as u32; c >>= 32; } }
        Big::make(neg, d)
    }
    pub fn bits(&self, o: &Big, f: fn(u32, u32) -> u32) -> Big {
        let n = self.d.len().max(o.d.len()) + 1;
        Big::from_twos(self.twos(n).into_iter().zip(o.twos(n)).map(|(a, b)| f(a, b)).collect())
    }
    pub fn as_n(&self, bits: usize, signed: bool) -> Big {
        if bits == 0 { return Big::default(); }
        if self.d.len() * 32 + 1 < bits && !self.neg { return self.clone(); }
        let n = bits.div_ceil(32) + 1;
        let mut d = self.twos(n.max(self.d.len() + 1));
        d.truncate(n);
        for i in bits..n * 32 { d[i / 32] &= !(1 << (i % 32)); }
        if signed && d[(bits - 1) / 32] >> ((bits - 1) % 32) & 1 == 1 { return Big::make(false, d).sub(&Big::from_u64(1).shl(bits)); }
        Big::make(false, d)
    }
    pub fn to_u64(&self) -> u64 { let d = self.twos(3); d[0] as u64 | (d[1] as u64) << 32 }
    pub fn to_f64(&self) -> f64 {
        let bits = self.bit_len();
        if bits > 1024 { return if self.neg { f64::NEG_INFINITY } else { f64::INFINITY }; }
        let m = if bits <= 64 { self.abs_u64() as f64 } else {
            let s = bits - 64;
            let t = self.shr_trunc(s);
            let sticky = t.shl(s).d != self.d;
            ((t.abs_u64() | sticky as u64) as f64) * 2f64.powi(s as i32)
        };
        if self.neg { -m } else { m }
    }
    fn abs_u64(&self) -> u64 { *self.d.first().unwrap_or(&0) as u64 | (*self.d.get(1).unwrap_or(&0) as u64) << 32 }
    pub fn bit_len(&self) -> usize { self.d.len() * 32 - self.d.last().map_or(0, |x| x.leading_zeros() as usize) }
    pub fn compare(&self, o: &Big) -> Ordering {
        match (self.neg, o.neg) { (false, true) => Ordering::Greater, (true, false) => Ordering::Less, (n, _) => { let c = cmp_mag(&self.d, &o.d); if n { c.reverse() } else { c } } }
    }
    pub fn cmp_f64(&self, n: f64) -> Option<Ordering> {
        if n.is_nan() { return None; }
        if n.is_infinite() { return Some(if n > 0.0 { Ordering::Less } else { Ordering::Greater }); }
        let t = n.trunc();
        Some(self.compare(&Big::from_f64(t)).then(if n > t { Ordering::Less } else if n < t { Ordering::Greater } else { Ordering::Equal }))
    }
    pub fn text(&self, radix: u32) -> String {
        if self.d.is_empty() { return "0".into(); }
        let mut chunk = (radix, 1);
        while (chunk.0 as u64 * radix as u64) < 1 << 32 { chunk = (chunk.0 * radix, chunk.1 + 1); }
        let (mut d, mut out) = (self.d.clone(), vec![]);
        while !d.is_empty() {
            let mut r = small_div(&mut d, chunk.0);
            for _ in 0..chunk.1 { out.push(char::from_digit(r % radix, radix).unwrap_or('0')); r /= radix; if r == 0 && d.is_empty() { break; } }
        }
        while out.len() > 1 && out.last() == Some(&'0') { out.pop(); }
        if self.neg { out.push('-'); }
        out.iter().rev().collect()
    }
    pub fn digits(s: &str, radix: u32) -> Option<Big> {
        if s.is_empty() { return None; }
        let mut d: Vec<u32> = vec![];
        for c in s.chars() {
            let mut c = c.to_digit(radix)? as u64;
            for x in &mut d { c += *x as u64 * radix as u64; *x = c as u32; c >>= 32; }
            if c > 0 { d.push(c as u32); }
        }
        Some(Big::make(false, d))
    }
    /// Text the way `BigInt("...")` reads it.
    pub fn parse(s: &str) -> Option<Big> {
        let t = s.trim_matches(super::num::blank);
        if t.is_empty() { return Some(Big::default()); }
        let low = t.to_ascii_lowercase();
        for (p, r) in [("0x", 16), ("0o", 8), ("0b", 2)] { if let Some(x) = low.strip_prefix(p) { return Big::digits(x, r); } }
        let (neg, t) = match t.strip_prefix('-') { Some(t) => (true, t), None => (false, t.strip_prefix('+').unwrap_or(t)) };
        Big::digits(t, 10).map(|b| Big::make(neg, b.d))
    }
}
