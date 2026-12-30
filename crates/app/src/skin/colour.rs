//! Colours as a skin may write them, and how readable one is on another.

/// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()` and `hsl()`/`hsla()`, or a few names, as `0xrrggbb`.
/// Alpha is read and left out: a slot's colour is drawn as opaque as the app draws it.
pub fn parse(text: &str) -> Option<u32> {
    let t = text.trim().to_ascii_lowercase();
    if let Some(hex) = t.strip_prefix('#').or_else(|| t.strip_prefix("0x")) {
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(hex, 16).ok()?;
        let d = |v: u32| v * 17;
        return match hex.len() {
            3 => Some(d(v >> 8 & 15) << 16 | d(v >> 4 & 15) << 8 | d(v & 15)),
            4 => Some(d(v >> 12 & 15) << 16 | d(v >> 8 & 15) << 8 | d(v >> 4 & 15)),
            6 => Some(v),
            8 => Some(v >> 8),
            _ => None,
        };
    }
    let named = [("black", 0), ("white", 0xffffff), ("red", 0xff0000), ("green", 0x00ff00), ("blue", 0x0000ff)];
    if let Some(&(_, v)) = named.iter().find(|n| n.0 == t) {
        return Some(v);
    }
    let (head, rest) = t.split_once('(')?;
    let args: Vec<&str> = rest.strip_suffix(')')?.split([',', ' ', '/']).filter(|a| !a.is_empty()).collect();
    if !(3..=4).contains(&args.len()) {
        return None;
    }
    let num = |a: &str, full: f32| -> Option<f32> {
        let (v, per) = a.strip_suffix('%').map_or((a, false), |v| (v, true));
        let v: f32 = v.trim_end_matches("deg").parse().ok()?;
        v.is_finite().then_some(if per { v / 100.0 * full } else { v })
    };
    match head.trim() {
        "rgb" | "rgba" => {
            let c = |a| num(a, 255.0).map(|v| v.round().clamp(0.0, 255.0) as u32);
            Some(c(args[0])? << 16 | c(args[1])? << 8 | c(args[2])?)
        }
        "hsl" | "hsla" => {
            let h = num(args[0], 360.0)?.rem_euclid(360.0) / 60.0;
            let s = (num(args[1], 1.0)?).clamp(0.0, 1.0);
            let l = (num(args[2], 1.0)?).clamp(0.0, 1.0);
            let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
            let x = c * (1.0 - (h % 2.0 - 1.0).abs());
            let (r, g, b) = match h as u32 {
                0 => (c, x, 0.0),
                1 => (x, c, 0.0),
                2 => (0.0, c, x),
                3 => (0.0, x, c),
                4 => (x, 0.0, c),
                _ => (c, 0.0, x),
            };
            let m = l - c / 2.0;
            let k = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u32;
            Some(k(r) << 16 | k(g) << 8 | k(b))
        }
        _ => None,
    }
}

/// The light a colour gives, as the readability rules measure it.
fn luminance(c: u32) -> f32 {
    let lin = |v: u32| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c >> 16 & 255) + 0.7152 * lin(c >> 8 & 255) + 0.0722 * lin(c & 255)
}

/// How far apart two colours are to the eye: 1 for the same, 21 for black on white.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `c` moved `k` of the way to `to`.
fn toward(c: u32, to: u32, k: f32) -> u32 {
    let ch = |s: u32| {
        let (a, b) = ((c >> s & 255) as f32, (to >> s & 255) as f32);
        ((a + (b - a) * k).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// `ink` made light or dark enough to stand apart from each ground by at least the contrast paired with it,
/// changed as little as it takes; the end that comes nearest when none does.
pub fn readable(ink: u32, grounds: &[(u32, f32)]) -> u32 {
    let worst = |c: u32| grounds.iter().map(|&(g, least)| contrast(c, g) / least).fold(f32::INFINITY, f32::min);
    if worst(ink) >= 1.0 {
        return ink;
    }
    let dark = grounds.iter().map(|g| luminance(g.0)).sum::<f32>() / grounds.len().max(1) as f32 <= 0.18;
    let ends: [u32; 2] = if dark { [0xffffff, 0x000000] } else { [0x000000, 0xffffff] };
    for end in ends {
        if let Some(k) = (1..=20).map(|i| i as f32 / 20.0).find(|&k| worst(toward(ink, end, k)) >= 1.0) {
            return toward(ink, end, k);
        }
    }
    if worst(0xffffff) >= worst(0) { 0xffffff } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_of_writing_a_colour_reads() {
        for (text, want) in [
            ("#f0a", 0xff00aa),
            ("#F0A8", 0xff00aa),
            ("#ff00aa", 0xff00aa),
            ("#ff00aa80", 0xff00aa),
            ("0x123456", 0x123456),
            ("rgb(255, 0, 170)", 0xff00aa),
            ("rgba(100% 0% 66.7% / 0.5)", 0xff00aa),
            ("hsl(0, 100%, 50%)", 0xff0000),
            ("hsl(120deg 100% 25%)", 0x008000),
            ("hsla(240, 100%, 50%, 0.3)", 0x0000ff),
            (" White ", 0xffffff),
        ] {
            assert_eq!(parse(text), Some(want), "{text}");
        }
    }

    #[test]
    fn nonsense_is_no_colour() {
        for text in ["", "#", "#ff", "#ggg", "#1234567", "rgb(1,2)", "hsl(a,b,c)", "url(x)", "rgb(nan,1,1)", "#-12"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn black_on_white_is_the_most_apart() {
        assert!((contrast(0, 0xffffff) - 21.0).abs() < 0.01);
        assert!((contrast(0x777777, 0x777777) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn text_too_close_to_its_ground_is_moved_until_it_reads() {
        let fixed = readable(0x202020, &[(0x101010, 4.5), (0x1a1a1a, 4.5)]);
        assert!(contrast(fixed, 0x1a1a1a) >= 4.5);
        let fixed = readable(0xeeeeee, &[(0xffffff, 4.5)]);
        assert!(contrast(fixed, 0xffffff) >= 4.5);
        assert_eq!(readable(0xffffff, &[(0, 4.5)]), 0xffffff);
    }

    #[test]
    fn text_between_a_light_and_a_dark_ground_takes_the_best_end() {
        let c = readable(0x808080, &[(0, 4.5), (0xffffff, 4.5)]);
        assert!(c == 0 || c == 0xffffff || contrast(c, 0) >= 4.5);
    }
}
