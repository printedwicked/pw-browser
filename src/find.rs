//! Finding words on a page: where they are, across the pieces that text is drawn in.

use crate::layout::{Item, Paint, Rect};

/// Part of one piece of text: which item, and from which letter up to which (in bytes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bit {
    pub item: usize,
    pub from: usize,
    pub to: usize,
}

/// Every place the words are, top to bottom as they're drawn. Capitals don't matter, nor how much space is between words.
pub fn find(items: &[Item], words: &str) -> Vec<Vec<Bit>> {
    let want: Vec<char> = small(&words.split_whitespace().collect::<Vec<_>>().join(" ")).map(|c| c.0).collect();
    if want.is_empty() {
        return vec![];
    }
    // All the text in a row, and where each letter came from.
    let mut all: Vec<(char, Option<Bit>)> = vec![];
    let mut last: Option<Rect> = None;
    for (item, i) in items.iter().enumerate() {
        let Paint::Text { text, color, .. } = &i.paint else { continue };
        if color.3 < 20 || i.clip.is_some_and(|c| c.intersect(i.r).w <= 0.0 || c.intersect(i.r).h <= 0.0) {
            continue;
        }
        // Two pieces of one word touch; anything else is a new word.
        if last.is_some_and(|l| (l.y + l.h / 2.0 - i.r.y - i.r.h / 2.0).abs() > l.h.min(i.r.h) / 2.0 || (i.r.x - l.x - l.w).abs() > 1.0) {
            gap(&mut all, None);
        }
        last = Some(i.r);
        for (c, from, to) in small(text) {
            let bit = Some(Bit { item, from, to });
            if c.is_whitespace() { gap(&mut all, bit) } else { all.push((c, bit)) }
        }
    }
    let (mut out, mut i) = (vec![], 0);
    while i + want.len() <= all.len() {
        if !all[i..].iter().zip(&want).all(|(a, w)| a.0 == *w) {
            i += 1;
            continue;
        }
        let mut hit: Vec<Bit> = vec![];
        for b in all[i..i + want.len()].iter().filter_map(|a| a.1) {
            match hit.last_mut() {
                Some(h) if h.item == b.item => h.to = h.to.max(b.to),
                _ => hit.push(b),
            }
        }
        out.push(hit);
        i += want.len();
    }
    out
}

fn gap(all: &mut Vec<(char, Option<Bit>)>, b: Option<Bit>) {
    if all.last().is_some_and(|l| l.0 != ' ') {
        all.push((' ', b));
    }
}

/// Letters in small form, each with where it stands; curly quotes count as plain ones.
fn small(t: &str) -> impl Iterator<Item = (char, usize, usize)> + '_ {
    t.char_indices().flat_map(|(i, c)| {
        let c = match c { '\u{2018}' | '\u{2019}' => '\'', '\u{201c}' | '\u{201d}' => '"', '\u{a0}' => ' ', c => c };
        let n = i + t[i..].chars().next().map_or(1, char::len_utf8);
        c.to_lowercase().map(move |l| (l, i, n))
    }).filter(|c| c.0 != '\u{ad}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;
    use crate::layout::Font;

    fn words(t: &str, x: f32, y: f32) -> Item {
        Item { r: Rect::new(x, y, t.len() as f32 * 5.0, 10.0), fixed: false, clip: None, paint: Paint::Text { text: t.into(), font: Font { family: String::new(), size10: 100, weight: 400, italic: false, space10: 0 }.into(), color: Rgba(0, 0, 0, 255), underline: false, strike: false } }
    }
    #[test]
    fn finds_across_pieces() {
        let p = [words("Solid", 0.0, 0.0), words("Bra", 30.0, 0.0), words("ss, it\u{2019}s", 45.0, 0.0), words("engraved brass", 0.0, 12.0), words("Ünique", 0.0, 24.0)];
        let bit = |item, from, to| Bit { item, from, to };
        // One word in two pieces, and one in a piece of its own.
        assert_eq!(find(&p, "BRASS"), vec![vec![bit(1, 0, 3), bit(2, 0, 2)], vec![bit(3, 9, 14)]]);
        // Over the end of a line, with odd spacing and a plain apostrophe.
        assert_eq!(find(&p, " it's   engraved "), vec![vec![bit(2, 4, 10), bit(3, 0, 8)]]);
        assert_eq!(find(&p, "ünique"), vec![vec![bit(4, 0, 7)]]);
        assert!(find(&p, "solidbra").is_empty() && find(&p, "  ").is_empty() && find(&[], "x").is_empty());
    }
}
