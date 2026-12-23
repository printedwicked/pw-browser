//! The crawler: finds the words worth marking on a laid-out page, walks a spider over them, and decides where to go next
//! on the same site. Everything here is in page units and knows nothing about windows.
//!
//! What gets marked is found, not decoration: names of other pages he has read or kept, links onward, job and version
//! numbers, words for trouble, and the page's own key words (used here far more than on the pages read before it).

use crate::ink::Ink;
use crate::layout::{Metrics, Page, Paint, Rect};
use crate::{site, url};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    /// A page or site he already knows.
    Known,
    /// A link to a page on this site that hasn't been walked.
    Onward,
    Number,
    Trouble,
    Term,
}

impl Kind {
    pub fn color(self) -> (u8, u8, u8) {
        match self {
            Kind::Known => (64, 200, 235),
            Kind::Onward => (217, 179, 106),
            Kind::Number => (240, 96, 200),
            Kind::Trouble => (250, 190, 40),
            Kind::Term => (70, 205, 120),
        }
    }
    pub fn name(self) -> &'static str {
        ["a page you know", "a way onward", "number", "trouble", "key word"][self as usize]
    }
}

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    /// Lower case, without its punctuation.
    pub bare: String,
    pub r: Rect,
}

#[derive(Clone, Debug)]
pub struct Mark {
    pub kind: Kind,
    /// First word, and how many.
    at: usize,
    len: usize,
    pub text: String,
    /// The page a `Known` or `Onward` mark points at.
    pub to: String,
    pub boxes: Vec<Rect>,
    pub on: bool,
    /// Seconds since the spider touched it.
    pub age: f32,
}

const MOST_WORDS: usize = 1600;
/// Pages one press of "Follow" may open.
pub const MOST_PAGES: usize = 40;

const STOP: &str = " about above after again against also although always among another because been before being below between both came cannot could does doing done down during each either else even ever every first from further gave goes going have having here hers himself into itself just less like made make many might more most much must near need never next none nothing only onto other ours over same shall should since some still such than that their them then there these they this those though through thus together took toward under until upon used uses using very want well were what when where whether which while whom whose will with within without would your yours page pages home menu click read view show hide close open search skip content privacy terms cookie cookies login sign share said says https http html com www ";
/// Words that sit in many titles: matching them would mark half of every page.
const PLAIN: &str = " blog news shop store contact products product services service welcome online official website help support account main index gallery projects project events event article articles guide docs documentation login new tab ";
const TROUBLE: &str = " fail fails failed failing failure failures error errors broken crash crashed crashes blocked stuck refused denied missing timeout stale outage leak leaked warning unsafe vulnerable vulnerability lost corrupt corrupted conflict overdue recall recalled deprecated expired ";
/// Addresses that might do something when opened. The spider only ever looks.
const DOES: [&str; 26] = ["logout", "log-out", "signout", "sign-out", "log_out", "sign_out", "logoff", "delete", "remove", "unsubscribe", "cart", "checkout", "add-to", "add_to", "buy", "purchase", "subscribe", "action=", "do=", "/admin", "/wp-admin", "confirm", "cancel", "vote", "/api/", "download"];

fn is(list: &str, w: &str) -> bool {
    list.contains(&format!(" {w} "))
}

fn bare(w: &str) -> String {
    let l = w.to_lowercase();
    let l = l.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '#').trim_end_matches(|c: char| !c.is_alphanumeric());
    l.strip_suffix("'s").or(l.strip_suffix("\u{2019}s")).unwrap_or(l).to_string()
}

/// The page's visible words in reading order, each with its own box.
pub fn words(v: &Page, m: &mut dyn Metrics) -> Vec<Word> {
    let mut out = vec![];
    for i in &v.items {
        let Paint::Text { text, font, color, .. } = &i.paint else { continue };
        if i.fixed || color.3 < 40 || i.r.w < 3.0 || font.size10 < 80 || i.r.x + i.r.w < 0.0 || i.r.y + i.r.h < 0.0 || i.clip.is_some_and(|c| c.intersect(i.r).w < 2.0 || c.intersect(i.r).h < 4.0) {
            continue;
        }
        // The item's own width decides; the font only says how to share it out.
        let whole = m.width(text, font).max(0.1);
        let mut from = None;
        for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
            match (c.is_whitespace(), from) {
                (false, None) => from = Some(at),
                (true, Some(s)) => {
                    from = None;
                    let (a, b) = (m.width(&text[..s], font) / whole, m.width(&text[..at], font) / whole);
                    out.push(Word { text: text[s..at].into(), bare: bare(&text[s..at]), r: Rect::new(i.r.x + a * i.r.w, i.r.y, (b - a) * i.r.w, i.r.h) });
                }
                _ => {}
            }
        }
        if out.len() >= MOST_WORDS {
            break;
        }
    }
    out
}

/// How far down the window a bar that stays put along the top reaches: the page goes by under it, and so do the marks.
pub fn bar(v: &Page, seen: (f32, f32)) -> f32 {
    let mut end = 0.0f32;
    for (_, r, fixed) in &v.boxes {
        if *fixed && r.y <= end + 1.0 && r.y + r.h > end && r.w >= seen.0 * 0.8 && r.y + r.h <= seen.1 * 0.3 {
            end = r.y + r.h;
        }
    }
    end
}

/// The part of a title that names the thing, if it is distinct enough to look for in other pages.
pub fn name_of(title: &str) -> Option<String> {
    let first = title.split([" - ", " | ", " \u{2013} ", " \u{2014} ", " \u{b7} ", ": "].iter().find(|s| title.contains(**s)).copied().unwrap_or("\u{0}")).next()?;
    let ws: Vec<String> = first.split_whitespace().map(bare).filter(|w| !w.is_empty()).collect();
    let n = ws.join(" ");
    let useful = ws.iter().any(|w| w.len() > 3 && !is(STOP, w) && !is(PLAIN, w));
    (useful && (1..=5).contains(&ws.len()) && n.len() > 4).then_some(n)
}

/// What the pages read so far have in common, so that what is special about this one stands out.
#[derive(Default)]
pub struct Sense {
    seen_in: HashMap<String, u32>,
    pages: u32,
    /// Names to look for: name -> address.
    pub names: HashMap<String, String>,
}

/// How often each real word is used.
pub fn counts<'a>(ws: impl Iterator<Item = &'a str>) -> HashMap<&'a str, u32> {
    let mut tf = HashMap::new();
    for w in ws {
        if w.len() > 3 && !is(STOP, w) && w.chars().all(|c| c.is_alphabetic() || c == '-') {
            *tf.entry(w).or_insert(0) += 1;
        }
    }
    tf
}

impl Sense {
    pub fn learn(&mut self, words: &[Word]) {
        self.pages += 1;
        for w in counts(words.iter().map(|w| w.bare.as_str())).into_keys() {
            *self.seen_in.entry(w.into()).or_insert(0) += 1;
        }
    }

    /// The page's key words, best first.
    pub fn terms(&self, words: &[Word], most: usize) -> Vec<String> {
        let mut t: Vec<(f32, &str)> = counts(words.iter().map(|w| w.bare.as_str())).into_iter().map(|(w, n)| {
            let rare = ((1.0 + self.pages as f32) / *self.seen_in.get(w).unwrap_or(&1) as f32 + 0.6).ln();
            ((1.0 + (n as f32).ln()) * rare * (1.0 + w.chars().count().min(12) as f32 / 18.0), w)
        }).collect();
        t.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
        t.into_iter().take(most).map(|x| x.1.to_string()).collect()
    }

    /// `ways` are the page's links: (box, address, already walked).
    pub fn marks(&self, words: &[Word], here: &str, ways: &[(Rect, String, bool)]) -> Vec<Mark> {
        let terms: HashSet<String> = self.terms(words, (words.len() / 28).clamp(4, 12)).into_iter().collect();
        let longest = self.names.keys().map(|n| n.split(' ').count()).max().unwrap_or(0).min(5);
        let here = url::without_fragment(here).trim_end_matches('/');
        let (mut out, mut used, mut left): (Vec<Mark>, HashSet<String>, HashMap<Kind, usize>) = (vec![], HashSet::new(), HashMap::new());
        for (k, n) in [(Kind::Known, 7), (Kind::Onward, 7), (Kind::Number, 5), (Kind::Trouble, 6), (Kind::Term, 12)] {
            left.insert(k, n);
        }
        let mut i = 0;
        while i < words.len() {
            let w = &words[i];
            let mut hit: Option<(Kind, usize, String, String)> = None;
            for n in (1..=longest.min(words.len() - i)).rev() {
                let name = words[i..i + n].iter().map(|w| w.bare.as_str()).collect::<Vec<_>>().join(" ");
                if let Some(to) = self.names.get(&name).filter(|t| url::without_fragment(t).trim_end_matches('/') != here) {
                    hit = Some((Kind::Known, n, name, to.clone()));
                    break;
                }
            }
            if hit.is_none() {
                let (cx, cy) = (w.r.x + w.r.w / 2.0, w.r.y + w.r.h / 2.0);
                if let Some((b, to, _)) = ways.iter().find(|l| !l.2 && l.0.contains(cx, cy)).filter(|l| !used.contains(&l.1)) {
                    let n = words[i..].iter().take(8).take_while(|x| b.contains(x.r.x + x.r.w / 2.0, x.r.y + x.r.h / 2.0)).count().max(1);
                    hit = Some((Kind::Onward, n, to.clone(), to.clone()));
                } else if number(&w.bare) {
                    hit = Some((Kind::Number, 1, w.bare.clone(), String::new()));
                } else if is(TROUBLE, &w.bare) {
                    hit = Some((Kind::Trouble, 1, w.bare.clone(), String::new()));
                } else if terms.contains(&w.bare) {
                    hit = Some((Kind::Term, 1, w.bare.clone(), String::new()));
                }
            }
            let Some((kind, len, key, to)) = hit else {
                i += 1;
                continue;
            };
            let room = left.get_mut(&kind).filter(|n| **n > 0);
            if let (Some(room), true) = (room, used.insert(key)) {
                *room -= 1;
                let text = words[i..i + len].iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
                out.push(Mark { kind, at: i, len, text, to, boxes: joined(&words[i..i + len]), on: false, age: 0.0 });
            }
            i += len;
        }
        out
    }
}

fn number(w: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.len() < 7 && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(n) = w.strip_prefix('#') {
        return digits(n);
    }
    let v = w.strip_prefix('v').unwrap_or(w);
    let dots = v.matches('.').count();
    v.split('.').all(digits) && dots > 0 && (dots > 1 || v.len() < w.len())
}

/// One box per line of text.
fn joined(ws: &[Word]) -> Vec<Rect> {
    let mut v: Vec<Rect> = vec![];
    for w in ws {
        match v.last_mut() {
            Some(l) if (l.y - w.r.y).abs() < 2.0 && w.r.x >= l.x => l.w = w.r.x + w.r.w - l.x,
            _ => v.push(w.r),
        }
    }
    v
}

// ---- the spider

struct Foot {
    /// -1 left, 1 right; where it reaches, from the way it faces.
    side: f32,
    turn: f32,
    reach: f32,
    at: (f32, f32),
    from: (f32, f32),
    to: (f32, f32),
    /// 0 lifting, 1 down.
    t: f32,
}

pub struct Spider {
    pub at: (f32, f32),
    go: (f32, f32),
    facing: f32,
    feet: Vec<Foot>,
    fresh: bool,
}

impl Default for Spider {
    fn default() -> Self {
        let feet = (0..8).map(|i| {
            let side = if i < 4 { -1.0 } else { 1.0 };
            let n = i % 4;
            Foot { side, turn: (0.5 + n as f32 * 0.68) * side, reach: if n == 0 || n == 3 { 48.0 } else { 40.0 }, at: (0.0, 0.0), from: (0.0, 0.0), to: (0.0, 0.0), t: 1.0 }
        });
        Spider { at: (0.0, 0.0), go: (0.0, 0.0), facing: 1.57, feet: feet.collect(), fresh: true }
    }
}

impl Spider {
    fn drop_at(&mut self, x: f32, y: f32) {
        self.at = (x, y);
        self.go = (0.0, 0.0);
        self.fresh = false;
        for f in &mut self.feet {
            f.at = (x, y);
            f.t = 1.0;
        }
    }

    /// Walk towards a point; true once there.
    fn walk(&mut self, to: Option<(f32, f32)>, dt: f32) -> bool {
        let mut there = false;
        if let Some(to) = to {
            let (dx, dy) = (to.0 - self.at.0, to.1 - self.at.1);
            let d = dx.hypot(dy);
            there = d < 9.0;
            let speed = if there { 0.0 } else { (160.0 + d * 1.6).min(1900.0) };
            let k = (dt * if there { 14.0 } else { 7.0 }).min(1.0);
            let d = d.max(0.01);
            self.go.0 += (dx / d * speed - self.go.0) * k;
            self.go.1 += (dy / d * speed - self.go.1) * k;
        } else {
            let k = 0.02f32.powf(dt);
            self.go = (self.go.0 * k, self.go.1 * k);
        }
        // Never past the mark in one step.
        self.at.0 += self.go.0 * dt;
        self.at.1 += self.go.1 * dt;
        if self.go.0.hypot(self.go.1) > 12.0 {
            let d = self.go.1.atan2(self.go.0) - self.facing;
            self.facing += d.sin().atan2(d.cos()) * (dt * 6.0).min(1.0);
        }
        let fast = (self.go.0.hypot(self.go.1) / 400.0).max(1.0);
        for i in 0..8 {
            let other_up = self.feet[(i + 4) % 8].t < 1.0;
            let (at, go, facing) = (self.at, self.go, self.facing);
            let f = &mut self.feet[i];
            let home = (at.0 + (facing + f.turn).cos() * f.reach + go.0 * 0.07, at.1 + (facing + f.turn).sin() * f.reach + go.1 * 0.07);
            if f.t < 1.0 {
                f.t = (f.t + dt * 9.0 * fast).min(1.0);
                f.at = (f.from.0 + (f.to.0 - f.from.0) * f.t, f.from.1 + (f.to.1 - f.from.1) * f.t);
            } else if (home.0 - f.at.0).hypot(home.1 - f.at.1) > if other_up { 34.0 } else { 18.0 } {
                (f.from, f.to, f.t) = (f.at, home, 0.0);
            }
            // A foot never trails further than a leg can stretch.
            let (dx, dy) = (f.at.0 - at.0, f.at.1 - at.1);
            let d = dx.hypot(dy);
            if d > 66.0 {
                f.at = (at.0 + dx / d * 66.0, at.1 + dy / d * 66.0);
            }
        }
        there
    }

    /// `k` is pixels per page unit; `o` is where the page's corner sits; `size` how large to draw it.
    fn draw(&self, ink: &mut Ink, k: f32, o: (f32, f32), size: f32, top: f32) {
        let p = |x: f32, y: f32| (x * k + o.0, y * k + o.1);
        let (dark, leg) = ((20, 16, 12), (232, 200, 134));
        let (cx, cy) = p(self.at.0, self.at.1);
        ink.line((cx, top), (cx, cy), 1.0 * size, (150, 140, 120), 0.45);
        // Dark edges first, so it reads on a white page and on a black one.
        for (color, more, a) in [(dark, 2.4, 0.8), (leg, 0.0, 1.0)] {
            for f in &self.feet {
                let lift = (f.t * std::f32::consts::PI).sin() * 7.0;
                let (ex, ey) = (f.at.0, f.at.1 - lift);
                let (bx, by) = (self.at.0 + (self.facing + f.turn).cos() * 6.0, self.at.1 + (self.facing + f.turn).sin() * 6.0);
                let d = (ex - bx).hypot(ey - by).max(1.0);
                let bend = (31.0f32 * 31.0 - d * d / 4.0).max(60.0).sqrt() * 0.62;
                let knee = ((bx + ex) / 2.0 - (ey - by) / d * bend * f.side, (by + ey) / 2.0 + (ex - bx) / d * bend * f.side);
                let (b, kn, e) = (p(bx, by), p(knee.0, knee.1), p(ex, ey));
                ink.line(b, kn, (2.3 + more) * size, color, a);
                ink.line(kn, e, (1.5 + more) * size, color, a);
            }
        }
        let (c, s) = (self.facing.cos(), self.facing.sin());
        let on = |f: f32, r: f32| p(self.at.0 + c * f - s * r, self.at.1 + s * f + c * r);
        for (f, r, long, color) in [(-13.0, 9.6, 7.0, leg), (3.0, 6.6, 2.2, (255, 244, 220))] {
            let (a, b) = (on(f - long / 2.0, 0.0), on(f + long / 2.0, 0.0));
            ink.line(a, b, (r * 2.0 + 2.4) * k, dark, 0.8);
            ink.line(a, b, r * 2.0 * k, color, 1.0);
        }
        for r in [-2.4, 2.4] {
            ink.dot(on(7.0, r), 1.5 * k, dark, 1.0);
        }
    }
}

// ---- the walk

/// What a step asks of the window.
#[derive(Default, Debug)]
pub struct Did {
    pub marked: Vec<Mark>,
    /// Slide the page so its top is here.
    pub scroll: Option<f32>,
    /// Open this page next.
    pub go: Option<String>,
    /// Something to say, once.
    pub say: Option<String>,
}

#[derive(Default)]
pub struct Walk {
    pub sense: Sense,
    words: Vec<Word>,
    pub marks: Vec<Mark>,
    spider: Spider,
    target: usize,
    wait: f32,
    /// Seconds the person's own scrolling is left alone.
    pub hold: f32,
    pub paused: bool,
    /// Go from page to page by itself.
    pub follow: bool,
    /// Moving things are switched off in Windows: marks appear at once.
    pub still: bool,
    pub here: String,
    host: String,
    ahead: VecDeque<(String, String)>,
    walked: HashSet<String>,
    opened: usize,
    /// Paths robots.txt closes, for the site in `host`; `None` until it has been read.
    pub shut: Option<Vec<String>>,
    ended: bool,
}

pub fn key(u: &str) -> String {
    url::without_fragment(u).trim_end_matches('/').to_ascii_lowercase()
}

/// A page the spider may open by itself: on this site, not a file, and nothing that might do something.
pub fn walkable(u: &str, host: &str, shut: &[String]) -> bool {
    let low = u.to_ascii_lowercase();
    let Some((scheme, _, path)) = url::split(&low) else { return false };
    let path = if path.is_empty() { "/" } else { path };
    matches!(scheme, "http" | "https") && site::host(&low) == host && !site::is_file(u) && !DOES.iter().any(|d| path.contains(d)) && !shut.iter().any(|s| path.starts_with(&s.to_ascii_lowercase()))
}

impl Walk {
    fn ways(&self, links: &[(Rect, String)]) -> Vec<(Rect, String, bool)> {
        let here = key(&self.here);
        links.iter().filter(|l| key(&l.1) != here && walkable(&l.1, &self.host, &[])).map(|l| (l.0, url::without_fragment(&l.1).to_string(), self.walked.contains(&key(&l.1)))).collect()
    }

    /// A page is in front. Returns the pages found here that weren't known yet: (address, the words of its link).
    pub fn arrive(&mut self, address: &str, words: Vec<Word>, links: &[(Rect, String)]) -> Vec<String> {
        let h = site::host(address);
        if h != self.host {
            // Another site: a crawl never wanders, it stops at the door.
            (self.host, self.shut, self.follow) = (h, None, false);
            self.ahead.clear();
        }
        self.here = address.into();
        self.walked.insert(key(address));
        self.ahead.retain(|a| key(&a.0) != key(address));
        self.sense.learn(&words);
        let ways = self.ways(links);
        self.marks = self.sense.marks(&words, address, &ways);
        self.words = words;
        (self.target, self.wait, self.ended, self.spider.fresh) = (0, 0.5, false, true);
        let mut new = vec![];
        for (_, u, walked) in ways {
            if !walked && self.ahead.len() < 400 && !self.ahead.iter().any(|a| key(&a.0) == key(&u)) {
                self.ahead.push_back((u.clone(), address.into()));
                new.push(u);
            }
        }
        new
    }

    /// The same page, laid out again: pictures arrived, the window changed, or a script moved things.
    pub fn again(&mut self, words: Vec<Word>, links: &[(Rect, String)]) {
        if words.len() == self.words.len() && words.iter().zip(&self.words).all(|(a, b)| a.bare == b.bare) {
            for m in &mut self.marks {
                m.boxes = joined(&words[m.at..m.at + m.len]);
            }
            self.words = words;
            return;
        }
        // What was marked stays marked, by its words.
        let on: HashSet<String> = self.marks.iter().filter(|m| m.on).map(|m| m.text.clone()).collect();
        let grew = words.len() > self.words.len() * 3 / 2;
        self.marks = self.sense.marks(&words, &self.here, &self.ways(links));
        for m in &mut self.marks {
            (m.on, m.age) = (on.contains(&m.text), 9.0);
        }
        self.words = words;
        self.target = 0;
        if grew {
            self.ended = false;
        }
    }

    pub fn left(&self) -> usize {
        self.ahead.len()
    }
    pub fn done(&self) -> (usize, usize) {
        (self.marks.iter().filter(|m| m.on).count(), self.marks.len())
    }

    pub fn set_follow(&mut self, on: bool) {
        (self.follow, self.opened) = (on, 0);
        if on {
            self.paused = false;
        }
    }

    fn next_page(&mut self, did: &mut Did) {
        let Some(shut) = &self.shut else { return };
        while let Some((u, _)) = self.ahead.pop_front() {
            if self.walked.contains(&key(&u)) || !walkable(&u, &self.host, shut) {
                continue;
            }
            if self.opened >= MOST_PAGES {
                self.ahead.push_front((u, String::new()));
                self.follow = false;
                did.say = Some(format!("Stopped after {MOST_PAGES} pages. Press Follow the site for more."));
                return;
            }
            self.opened += 1;
            // Even if it never loads, it isn't tried twice.
            self.walked.insert(key(&u));
            did.go = Some(u);
            return;
        }
        self.follow = false;
        did.say = Some("That's every page I could reach on this site.".into());
    }

    /// `view` is the page's visible top and height; `tall` its whole height.
    pub fn step(&mut self, dt: f32, view: (f32, f32), tall: f32, wide: f32) -> Did {
        let mut did = Did::default();
        for m in self.marks.iter_mut().filter(|m| m.on) {
            m.age += dt;
        }
        self.hold = (self.hold - dt).max(0.0);
        if self.paused {
            self.spider.walk(None, dt);
            return did;
        }
        self.wait -= dt;
        while self.marks.get(self.target).is_some_and(|m| m.on) {
            self.target += 1;
        }
        if self.still {
            if self.target < self.marks.len() {
                for m in self.marks.iter_mut().filter(|m| !m.on) {
                    (m.on, m.age) = (true, 9.0);
                    did.marked.push(m.clone());
                }
                self.wait = 6.0;
            } else if self.wait <= 0.0 && self.follow {
                self.next_page(&mut did);
                self.wait = 6.0;
            }
            return did;
        }
        let goal = self.marks.get(self.target).and_then(|m| m.boxes.last()).map(|b| (b.x + b.w / 2.0, b.y + b.h / 2.0));
        if self.spider.fresh {
            let x = goal.map_or(wide / 2.0, |g| g.0 + 50.0).clamp(30.0, (wide - 30.0).max(30.0));
            self.spider.drop_at(x, view.0 - 40.0);
        }
        let there = self.spider.walk(goal.filter(|_| self.wait < 0.12).or(goal.is_none().then_some((self.spider.at.0, self.spider.at.1.max(view.0 + 70.0)))), dt);
        if let Some(g) = goal {
            if self.hold <= 0.0 {
                let to = (g.1 - view.1 * 0.42).clamp(0.0, (tall - view.1).max(0.0));
                if (to - view.0).abs() > 1.5 {
                    did.scroll = Some(view.0 + (to - view.0) * (dt * 3.2).min(1.0));
                }
            }
            if there && self.wait <= 0.0 {
                let m = &mut self.marks[self.target];
                (m.on, m.age) = (true, 0.0);
                self.wait = if matches!(m.kind, Kind::Known | Kind::Trouble) { 0.55 } else { 0.24 };
                did.marked.push(m.clone());
                self.target += 1;
                if self.target >= self.marks.len() {
                    self.wait = 1.8;
                }
            }
        } else if self.wait <= 0.0 && !self.ended {
            if self.follow {
                self.next_page(&mut did);
                self.ended = did.go.is_some() || !self.follow;
            }
        }
        did
    }

    /// Draw the marks and the spider over the page. `k` pixels per page unit, `o` where the page's corner is.
    pub fn draw(&self, ink: &mut Ink, k: f32, o: (f32, f32), dpi: f32) {
        let top = ink.clip.1 as f32;
        let (mut last, on): (Option<(f32, f32)>, Vec<&Mark>) = (None, self.marks.iter().filter(|m| m.on).collect());
        for m in &on {
            let c = m.kind.color();
            let flash = (1.0 - m.age / 0.45).max(0.0);
            for b in &m.boxes {
                let (x, y, w, h) = (b.x * k + o.0, b.y * k + o.1, b.w * k, b.h * k);
                ink.fill(x - 2.0, y, w + 4.0, h, c, 0.24 + 0.5 * flash);
                ink.fill(x - 2.0, y + h - 2.0 * dpi, w + 4.0, 2.0 * dpi, c, 0.95);
            }
        }
        if self.still {
            return;
        }
        // Silk: the last few marks stay tied to the spider and to each other.
        let from = on.len().saturating_sub(6);
        for (i, m) in on.iter().enumerate().skip(from) {
            let Some(b) = m.boxes.last() else { continue };
            let p = ((b.x + b.w / 2.0) * k + o.0, (b.y + b.h) * k + o.1);
            if let Some(l) = last {
                ink.curve(l, ((l.0 + p.0) / 2.0, (l.1 + p.1) / 2.0 + 16.0 * dpi), p, 1.2 * dpi, m.kind.color(), 0.3 + 0.1 * (i - from) as f32);
            }
            last = Some(p);
        }
        let s = (self.spider.at.0 * k + o.0, self.spider.at.1 * k + o.1);
        if let Some(l) = last {
            ink.curve(l, ((l.0 + s.0) / 2.0, (l.1 + s.1) / 2.0 + 16.0 * dpi), s, 1.2 * dpi, (217, 179, 106), 0.8);
        }
        self.spider.draw(ink, k, o, dpi, top);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::Viewport;
    use crate::layout::Font;
    use crate::{html, layout, style};

    struct M;
    impl Metrics for M {
        fn width(&mut self, t: &str, f: &Font) -> f32 { t.chars().count() as f32 * f.size10 as f32 / 20.0 }
        fn vertical(&mut self, f: &Font) -> (f32, f32) { (f.size10 as f32 / 11.0, f.size10 as f32 / 40.0) }
        fn image(&self, _: &str) -> Option<(f32, f32)> { None }
    }

    /// A page's words, and its links as the window would hand them over.
    fn page(at: &str, body: &str) -> (Vec<Word>, Vec<(Rect, String)>, f32) {
        let dom = html::parse(&format!("<body>{body}"));
        let vp = Viewport { width: 600.0, height: 400.0 };
        let v = layout::layout(&dom, &style::compute(&dom, "", vp), vp, &mut M);
        let links = v.links.iter().map(|l| (l.r, url::join(at, &l.href))).filter(|l| l.1.starts_with("http")).collect();
        (words(&v, &mut M), links, v.height)
    }

    /// Let the spider run; what it marked, and the page it asked for.
    fn run(w: &mut Walk, secs: f32, tall: f32) -> (Vec<Mark>, Vec<String>, Vec<String>, f32) {
        let (mut m, mut go, mut say, mut y) = (vec![], vec![], vec![], 0.0);
        for _ in 0..(secs * 30.0) as usize {
            let d = w.step(1.0 / 30.0, (y, 400.0), tall, 600.0);
            m.extend(d.marked);
            y = d.scroll.unwrap_or(y);
            say.extend(d.say);
            if let Some(u) = d.go {
                go.push(u);
                break;
            }
        }
        (m, go, say, y)
    }

    #[test]
    fn words_have_their_own_boxes() {
        let (w, ..) = page("https://a.com/", "<p>One two, <b>three</b></p><p style='display:none'>gone</p>");
        assert_eq!(w.iter().map(|w| w.bare.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
        assert!(w[0].r.x < w[1].r.x && w[1].r.x + w[1].r.w <= w[2].r.x + 0.5 && (w[0].r.w - 24.0).abs() < 0.5, "{w:?}");
    }

    #[test]
    fn a_bar_along_the_top_hides_marks() {
        let see = |body: &str| {
            let dom = html::parse(&format!("<body style='margin:0'>{body}<p>words</p>"));
            let vp = Viewport { width: 600.0, height: 400.0 };
            bar(&layout::layout(&dom, &style::compute(&dom, "", vp), vp, &mut M), (600.0, 400.0))
        };
        assert_eq!(see("<div style='position:fixed;top:0;left:0;right:0;height:50px'></div>"), 50.0);
        assert_eq!(see("<div style='position:fixed;top:0;left:0;right:0;height:50px'></div><div style='position:fixed;top:50px;left:0;right:0;height:20px'></div>"), 70.0);
        assert_eq!(see("<div style='position:fixed;top:0;left:0;right:0;height:390px'></div>"), 0.0, "a backdrop is not a bar");
        assert_eq!(see("<div style='position:fixed;bottom:0;left:0;right:0;height:50px'></div>"), 0.0);
        assert_eq!(see("<div style='position:fixed;top:0;left:0;width:90px;height:50px'></div>"), 0.0);
        assert_eq!(see("<div style='height:50px'></div>"), 0.0);
    }

    #[test]
    fn marks_say_what_was_found() {
        let (w, l, _) = page("https://a.com/", "<p>Pull #596 failed against the Mill Notes page. Version 2.4.1 of the spindle spindle firmware. <a href='/next'>Read the next part</a> <a href='https://b.org/x'>elsewhere</a> <a href='/logout'>out</a></p>");
        let mut k = Walk::default();
        k.sense.names.insert("mill notes".into(), "https://b.org/mill".into());
        k.sense.names.insert("mill".into(), "https://wrong.org/".into());
        let new = k.arrive("https://a.com/", w, &l);
        assert_eq!(new, ["https://a.com/next"], "only ways that are on this site and safe to open");
        let got: Vec<(Kind, &str)> = k.marks.iter().map(|m| (m.kind, m.text.as_str())).collect();
        for want in [(Kind::Number, "#596"), (Kind::Trouble, "failed"), (Kind::Known, "Mill Notes"), (Kind::Number, "2.4.1"), (Kind::Term, "spindle"), (Kind::Onward, "Read the next part")] {
            assert!(got.contains(&want), "{want:?} not in {got:?}");
        }
    }

    #[test]
    fn the_spider_reaches_everything_on_a_tall_page() {
        let para = |n: usize| format!("<p>{}ing the blade</p><div style='height:300px'></div>", ["quench", "temper", "anneal", "forg", "grind", "polish", "etch", "engrav", "plat", "casting", "mill", "turn"][n]);
        let (w, l, tall) = page("https://a.com/", &(0..12).map(para).collect::<String>());
        let mut k = Walk::default();
        k.arrive("https://a.com/", w, &l);
        let (m, go, say, y) = run(&mut k, 60.0, tall);
        assert_eq!((m.len(), k.done().0), (k.marks.len(), k.marks.len()));
        assert!(y > 1500.0 && go.is_empty() && say.is_empty(), "it scrolled ({y}) and, unasked, went nowhere");
    }

    #[test]
    fn following_stays_on_the_site_and_stops() {
        let site = |p: &str| match p {
            "/" => "<p>Start here <a href='/a'>alpha</a> <a href='/b?x=1'>beta</a> <a href='/private/c'>gamma</a> <a href='/cart'>cart</a> <a href='/f.pdf'>file</a> <a href='https://other.com/'>other</a></p>",
            "/a" => "<p>Alpha page <a href='/'>home</a> <a href='/b?x=1'>beta</a> <a href='/d#part'>delta</a></p>",
            _ => "<p>Nothing more</p>",
        };
        let mut k = Walk::default();
        let (w, l, t) = page("https://www.a.com/", site("/"));
        k.arrive("https://www.a.com/", w, &l);
        k.set_follow(true);
        assert!(run(&mut k, 20.0, t).1.is_empty(), "waits until robots.txt has been read");
        k.shut = Some(vec!["/private".into()]);
        let (mut seen, mut at) = (vec![], run(&mut k, 20.0, t).1);
        let mut said = vec![];
        while let Some(u) = at.pop() {
            let path = url::split(&u).unwrap().2.to_string();
            seen.push(path.clone());
            let (w, l, t) = page(&u, site(&path));
            k.arrive(&u, w, &l);
            let r = run(&mut k, 20.0, t);
            (at, said) = (r.1, r.2);
        }
        assert_eq!(seen, ["/a", "/b?x=1", "/d"]);
        assert!(!k.follow && said.len() == 1, "says so once: {said:?}");
        k.set_follow(true);
        k.arrive("https://other.com/", vec![], &[]);
        assert!(!k.follow, "another site: it stops at the door");
    }

    #[test]
    fn a_page_that_settles_keeps_its_marks() {
        let (w, l, t) = page("https://a.com/", "<p>Tempering colours and quenching oil</p>");
        let mut k = Walk::default();
        k.arrive("https://a.com/", w, &l);
        run(&mut k, 15.0, t);
        let was = k.done();
        let (w, l, _) = page("https://a.com/", "<div style='height:90px'></div><p>Tempering colours and quenching oil</p>");
        k.again(w, &l);
        assert!(k.done() == was && was.0 > 2 && k.marks[0].boxes[0].y > 80.0);
        let (w, l, _) = page("https://a.com/", "<p>Tempering colours, quenching oil, and annealing after that</p>");
        k.again(w, &l);
        assert!(k.done().0 >= was.0 - 1 && k.done().1 > was.1, "{:?} after {was:?}", k.done());
    }

    #[test]
    fn without_motion_everything_is_marked_at_once() {
        let (w, l, t) = page("https://a.com/", "<p>Tempering colours and quenching oil</p>");
        let mut k = Walk { still: true, ..Walk::default() };
        k.arrive("https://a.com/", w, &l);
        let d = k.step(0.03, (0.0, 400.0), t, 600.0);
        assert!(d.marked.len() == k.marks.len() && d.scroll.is_none());
        let mut px = vec![0u32; 600 * 400];
        k.draw(&mut Ink::new(&mut px, 600, 400), 1.0, (0.0, 0.0), 1.0);
    }
}
