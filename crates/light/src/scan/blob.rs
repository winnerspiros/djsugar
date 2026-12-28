//! A flashed lamp found in the camera's picture: the frame with it lit less the frame with it dark, each scaled
//! to the other's overall level first, so the room's own lights changing or the camera re-exposing is no blob.

/// A grey picture, a byte a pixel, row after row.
#[derive(Clone, Copy, Debug)]
pub struct Grey<'a> {
    pub w: usize,
    pub h: usize,
    pub px: &'a [u8],
}

/// Where a lamp lit: its centre in pixels, and how far it stands out of the picture's noise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blob {
    pub u: f32,
    pub v: f32,
    pub strength: f32,
}

/// The middle level of a picture, which a lamp in one corner hardly moves.
fn median(px: &[u8]) -> f32 {
    let mut n = [0usize; 256];
    for &p in px {
        n[usize::from(p)] += 1;
    }
    let mut seen = 0;
    n.iter()
        .position(|&c| {
            seen += c;
            seen * 2 >= px.len()
        })
        .map_or(0.0, |i| i as f32)
}

/// The lamp lit in `on` but not in `dark`; `None` where nothing stands far enough out of the noise.
pub fn find(dark: Grey, on: Grey) -> Option<Blob> {
    if dark.w != on.w || dark.h != on.h || on.px.len() < on.w * on.h || dark.px.len() < on.px.len() || on.w == 0 {
        return None;
    }
    let gain = (median(on.px) + 1.0) / (median(dark.px) + 1.0);
    let diff: Vec<f32> = on.px.iter().zip(dark.px).map(|(&a, &b)| f32::from(a) - f32::from(b) * gain).collect();
    let n = diff.len() as f32;
    let mean = diff.iter().sum::<f32>() / n;
    let sd = (diff.iter().map(|d| (d - mean).powi(2)).sum::<f32>() / n).sqrt();
    let (peak_at, peak) = diff.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let strength = (peak - mean) / sd.max(2.0);
    if peak < 24.0 || strength < 6.0 {
        return None;
    }
    // Only the patch around the peak counts, so a second change elsewhere does not pull the centre away.
    let (pu, pv) = ((peak_at % on.w) as i64, (peak_at / on.w) as i64);
    let reach = (on.w.max(on.h) / 8).max(4) as i64;
    let (mut sum, mut su, mut sv) = (0.0, 0.0, 0.0);
    let cut = mean + (peak - mean) * 0.5;
    for v in (pv - reach).max(0)..(pv + reach + 1).min(on.h as i64) {
        for u in (pu - reach).max(0)..(pu + reach + 1).min(on.w as i64) {
            let d = diff[v as usize * on.w + u as usize] - cut;
            if d > 0.0 {
                (sum, su, sv) = (sum + d, su + d * u as f32, sv + d * v as f32);
            }
        }
    }
    Some(Blob { u: su / sum + 0.5, v: sv / sum + 0.5, strength })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(w: usize, h: usize, level: f32, lamp: Option<(f32, f32)>) -> Vec<u8> {
        (0..w * h)
            .map(|i| {
                let (u, v) = ((i % w) as f32, (i / w) as f32);
                // A lit window, a lamp of the room's own, and a little sensor noise.
                let mut p = level * (60.0 + 40.0 * f32::from(u8::from(u < 20.0 && v < 30.0))) + ((i * 7919) % 5) as f32;
                if let Some((x, y)) = lamp {
                    p += 180.0 * (-((u - x).powi(2) + (v - y).powi(2)) / 18.0).exp();
                }
                p.min(255.0) as u8
            })
            .collect()
    }

    #[test]
    fn the_flashed_lamp_is_found_while_the_room_light_changes() {
        let (w, h) = (160, 120);
        let dark = room(w, h, 1.0, None);
        let on = room(w, h, 1.3, Some((101.0, 37.0)));
        let b = find(Grey { w, h, px: &dark }, Grey { w, h, px: &on }).unwrap();
        assert!((b.u - 101.5).abs() < 1.5 && (b.v - 37.5).abs() < 1.5, "{b:?}");
        let brighter = room(w, h, 1.3, None);
        assert_eq!(find(Grey { w, h, px: &dark }, Grey { w, h, px: &brighter }), None);
    }
}
