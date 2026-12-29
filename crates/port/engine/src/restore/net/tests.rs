use super::*;
use crate::restore::probes;

/// The song the parity probes were made from, by the same formula on both sides: three tones on the left, two on
/// the right, seeded noise on each, low-passed at 16 kHz by a 101-tap Blackman-windowed sinc.
fn formula_song() -> Vec<[f32; 2]> {
    let mut seed: u32 = 12_345;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(seed >> 8) / 16_777_216.0 * 2.0 - 1.0
    };
    let tau = std::f64::consts::TAU;
    let raw: Vec<[f64; 2]> = (0..NET_PIECE)
        .map(|i| {
            let (a, b) = (next(), next());
            let t = i as f64 / f64::from(MODEL_RATE);
            let tone = |hz: f64| (tau * hz * t).sin();
            [
                0.25 * tone(440.0) + 0.12 * tone(3000.0) + 0.06 * tone(12_000.0) + 0.1 * a,
                0.2 * tone(660.0) + 0.1 * tone(7000.0) + 0.1 * b,
            ]
        })
        .collect();
    let fc = 16_000.0 / f64::from(MODEL_RATE);
    let taps: Vec<f64> = (0..101)
        .map(|k| {
            let k = k as f64;
            let w = 0.42 - 0.5 * (tau * k / 100.0).cos() + 0.08 * (2.0 * tau * k / 100.0).cos();
            let x = 2.0 * fc * (k - 50.0);
            let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
            2.0 * fc * sinc * w
        })
        .collect();
    (0..NET_PIECE)
        .map(|i| {
            let mut y = [0.0f64; 2];
            for (k, h) in taps.iter().enumerate() {
                if let Some(f) = (i + k).checked_sub(50).and_then(|j| raw.get(j)) {
                    y[0] += h * f[0];
                    y[1] += h * f[1];
                }
            }
            [y[0] as f32, y[1] as f32]
        })
        .collect()
}

fn near(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
#[test]
fn the_formula_song_is_the_one_the_probes_were_made_from() {
    let song = formula_song();
    for (i, l, r) in probes::SIGNAL {
        assert!(near(song[i][0], l, 1e-6) && near(song[i][1], r, 1e-6), "sample {i}: {:?} vs {l} {r}", song[i]);
    }
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
#[test]
fn the_band_is_measured_as_the_trainer_measured_it() {
    let song = formula_song();
    let band = crate::restore::band(|i| f64::from((song[i][0] + song[i][1]) / 2.0), song.len(), 48_000.0).unwrap();
    assert_eq!(band, crate::restore::Band { top_hz: probes::TOP_HZ, shelf_hz: Some(probes::SHELF_HZ) });
    assert_eq!(band.cut(48_000.0), probes::CUT_HZ);
}

#[test]
fn the_keep_mask_is_the_trainers() {
    let keep = keep_mask(probes::CUT_HZ);
    let fall: std::collections::HashMap<usize, f32> = probes::KEEP_FALL.into_iter().collect();
    for (k, &v) in keep.iter().enumerate() {
        let want = fall.get(&k).copied().unwrap_or(if k <= probes::KEEP_LAST_WHOLE { 1.0 } else { 0.0 });
        assert!(near(v, want, 2e-7), "bin {k}: {v} vs {want}");
    }
    assert!(keep_mask(FULL_TOP_HZ).iter().all(|&v| v == 1.0));
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
#[test]
fn the_spectrum_goes_in_and_comes_back_as_the_trainer_made_it() {
    let song = formula_song();
    let gain = level(&song);
    assert!(near(gain, probes::GAIN, probes::GAIN * 1e-5), "gain {gain} vs {}", probes::GAIN);
    let mut spectra = Spectra::new();
    let mut spec = vec![0.0; 4 * NET_BINS * NET_FRAMES];
    spectra.to_spec(&song, probes::GAIN, &mut spec);
    let (mut worst, mut above) = (0.0f32, 0.0f32);
    for (c, k, t, want) in probes::SPEC {
        let got = spec[(c * NET_BINS + k) * NET_FRAMES + t];
        // Above the cut the song is down to single-precision FFT rounding on both sides, which the compression
        // lifts: there only the size is held to. In the band, values near zero are held to an absolute 1e-4 (the
        // FFT's own rounding differs between x86 and ARM SIMD, and the cube root lifts it near zero).
        let off = (got - want).abs() / want.abs().max(1.0);
        if (k as f32) * 46.875 < probes::CUT_HZ - KEEP_FADE_HZ {
            assert!(off < 1e-4, "channel {c} bin {k} frame {t}: {got} vs {want}");
            worst = worst.max(off);
        } else {
            assert!((got - want).abs() < 1e-2, "channel {c} bin {k} frame {t}: {got} vs {want}");
            above = above.max((got - want).abs());
        }
    }
    eprintln!("spectrum probes: worst relative difference {worst:.2e} in the band, {above:.2e} above the cut");
    let mut back = vec![[0.0; 2]; NET_PIECE];
    spectra.to_wave(&spec, probes::GAIN, &mut back);
    for (i, l, r) in probes::INVERSE {
        assert!(near(back[i][0], l, 2e-5) && near(back[i][1], r, 2e-5), "sample {i}: {:?} vs {l} {r}", back[i]);
    }
}

/// End to end through the network: needs `restorer.rten` (the smoke export, an ONNX file under that name) in
/// `DJSUGAR_MODELS`, fetched on the build box, never committed.
#[test]
fn the_network_gives_what_it_gave_in_training() {
    let Some(dir) = std::env::var_os("DJSUGAR_MODELS").map(std::path::PathBuf::from) else {
        eprintln!("skipped: no restorer in DJSUGAR_MODELS");
        return;
    };
    if !dir.join(Kind::Rten.file(NAME)).is_file() {
        eprintln!("skipped: no restorer in DJSUGAR_MODELS");
        return;
    }
    let net = open(&dir).unwrap();
    let song = formula_song();
    let mut out = vec![[0.0; 2]; NET_PIECE];
    let began = std::time::Instant::now();
    net.restore(&song, probes::CUT_HZ, &mut out).unwrap();
    eprintln!("the network ran one piece on {} in {} ms", net.chip(), began.elapsed().as_millis());
    let mut worst = 0.0f32;
    for (i, l, r) in probes::AUDIO {
        worst = worst.max((out[i][0] - l).abs().max((out[i][1] - r).abs()));
    }
    eprintln!("audio probes: worst difference {worst:.2e} of a peak of {}", probes::AUDIO_PEAK);
    assert!(worst < 1e-3 * probes::AUDIO_PEAK);
}
