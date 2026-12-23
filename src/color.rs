//! CSS colours -> RGBA.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

#[rustfmt::skip]
const NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc), ("bisque", 0xffe4c4), ("black", 0x000000), ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a), ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c),
    ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b), ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f), ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f), ("darkslateblue", 0x483d8b), ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3), ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969), ("dodgerblue", 0x1e90ff), ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22), ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080), ("green", 0x008000),
    ("greenyellow", 0xadff2f), ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6), ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3), ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3), ("lightpink", 0xffb6c1), ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899), ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32), ("linen", 0xfaf0e6), ("magenta", 0xff00ff),
    ("maroon", 0x800000), ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee), ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc), ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970), ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1), ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead), ("navy", 0x000080), ("oldlace", 0xfdf5e6),
    ("olive", 0x808000), ("olivedrab", 0x6b8e23), ("orange", 0xffa500), ("orangered", 0xff4500), ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee), ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f), ("pink", 0xffc0cb), ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399), ("red", 0xff0000), ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072), ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd),
    ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa), ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c), ("teal", 0x008080), ("thistle", 0xd8bfd8), ("tomato", 0xff6347), ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee), ("wheat", 0xf5deb3), ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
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
    if let Some((name, args)) = v.strip_suffix(')').and_then(|v| v.split_once('(')) {
        return if name == "color-mix" { mix(args) } else { wide(name, args) };
    }
    NAMED.iter().find(|(n, _)| *n == v).map(|&(_, x)| Rgba((x >> 16) as u8, (x >> 8) as u8, x as u8, 255))
}

/// `hsl()`, `oklch()` and the like.
fn wide(name: &str, args: &str) -> Option<Rgba> {
    let parts: Vec<&str> = args.split(|c: char| c == ',' || c == '/' || c.is_whitespace()).filter(|p| !p.is_empty()).collect();
    // A number, where a percentage is of `whole`.
    let n = |i: usize, whole: f32| -> Option<f32> {
        let p = parts.get(i)?;
        match p.strip_suffix('%') {
            _ if *p == "none" => Some(0.0),
            Some(p) => p.parse::<f32>().ok().map(|v| v / 100.0 * whole),
            None => p.parse().ok(),
        }
    };
    let turn = |i: usize| -> Option<f32> {
        let p = parts.get(i)?;
        [("grad", 0.9), ("deg", 1.0), ("turn", 360.0), ("rad", 57.295_78)].iter().find_map(|(u, k)| p.strip_suffix(u)?.parse::<f32>().ok().map(|v| v * k)).or_else(|| n(i, 360.0))
    };
    let polar = |c: f32, h: f32| (c * h.to_radians().cos(), c * h.to_radians().sin());
    let rgb = match name {
        "hsl" | "hsla" => {
            let (h, s, l) = (turn(0)?.rem_euclid(360.0), n(1, 100.0)? / 100.0, n(2, 100.0)? / 100.0);
            let a = s.clamp(0.0, 1.0) * l.min(1.0 - l);
            [0.0, 8.0, 4.0].map(|k| {
                let k: f32 = (k + h / 30.0) % 12.0;
                l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
            })
        }
        "oklab" => from_oklab([n(0, 1.0)?, n(1, 0.4)?, n(2, 0.4)?]),
        "oklch" => {
            let (a, b) = polar(n(1, 0.4)?, turn(2)?);
            from_oklab([n(0, 1.0)?, a, b])
        }
        "lab" => from_lab([n(0, 100.0)?, n(1, 125.0)?, n(2, 125.0)?]),
        "lch" => {
            let (a, b) = polar(n(1, 150.0)?, turn(2)?);
            from_lab([n(0, 100.0)?, a, b])
        }
        _ => return None,
    };
    let alpha = if parts.len() > 3 { n(3, 1.0)? } else { 1.0 };
    Some(pack(rgb, alpha))
}

fn pack(rgb: [f32; 3], alpha: f32) -> Rgba {
    let [r, g, b, a] = [rgb[0], rgb[1], rgb[2], alpha].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
    Rgba(r, g, b, a)
}

/// Light, as added up, to what a screen is sent; and back.
fn screen(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}
fn light(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn times(m: [[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

fn from_oklab(v: [f32; 3]) -> [f32; 3] {
    let lms = times([[1.0, 0.396_337_78, 0.215_803_76], [1.0, -0.105_561_346, -0.063_854_17], [1.0, -0.089_484_18, -1.291_485_5]], v).map(|x| x * x * x);
    times([[4.076_741_7, -3.307_711_6, 0.230_969_94], [-1.268_438, 2.609_757_4, -0.341_319_38], [-0.004_196_086_3, -0.703_418_6, 1.707_614_7]], lms).map(screen)
}

fn to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let lms = times([[0.412_221_47, 0.536_332_55, 0.051_445_995], [0.211_903_5, 0.680_699_5, 0.107_396_96], [0.088_302_46, 0.281_718_85, 0.629_978_7]], rgb.map(light)).map(f32::cbrt);
    times([[0.210_454_26, 0.793_617_8, -0.004_072_047], [1.977_998_5, -2.428_592_2, 0.450_593_7], [0.025_904_037, 0.782_771_77, -0.808_675_77]], lms)
}

fn from_lab(v: [f32; 3]) -> [f32; 3] {
    let y = (v[0] + 16.0) / 116.0;
    let back = |t: f32| if t > 6.0 / 29.0 { t * t * t } else { (t - 16.0 / 116.0) * 3.0 * (6.0f32 / 29.0).powi(2) };
    let xyz = [back(y + v[1] / 500.0) * 0.964_22, back(y), back(y - v[2] / 200.0) * 0.825_21];
    times([[3.133_856_1, -1.616_866_7, -0.490_614_6], [-0.978_768_4, 1.916_141_5, 0.033_454], [0.071_945_3, -0.228_991_4, 1.405_242_7]], xyz).map(screen)
}

/// `color-mix(in oklab, red 20%, blue)`
fn mix(args: &str) -> Option<Rgba> {
    let parts = crate::css::split_top(args, ',');
    let [space, a, b] = &parts[..] else { return None };
    let side = |t: &str| -> Option<(Rgba, Option<f32>)> {
        // `rgb(1 2 3)20%` is squeezed, but right.
        let t = match t.rfind(')') { Some(i) => format!("{} {}", &t[..=i], &t[i + 1..]), None => t.to_string() };
        let words = crate::css::split_top(&t, ' ');
        let share = words.iter().find_map(|w| w.strip_suffix('%')?.parse::<f32>().ok());
        Some((words.iter().filter(|w| !w.ends_with('%')).find_map(|w| parse(w))?, share.map(|s| s / 100.0)))
    };
    let ((a, p), (b, q)) = (side(a)?, side(b)?);
    let (p, q) = match (p, q) {
        (None, None) => (0.5, 0.5),
        (Some(p), None) => (p, 1.0 - p),
        (None, Some(q)) => (1.0 - q, q),
        (Some(p), Some(q)) => (p, q),
    };
    let all = p + q;
    if all <= 0.0 {
        return None;
    }
    let plain = space.contains("srgb");
    let read = |c: Rgba| {
        let v = [c.0, c.1, c.2].map(|v| v as f32 / 255.0);
        (if plain { v } else { to_oklab(v) }, c.3 as f32 / 255.0)
    };
    let ((x, ax), (y, ay)) = (read(a), read(b));
    let (p, q) = (p / all * ax, q / all * ay);
    let alpha = p + q;
    let v: [f32; 3] = std::array::from_fn(|i| if alpha > 0.0 { (x[i] * p + y[i] * q) / alpha } else { 0.0 });
    // Shares that come to less than the whole leave the rest see-through.
    Some(pack(if plain { v } else { from_oklab(v) }, alpha * all.min(1.0)))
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
        let near = |a: &str, b: &str| {
            let (a, b) = (parse(a).unwrap(), parse(b).unwrap());
            assert!([a.0 as i32 - b.0 as i32, a.1 as i32 - b.1 as i32, a.2 as i32 - b.2 as i32, a.3 as i32 - b.3 as i32].iter().all(|d| d.abs() <= 1), "{a:?} {b:?}");
        };
        near("oklch(70.7% .022 261.325)", "#99a1af");
        near("oklch(0.705 0.213 47.604 / 50%)", "rgb(255 105 0 / .5)");
        near("hsl(210, 50%, 40%)", "#336699");
        near("lab(50% 40 -20)", "rgb(171,90,154)");
        near("lch(60% 50 140)", "rgb(81,162,84)");
        near("color-mix(in oklab, #f00 20%, transparent)", "rgb(255 0 0 / .2)");
        near("color-mix(in lab,rgb(255 0 0)20%,transparent)", "rgb(255 0 0 / .2)");
        near("color-mix(in srgb, red, blue)", "#800080");
        near("color-mix(in oklab, white, black 50%)", "#636363");
        assert_eq!(parse("solid"), None);
        assert_eq!(parse("#12"), None);
    }
}
