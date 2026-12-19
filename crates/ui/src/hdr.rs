//! What a video's colour description says, and the maths that turns a PQ or HLG picture in BT.2020 into the
//! SDR light of a BT.709 screen. Kept here in plain Rust so the shader that will do it can be checked against it.

/// A stream's colours as decoders describe them (the numbers of Android's MediaFormat "color-standard" and
/// "color-transfer", which follow H.273 in meaning, not in number).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Described {
    pub wide: bool,
    pub transfer: Transfer,
    /// The brightest light the stream says it holds, in nits; 0 when it does not say.
    pub peak: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transfer {
    /// SDR video's own curve, or none told: shown as today.
    #[default]
    Sdr,
    /// SMPTE ST 2084, absolute light up to 10 000 nits.
    Pq,
    /// ARIB STD-B67, relative light whose top is the screen's peak.
    Hlg,
}

impl Described {
    /// From MediaFormat's "color-standard" and "color-transfer" (absent is None).
    pub fn from_media_format(standard: Option<i32>, transfer: Option<i32>) -> Self {
        // COLOR_STANDARD_BT2020 = 6; COLOR_TRANSFER_ST2084 = 6, COLOR_TRANSFER_HLG = 7.
        let transfer = match transfer {
            Some(6) => Transfer::Pq,
            Some(7) => Transfer::Hlg,
            _ => Transfer::Sdr,
        };
        Self { wide: standard == Some(6), transfer, peak: 0 }
    }

    /// From FFprobe's names of a stream's transfer and primaries ("smpte2084", "arib-std-b67", "bt2020").
    pub fn from_names(primaries: &str, transfer: &str) -> Self {
        let transfer = match transfer {
            "smpte2084" => Transfer::Pq,
            "arib-std-b67" => Transfer::Hlg,
            _ => Transfer::Sdr,
        };
        Self { wide: primaries.starts_with("bt2020"), transfer, peak: 0 }
    }

    /// The colours and peak from FFprobe's `key=value` lines of a stream and its first frame: the content's
    /// brightest pixel (max_content) first, else the mastering display's max_luminance (a fraction like 4000/1).
    pub fn from_probe(text: &str) -> Self {
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("");
        let nits = |v: &str| {
            let (n, d) = v.split_once('/').unwrap_or((v, "1"));
            let n = n.trim().parse::<f64>().ok()? / d.trim().parse::<f64>().ok()?;
            (n.is_finite() && n >= 1.0).then(|| n.min(f64::from(u16::MAX)) as u16)
        };
        let peak = nits(get("max_content")).or_else(|| nits(get("max_luminance"))).unwrap_or(0);
        Self { peak, ..Self::from_names(get("color_primaries"), get("color_transfer")) }
    }

    /// The peak to tone map to: the stream's own, or 1000 nits when it says none or one under 100 or over 10 000.
    pub fn peak_nits(self) -> f32 {
        if (100..=10_000).contains(&self.peak) { self.peak as f32 } else { 1000.0 }
    }

    pub fn is_hdr(self) -> bool {
        self.transfer != Transfer::Sdr
    }
}

impl std::fmt::Display for Described {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gamut = if self.wide { "BT.2020" } else { "BT.709" };
        match self.transfer {
            Transfer::Sdr => write!(f, "SDR ({gamut})"),
            Transfer::Pq => write!(f, "HDR (PQ, {gamut})"),
            Transfer::Hlg => write!(f, "HDR (HLG, {gamut})"),
        }
    }
}

/// The peak in nits from MediaFormat's "hdr-static-info" (CTA-861.3: an id of 0, then twelve little-endian
/// 16-bit words, of which the ninth is the mastering display's most light and the eleventh the content's
/// brightest pixel): the brightest pixel when told, else the mastering display's.
pub fn static_info_peak(b: &[u8]) -> u16 {
    if b.len() < 25 || b[0] != 0 {
        return 0;
    }
    let word = |i: usize| u16::from_le_bytes([b[1 + 2 * i], b[2 + 2 * i]]);
    let (mastering, brightest) = (word(8), word(10));
    if (100..=10_000).contains(&brightest) { brightest } else { mastering }
}

/// SDR reference white in nits, as BT.2408 places it for PQ: what 1.0 on an SDR screen stands for.
pub const SDR_WHITE: f32 = 203.0;

/// PQ code value (0 to 1) to light in nits.
pub fn pq_to_nits(e: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let p = e.clamp(0.0, 1.0).powf(1.0 / M2);
    10_000.0 * ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// HLG code value (0 to 1) to scene light (0 to 1), the inverse of its OETF.
pub fn hlg_to_scene(e: f32) -> f32 {
    const A: f32 = 0.178_832_77;
    const B: f32 = 1.0 - 4.0 * A;
    let c = 0.5 - A * (4.0 * A).ln();
    let e = e.clamp(0.0, 1.0);
    if e <= 0.5 { e * e / 3.0 } else { (((e - c) / A).exp() + B) / 12.0 }
}

/// BT.2100's system gamma of HLG for a display of `peak` nits: 1.2 at 1000 nits.
pub fn hlg_gamma(peak: f32) -> f32 {
    1.2 + 0.42 * (peak.max(1.0) / 1000.0).log10()
}

/// Linear BT.2020 to linear BT.709 (BT.2087), the same white; colours outside BT.709 come out negative.
pub fn bt2020_to_bt709(c: [f32; 3]) -> [f32; 3] {
    [
        1.6605 * c[0] - 0.5876 * c[1] - 0.0728 * c[2],
        -0.1246 * c[0] + 1.1329 * c[1] - 0.0083 * c[2],
        -0.0182 * c[0] - 0.1006 * c[1] + 1.1187 * c[2],
    ]
}

/// Light relative to SDR white (1.0 is white) squeezed under 1.0 with a soft shoulder: below `knee` it is left
/// as it is, so mid tones and faces keep their level, and above it every brightness up to `peak` still differs.
pub fn tone_map(x: f32, peak: f32) -> f32 {
    let knee = 0.75;
    if x <= knee || peak <= 1.0 {
        return x.min(1.0);
    }
    // Extended Reinhard over what is above the knee, reaching 1.0 exactly at `peak`.
    let (t, top) = ((x - knee) / (1.0 - knee), (peak - knee) / (1.0 - knee));
    knee + (1.0 - knee) * t * (1.0 + t / (top * top)) / (1.0 + t)
}

/// A pixel's 10-bit studio-range codes (Y' 64 to 940, Cb and Cr about 512) to its R'G'B' (0 to 1), with BT.2020's
/// coefficients when `wide`, else BT.709's: as film.wgsl does before `to_sdr`'s maths.
pub fn from_codes([y, cb, cr]: [f32; 3], wide: bool) -> [f32; 3] {
    let (y, u, v) = ((y - 64.0) / 876.0, (cb - 512.0) / 896.0, (cr - 512.0) / 896.0);
    let e = if wide {
        [y + 1.4746 * v, y - 0.16455 * u - 0.57135 * v, y + 1.8814 * u]
    } else {
        [y + 1.5748 * v, y - 0.1873 * u - 0.4681 * v, y + 1.8556 * u]
    };
    e.map(|c| c.clamp(0.0, 1.0))
}

/// One pixel of decoded video, its three components in the stream's transfer, to linear BT.709 light for an SDR
/// screen (0 to 1). `peak` is the brightest the stream holds in nits; 1000 when the stream does not say.
pub fn to_sdr(d: Described, rgb: [f32; 3], peak: f32) -> [f32; 3] {
    let light = match d.transfer {
        Transfer::Sdr => return rgb,
        Transfer::Pq => rgb.map(|e| pq_to_nits(e) / SDR_WHITE),
        // HLG's scene light shown as BT.2100's OOTF says for a display whose peak is the tone map's.
        Transfer::Hlg => {
            let s = rgb.map(hlg_to_scene);
            let y = 0.2627 * s[0] + 0.678 * s[1] + 0.0593 * s[2];
            let gain = y.max(1e-6).powf(hlg_gamma(peak) - 1.0) * peak / SDR_WHITE;
            s.map(|v| v * gain)
        }
    };
    let light = if d.wide { bt2020_to_bt709(light) } else { light };
    // Mapped by brightness, the hue kept, so a bright red does not turn orange as its channels clip one by one.
    let y = (0.2126 * light[0] + 0.7152 * light[1] + 0.0722 * light[2]).max(1e-6);
    let k = tone_map(y, peak / SDR_WHITE) / y;
    light.map(|v| (v * k).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_static_info_tells_the_peak() {
        let mut b = [0u8; 25];
        b[17..19].copy_from_slice(&4000u16.to_le_bytes());
        assert_eq!(static_info_peak(&b), 4000, "the mastering display's max when no brightest pixel is told");
        b[21..23].copy_from_slice(&2500u16.to_le_bytes());
        assert_eq!(static_info_peak(&b), 2500, "the brightest pixel first");
        assert_eq!(static_info_peak(&b[..20]), 0, "too short");
        let d = |peak| Described { wide: true, transfer: Transfer::Pq, peak };
        assert_eq!(d(2500).peak_nits(), 2500.0);
        assert_eq!(d(0).peak_nits(), 1000.0);
        assert_eq!(d(50).peak_nits(), 1000.0);
        assert_eq!(d(20_000).peak_nits(), 1000.0);
    }

    #[test]
    fn each_stream_s_own_peak_is_white() {
        // PQ codes of 1000 and 4000 nits: each stream's brightest maps to the same output.
        let (thousand, four) = (0.7518, 0.9026);
        assert!(near(pq_to_nits(four), 4000.0, 1e-2));
        let d = |peak| Described { wide: true, transfer: Transfer::Pq, peak };
        let a = to_sdr(d(1000), [thousand; 3], d(1000).peak_nits());
        let b = to_sdr(d(4000), [four; 3], d(4000).peak_nits());
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 2e-3, "{a:?} {b:?}");
        }
        assert!(to_sdr(d(4000), [thousand; 3], 4000.0)[1] < a[1], "1000 nits is under white in a 4000 nit stream");
    }

    #[test]
    fn ffprobe_s_side_data_tells_the_peak() {
        let pq = "max_luminance=40000000/10000\nmax_content=1600\ncolor_transfer=smpte2084\ncolor_primaries=bt2020";
        let d = Described::from_probe(pq);
        assert_eq!((d.wide, d.transfer, d.peak), (true, Transfer::Pq, 1600), "the brightest pixel first");
        let d = Described::from_probe("max_luminance=40000000/10000\nmax_content=0\ncolor_transfer=smpte2084");
        assert_eq!(d.peak, 4000, "the mastering display's max when no brightest pixel is told");
        assert_eq!(d.peak_nits(), 4000.0);
        let d = Described::from_probe("color_transfer=smpte2084\nmax_luminance=1/0");
        assert_eq!(d.peak_nits(), 1000.0, "1000 when absent or absurd");
        assert_eq!(Described::from_probe("max_content=20").peak_nits(), 1000.0);
        assert_eq!(Described::from_probe("max_content=90000").peak_nits(), 1000.0);
        assert_eq!(Described::from_probe("color_transfer=bt709").transfer, Transfer::Sdr);
    }

    #[test]
    fn hlg_is_shown_for_the_peak_the_tone_map_targets() {
        // BT.2100: the display's light is Lw * Ys^gamma for a grey, gamma 1.2 at 1000 nits, 1.2 + 0.42 log10(Lw/1000)
        // for another peak Lw. HLG's 75% grey is about 203 nits on a 1000 nit display.
        let d = Described { wide: true, transfer: Transfer::Hlg, peak: 0 };
        for peak in [600.0f32, 1000.0, 2000.0] {
            let gamma = 1.2 + 0.42 * (peak / 1000.0).log10();
            for code in [0.25f32, 0.5, 0.75, 0.9] {
                let nits = peak * hlg_to_scene(code).powf(gamma);
                let want = tone_map(nits / SDR_WHITE, peak / SDR_WHITE);
                let got = to_sdr(d, [code; 3], peak)[1];
                assert!(near(got, want, 2e-3), "code {code} at {peak} nits: {got}, {want} wanted");
            }
        }
        let grey = hlg_to_scene(0.75).powf(1.2) * 1000.0;
        assert!((grey - 203.0).abs() < 3.0, "HLG's 75% grey at {grey} nits on a 1000 nit display");
    }

    fn near(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol * b.abs().max(1.0)
    }

    #[test]
    fn pq_reaches_known_light_levels() {
        // ST 2084: code 1.0 is 10 000 nits, 0.5081 is 100 nits, 0.5806 is SDR white at 203, 0.7518 is 1000.
        assert!(near(pq_to_nits(1.0), 10_000.0, 1e-3));
        assert!(near(pq_to_nits(0.5081), 100.0, 5e-3));
        assert!(near(pq_to_nits(0.5806), 203.0, 5e-3));
        assert!(near(pq_to_nits(0.7518), 1000.0, 5e-3));
        assert_eq!(pq_to_nits(0.0), 0.0);
    }

    #[test]
    fn hlg_is_continuous_and_reaches_one() {
        assert!(near(hlg_to_scene(0.5), 1.0 / 12.0, 1e-4));
        assert!(near(hlg_to_scene(0.5 + 1e-4), 1.0 / 12.0, 1e-3));
        assert!(near(hlg_to_scene(1.0), 1.0, 1e-3));
    }

    #[test]
    fn white_stays_white_through_the_gamut_change() {
        let w = bt2020_to_bt709([1.0, 1.0, 1.0]);
        assert!(w.iter().all(|&v| near(v, 1.0, 1e-3)), "{w:?}");
    }

    #[test]
    fn tone_map_keeps_mid_tones_rises_always_and_ends_at_white() {
        assert_eq!(tone_map(0.5, 5.0), 0.5);
        assert!(near(tone_map(5.0, 5.0), 1.0, 1e-5));
        let mut last = 0.0;
        for i in 0..=500 {
            let v = tone_map(i as f32 * 0.01, 5.0);
            assert!(v >= last && v <= 1.0 + 1e-6, "{i}: {v}");
            last = v;
        }
    }

    #[test]
    fn pq_reference_white_lands_near_sdr_white_and_highlights_do_not_clip_flat() {
        let d = Described { wide: true, transfer: Transfer::Pq, peak: 0 };
        let white = to_sdr(d, [0.5806; 3], 1000.0);
        assert!(white.iter().all(|&v| v > 0.85 && v <= 1.0), "{white:?}");
        let bright = to_sdr(d, [0.7; 3], 1000.0)[1];
        let brighter = to_sdr(d, [0.74; 3], 1000.0)[1];
        assert!(brighter > bright && brighter < 1.0, "{bright} {brighter}");
    }

    #[test]
    fn ten_bit_codes_give_the_published_levels_and_primaries() {
        // A grey ramp: black at 64, nominal peak at 940, mid at 502 (BT.2100 table 9).
        for (code, level) in [(64.0, 0.0), (502.0, 0.5), (940.0, 1.0)] {
            let e = from_codes([code, 512.0, 512.0], true);
            assert!(e.iter().all(|&c| near(c, level, 1e-3)), "{code}: {e:?}");
        }
        // BT.2020's primaries as 10-bit codes: red 294/387/960, green 658/189/100, blue 116/960/476.
        let red = from_codes([294.0, 387.0, 960.0], true);
        let green = from_codes([658.0, 189.0, 100.0], true);
        let blue = from_codes([116.0, 960.0, 476.0], true);
        for (got, want) in [(red, [1.0, 0.0, 0.0]), (green, [0.0, 1.0, 0.0]), (blue, [0.0, 0.0, 1.0])] {
            assert!(got.iter().zip(want).all(|(&g, w)| (g - w).abs() < 4e-3), "{got:?} for {want:?}");
        }
        // A 1000 nit PQ white (code 0.7518, 10-bit 723) is the peak: white on an SDR screen, not over it.
        let d = Described { wide: true, transfer: Transfer::Pq, peak: 0 };
        let white = to_sdr(d, from_codes([723.0, 512.0, 512.0], true), 1000.0);
        assert!(white.iter().all(|&c| c > 0.99 && c <= 1.0), "{white:?}");
        // BT.2020's pure red at SDR white lands outside BT.709: red clips at most to 1, green and blue to 0.
        let r = to_sdr(d, [0.5806, 0.0, 0.0], 1000.0);
        assert!(r[0] > r[1] && r[1] == 0.0 && r[2] == 0.0, "{r:?}");
    }

    #[test]
    fn sdr_is_passed_through_untouched() {
        let d = Described::from_media_format(Some(1), Some(3));
        assert!(!d.is_hdr());
        assert_eq!(to_sdr(d, [0.2, 0.4, 0.6], 1000.0), [0.2, 0.4, 0.6]);
    }

    #[test]
    fn the_phone_numbers_are_read() {
        assert_eq!(
            Described::from_media_format(Some(6), Some(6)),
            Described { wide: true, transfer: Transfer::Pq, peak: 0 }
        );
        assert_eq!(Described::from_media_format(Some(6), Some(7)).transfer, Transfer::Hlg);
        assert_eq!(Described::from_media_format(None, None).transfer, Transfer::Sdr);
        assert_eq!(
            Described::from_names("bt2020", "smpte2084"),
            Described { wide: true, transfer: Transfer::Pq, peak: 0 }
        );
        assert_eq!(Described::from_names("bt2020", "arib-std-b67").transfer, Transfer::Hlg);
        assert_eq!(Described::from_names("bt709", "bt709"), Described::default());
        assert_eq!(Described::from_names("bt2020", "smpte2084").to_string(), "HDR (PQ, BT.2020)");
    }
}
