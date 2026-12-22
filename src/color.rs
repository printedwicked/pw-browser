//! CSS colours -> RGBA.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

const NAMED: &[(&str, u32)] = &[
    ("black", 0x000000), ("white", 0xffffff), ("red", 0xff0000), ("green", 0x008000), ("blue", 0x0000ff), ("yellow", 0xffff00),
    ("gray", 0x808080), ("grey", 0x808080), ("silver", 0xc0c0c0), ("maroon", 0x800000), ("navy", 0x000080), ("teal", 0x008080),
    ("olive", 0x808000), ("purple", 0x800080), ("fuchsia", 0xff00ff), ("magenta", 0xff00ff), ("aqua", 0x00ffff), ("cyan", 0x00ffff),
    ("lime", 0x00ff00), ("orange", 0xffa500), ("gold", 0xffd700), ("pink", 0xffc0cb), ("brown", 0xa52a2a), ("tomato", 0xff6347),
    ("crimson", 0xdc143c), ("indigo", 0x4b0082), ("violet", 0xee82ee), ("beige", 0xf5f5dc), ("ivory", 0xfffff0), ("khaki", 0xf0e68c),
    ("coral", 0xff7f50), ("salmon", 0xfa8072), ("orchid", 0xda70d6), ("plum", 0xdda0dd), ("tan", 0xd2b48c), ("lightgray", 0xd3d3d3),
    ("lightgrey", 0xd3d3d3), ("darkgray", 0xa9a9a9), ("darkgrey", 0xa9a9a9), ("dimgray", 0x696969), ("whitesmoke", 0xf5f5f5),
    ("gainsboro", 0xdcdcdc), ("slategray", 0x708090), ("steelblue", 0x4682b4), ("royalblue", 0x4169e1), ("dodgerblue", 0x1e90ff),
    ("skyblue", 0x87ceeb), ("lightblue", 0xadd8e6), ("darkblue", 0x00008b), ("midnightblue", 0x191970), ("darkred", 0x8b0000),
    ("firebrick", 0xb22222), ("darkgreen", 0x006400), ("forestgreen", 0x228b22), ("seagreen", 0x2e8b57), ("limegreen", 0x32cd32),
    ("goldenrod", 0xdaa520), ("darkorange", 0xff8c00), ("hotpink", 0xff69b4), ("rebeccapurple", 0x663399),
];

pub fn parse(value: &str) -> Option<Rgba> {
    let v = value.trim().to_ascii_lowercase();
    if v == "transparent" {
        return Some(Rgba(0, 0, 0, 0));
    }
    if let Some(hex) = v.strip_prefix('#') {
        let d: Vec<u8> = hex.chars().map(|c| c.to_digit(16).map(|x| x as u8)).collect::<Option<_>>()?;
        return match d.len() {
            3 => Some(Rgba(d[0] * 17, d[1] * 17, d[2] * 17, 255)),
            4 => Some(Rgba(d[0] * 17, d[1] * 17, d[2] * 17, d[3] * 17)),
            6 => Some(Rgba(d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], 255)),
            8 => Some(Rgba(d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], d[6] * 16 + d[7])),
            _ => None,
        };
    }
    if let Some(args) = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb(")).and_then(|a| a.strip_suffix(')')) {
        let parts: Vec<&str> = args.split(|c: char| c == ',' || c == '/' || c.is_whitespace()).filter(|p| !p.is_empty()).collect();
        if parts.len() < 3 {
            return None;
        }
        let chan = |p: &str| -> Option<u8> {
            match p.strip_suffix('%') {
                Some(n) => Some((n.parse::<f32>().ok()? * 2.55).round().clamp(0.0, 255.0) as u8),
                None => Some(p.parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8),
            }
        };
        let alpha = match parts.get(3) {
            None => 255,
            Some(p) => match p.strip_suffix('%') {
                Some(n) => (n.parse::<f32>().ok()? * 2.55).round().clamp(0.0, 255.0) as u8,
                None => (p.parse::<f32>().ok()? * 255.0).round().clamp(0.0, 255.0) as u8,
            },
        };
        return Some(Rgba(chan(parts[0])?, chan(parts[1])?, chan(parts[2])?, alpha));
    }
    NAMED.iter().find(|(n, _)| *n == v).map(|&(_, x)| Rgba((x >> 16) as u8, (x >> 8) as u8, x as u8, 255))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hex_rgb_and_names() {
        assert_eq!(parse("#fff"), Some(Rgba(255, 255, 255, 255)));
        assert_eq!(parse("#005186"), Some(Rgba(0, 0x51, 0x86, 255)));
        assert_eq!(parse("#00518680"), Some(Rgba(0, 0x51, 0x86, 0x80)));
        assert_eq!(parse("rgb(253, 184, 30)"), Some(Rgba(253, 184, 30, 255)));
        assert_eq!(parse("rgba(0,0,0,.5)"), Some(Rgba(0, 0, 0, 128)));
        assert_eq!(parse("rgb(0 0 0 / 50%)"), Some(Rgba(0, 0, 0, 128)));
        assert_eq!(parse("Gold"), Some(Rgba(255, 215, 0, 255)));
        assert_eq!(parse("solid"), None);
        assert_eq!(parse("#12"), None);
    }
}
