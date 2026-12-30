//! Listening numbers for the drive lane and the rack around every effect: how loud a drive, crusher, noise or brake
//! leaves real-looking music at the settings DJs use, and how the rack switches, mixes and splits bands.
//! cargo test --release -p djsugar-engine fx_rack_sound -- --ignored --nocapture (FX_RENDER_DIR=dir also writes WAVs).

use super::quality::{drums, write_wav};
use super::*;

const SR: f32 = 48_000.0;
const CTX: Ctx = Ctx { sample_rate: SR, beat_seconds: 0.5, beat: None };

fn secs(s: f32) -> usize {
    (s * SR) as usize
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| f64::from(v * v)).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
}

fn metric(name: &str, v: f32) {
    println!("METRIC {name} {v:.3}");
}

fn instance(kind: Kind, p: &[f32]) -> Instance {
    let mut inst = Instance::with_memory(SR);
    inst.kind = Some(kind);
    inst.reset();
    let d = MANIFESTS[kind as usize].defaults;
    let all = std::array::from_fn(|k| p.get(k).copied().or(d.get(k).map(|&v| v as f32)).unwrap_or(0.5));
    inst.prepare(&all, CTX);
    inst
}

/// A club-ish loop: the drums, a 55 Hz bass on the off-beats and a soft chord, mono.
pub(super) fn music(frames: usize) -> Vec<f32> {
    let d = drums(frames);
    let beat = secs(0.5);
    d.iter()
        .enumerate()
        .map(|(i, &v)| {
            let t = i as f32 / SR;
            let k = (i + beat / 2) % beat;
            let bass = (TAU * 55.0 * t).sin() * 0.35 * (-(k as f32) / SR * 6.0).exp();
            let chord = [220.0, 277.2, 329.6].iter().map(|f| (TAU * f * t).sin()).sum::<f32>() * 0.04;
            v + bass + chord
        })
        .collect()
}

/// `input` through `kind` at `p`; the output level against dry from 2 s on, in dB, and the output.
fn level(kind: Kind, p: &[f32], input: &[f32]) -> (f32, Vec<[f32; 2]>) {
    let mut inst = instance(kind, p);
    let out: Vec<[f32; 2]> = input.iter().map(|&v| inst.process([v, v])).collect();
    let l: Vec<f32> = out[secs(2.0)..].iter().map(|f| f[0]).collect();
    (db(rms(&l)) - db(rms(&input[secs(2.0)..])), out)
}

#[test]
#[ignore = "writes listening renders and prints numbers; run on demand"]
fn fx_rack_sound() {
    let (drums, music) = (drums(secs(6.0)), music(secs(6.0)));
    for (name, input) in [("drums", &drums), ("music", &music)] {
        write_wav(&format!("{name}_dry"), &input.iter().map(|&v| [v, v]).collect::<Vec<_>>());
        for d in [0.3, 0.6, 0.9] {
            let (lv, out) = level(Kind::Drive, &[d, 0.7], input);
            metric(&format!("drive{d}.{name}_level_vs_dry_db"), lv);
            write_wav(&format!("{name}_drive{d}"), &out);
        }
        for (k, n, p) in [
            (Kind::Bitcrusher, "crusher", &[0.3, 0.4][..]),
            (Kind::Bitcrusher, "crusher_hard", &[0.1, 0.15][..]),
            (Kind::Noise, "noise", &[0.8, 0.5, 0.4][..]),
            (Kind::Compressor, "compressor", &[0.6][..]),
        ] {
            let (lv, out) = level(k, p, input);
            metric(&format!("{n}.{name}_level_vs_dry_db"), lv);
            write_wav(&format!("{name}_{n}"), &out);
        }
    }
    // A DJM's FX Frequency: the echo and reverb on everything, then with the lows left dry.
    for (k, n, p) in
        [(Kind::Echo, "echo", &[0.5, 0.6, 0.5, 1.0][..]), (Kind::Reverb, "reverb", &[0.7, 0.75, 0.5, 1.0][..])]
    {
        for (bands, b) in [([true; 3], "all"), ([false, true, true], "no_lows")] {
            let out = through_bands(k, p, bands, 1.0, &music);
            // The dry it plays against: the same unit at no mix (through the crossover's all-pass with a band off).
            let dry = through_bands(k, p, bands, 0.0, &music);
            // What the effect adds under 100 Hz (an 8th-order low-pass of output minus dry), against the dry's lows.
            let lows = |x: &mut dyn Iterator<Item = f32>| {
                let mut lp = [Svf::default(); 4];
                for f in &mut lp {
                    f.set(SR, 100.0, std::f32::consts::FRAC_1_SQRT_2);
                }
                let y: Vec<f32> = x.map(|v| lp.iter_mut().fold([v, v], |v, f| f.process(v)[0])[0]).collect();
                rms(&y[secs(2.0)..])
            };
            let added = lows(&mut out.iter().zip(&dry).map(|(y, x)| y - x));
            let dry = lows(&mut dry.iter().copied());
            metric(&format!("rack_{n}_{b}.added_lows_vs_dry_lows_db"), db(added) - db(dry));
            write_wav(&format!("music_rack_{n}_{b}"), &out.iter().map(|&v| [v, v]).collect::<Vec<_>>());
        }
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn turning_the_drive_up_adds_grit_not_volume_on_music() {
    for input in [drums(secs(5.0)), music(secs(5.0))] {
        for d in [0.3, 0.6, 0.9] {
            let (lv, _) = level(Kind::Drive, &[d, 0.7], &input);
            assert!(lv.abs() < 1.0, "drive {d}: {lv} dB against dry");
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn the_band_split_is_flat_and_keeps_the_lows_out_of_the_bands_above() {
    let mut split = BandSplit::new(SR);
    let bass = |i: usize| (TAU * 50.0 * i as f32 / SR).sin() * 0.5;
    let (mut above, mut sums, mut ins) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..secs(1.0) {
        let ([_, mid, high], sum) = split.process([bass(i); 2]);
        above.push(mid[0] + high[0]);
        sums.push(sum[0]);
        ins.push(bass(i));
    }
    let leak = db(rms(&above[secs(0.2)..]) / rms(&ins[secs(0.2)..]));
    assert!(leak < -40.0, "50 Hz in the mids and highs at {leak} dB");
    // The sum is an all-pass of the input: its level is the input's at every frequency.
    let input = music(secs(2.0));
    let mut split = BandSplit::new(SR);
    let sum: Vec<f32> = input.iter().map(|&v| split.process([v, v]).1[0]).collect();
    let off = db(rms(&sum[secs(0.5)..]) / rms(&input[secs(0.5)..]));
    assert!(off.abs() < 0.1, "the bands add up {off} dB off");
    // What a unit sends and leaves round its effects always add up to the dry it mixes against.
    let mut split = BandSplit::new(SR);
    let worst = input.iter().enumerate().fold(0.0f32, |m, (i, &v)| {
        let t = (i % 64) as f32 / 64.0;
        let [send, rest, dry] = band_send(&mut split, [v, -v], [1.0; 3], [0.0, 1.0, 0.5], t);
        m.max((send[0] + rest[0] - dry[0]).abs()).max((send[1] + rest[1] - dry[1]).abs())
    });
    assert!(worst < 1e-5, "off by {worst}");
}

/// A rack with a hard Bitcrusher on deck 1 sending only the bands `bands` (low, mid, high); `input` through it.
fn crushed_bands(bands: [bool; 3], input: &[f32]) -> Vec<f32> {
    through_bands(Kind::Bitcrusher, &[0.0, 0.1], bands, 1.0, input)
}

/// A rack with `kind` at `p` on deck 1 sending only the bands `bands` (low, mid, high), the unit at `mix`; `input`
/// through it.
fn through_bands(kind: Kind, p: &[f32], bands: [bool; 3], mix: f64, input: &[f32]) -> Vec<f32> {
    let reg = ControlRegistry::new();
    let mut rack = EffectRack::new(&reg, f64::from(SR));
    let unit = |k: &str| reg.get("[EffectRack1_EffectUnit1]", k).unwrap();
    let slot = |s: usize, k: &str| reg.get(&format!("[EffectRack1_EffectUnit1_Effect{s}]"), k).unwrap();
    unit("group_[Channel1]_enable").set(1.0);
    unit("enabled").set(1.0);
    unit("mix").set(mix);
    for (b, on) in ["band_low", "band_mid", "band_high"].iter().zip(bands) {
        unit(b).set_bool(on);
    }
    let loaded = KINDS.iter().position(|&k| k == kind).unwrap() + 1;
    slot(1, "loaded_effect").set(loaded as f64);
    for s in 2..=3 {
        slot(s, "enabled").set(0.0);
    }
    let beats = [0.5; TARGETS];
    rack.prepare(beats, 0.0);
    for (k, &v) in p.iter().enumerate() {
        slot(1, &format!("parameter{}", k + 1)).set(f64::from(v));
    }
    slot(1, "enabled").set(1.0);
    let mut out = Vec::new();
    for (n, chunk) in input.chunks(BLOCK).enumerate() {
        rack.prepare(beats, n as f64 * BLOCK as f64 / f64::from(SR));
        let mut buf: Vec<[f32; 2]> = chunk.iter().map(|&v| [v, v]).collect();
        rack.process_block(0, &mut buf);
        rack.finish(buf.len());
        out.extend(buf.iter().map(|f| f[0]));
    }
    out
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_unit_sent_only_the_lows_leaves_the_highs_untouched() {
    let hats = |i: usize| (TAU * 8_000.0 * i as f32 / SR).sin() * 0.3;
    let input: Vec<f32> = (0..secs(0.5)).map(hats).collect();
    // Against the unit's own dry (at no mix), which has the crossover's all-pass in it with a band off.
    let err = |bands: [bool; 3]| {
        let dry = through_bands(Kind::Bitcrusher, &[0.0, 0.1], bands, 0.0, &input);
        let out = crushed_bands(bands, &input);
        let d: Vec<f32> = out.iter().zip(&dry).skip(secs(0.1)).map(|(y, x)| y - x).collect();
        db(rms(&d) / rms(&dry[secs(0.1)..]))
    };
    let (lows, all) = (err([true, false, false]), err([true; 3]));
    assert!(all > -10.0, "the crusher at full band barely changed the highs: {all} dB");
    assert!(lows < -30.0, "the crusher on the lows only changed the highs by {lows} dB");
}

#[test]
#[ignore = "timing; run on demand in release"]
fn fx_rack_band_bench() {
    // What sending only some bands adds per frame: the split, on top of the effects (all bands on skips it).
    let input = music(secs(4.0));
    let mut split = BandSplit::new(SR);
    let t = std::time::Instant::now();
    let mut acc = 0.0f32;
    for &v in &input {
        let [send, rest, _] = band_send(&mut split, [v, v], [0.0, 1.0, 1.0], [0.0, 1.0, 1.0], 1.0);
        acc += send[0] + rest[1];
    }
    let ns = t.elapsed().as_nanos() as f64 / input.len() as f64;
    metric("band_split.ns_per_frame", ns as f32);
    assert!(acc.is_finite());
}
