use super::super::quality::{drums, write_wav};
use super::super::*;

const SR: f32 = 48_000.0;
/// 120 BPM.
const BEAT: usize = 24_000;
const BUF: usize = 256;

const ADDED: [Kind; 15] = [
    Kind::Delay,
    Kind::PingPong,
    Kind::Helix,
    Kind::TripletFilter,
    Kind::TripletRoll,
    Kind::Reverse,
    Kind::Mobius,
    Kind::BarberPole,
    Kind::Stretch,
    Kind::Freeze,
    Kind::RingMod,
    Kind::Formant,
    Kind::PeakFilter,
    Kind::Bouncer,
    Kind::Wormhole,
];

fn knobs(kind: Kind, set: &[(usize, f32)]) -> [f32; MAX_PARAMETERS] {
    let d = MANIFESTS[kind as usize].defaults;
    let mut p = std::array::from_fn(|k| d.get(k).map_or(0.0, |&v| v as f32));
    for &(k, v) in set {
        p[k] = v;
    }
    p
}

/// Runs `kind` over `input` from beat 0 of a 120 BPM grid, preparing it every buffer as the rack does.
fn run(kind: Kind, set: &[(usize, f32)], input: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut inst = Instance::with_memory(SR);
    inst.kind = Some(kind);
    inst.reset();
    let p = knobs(kind, set);
    let mut out = Vec::with_capacity(input.len());
    for (b, chunk) in input.chunks(BUF).enumerate() {
        let beat = (b * BUF) as f64 / BEAT as f64;
        inst.prepare(&p, Ctx { sample_rate: SR, beat_seconds: 0.5, beat: Some(beat) });
        out.extend(chunk.iter().map(|&x| inst.process(x)));
    }
    out
}

fn mono(v: &[f32]) -> Vec<[f32; 2]> {
    v.iter().map(|&x| [x, x]).collect()
}

fn rms(x: &[[f32; 2]]) -> f32 {
    (x.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>() / (2 * x.len().max(1)) as f32).sqrt()
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

fn impulse(frames: usize, at: usize) -> Vec<[f32; 2]> {
    (0..frames).map(|i| if i == at { [1.0; 2] } else { [0.0; 2] }).collect()
}

fn sine(hz: f32, frames: usize) -> Vec<[f32; 2]> {
    (0..frames).map(|i| [(TAU * hz * i as f32 / SR).sin() * 0.5; 2]).collect()
}

/// The frame of the loudest sample of channel `c` in `from..to`.
fn loudest(out: &[[f32; 2]], c: usize, from: usize, to: usize) -> usize {
    (from..to).max_by(|&a, &b| out[a][c].abs().total_cmp(&out[b][c].abs())).unwrap_or(from)
}

#[test]
fn every_added_effect_is_registered_with_a_name_and_its_knobs() {
    for kind in ADDED {
        let loaded = (kind as usize + 1) as f64;
        assert!(!effect_name(loaded).is_empty(), "{kind:?}");
        assert_eq!(parameter_names(loaded).len(), parameter_defaults(loaded).len(), "{kind:?}");
    }
    assert!(Kind::Delay.trails() && Kind::PingPong.trails() && Kind::Helix.trails() && Kind::Wormhole.trails());
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn every_added_effect_is_silent_on_silence() {
    for kind in ADDED {
        let out = run(kind, &[], &vec![[0.0; 2]; 2 * BEAT]);
        assert!(out.iter().all(|f| *f == [0.0; 2]), "{kind:?}");
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn switching_any_added_effect_on_mid_tone_does_not_click() {
    let input = sine(200.0, BEAT);
    let fade = fade_step(SR);
    for kind in ADDED {
        let wet = run(kind, &[], &input);
        // The rack fades the slot in from dry over 5 ms.
        let mut g = 0.0f32;
        let out: Vec<f32> = input
            .iter()
            .zip(&wet)
            .map(|(x, y)| {
                g = (g + fade).min(1.0);
                x[0] + (y[0] - x[0]) * g
            })
            .collect();
        let largest =
            |from: usize, to: usize| out[from..to].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
        // Against its own sound once settled: a saw's edges are the sound, not a click.
        let (start, settled) = (largest(0, 4_800), largest(BEAT / 2, BEAT));
        assert!(start < 0.05f32.max(1.5 * settled), "{kind:?} jumped {start}, settled {settled}");
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn delay_repeats_once_exactly_a_beat_later() {
    let out = run(Kind::Delay, &[(1, 1.0), (2, 0.5)], &impulse(4 * BEAT, 1_000));
    let at = loudest(&out, 0, 2_000, 3 * BEAT);
    assert!(at.abs_diff(1_000 + BEAT) <= 4, "repeat at {at}");
    let second = loudest(&out, 0, 1_000 + 2 * BEAT - 200, 1_000 + 2 * BEAT + 200);
    assert!(out[second][0].abs() < 0.01 * out[at][0].abs(), "a second repeat: {}", out[second][0]);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn ping_pong_bounces_left_then_right_on_the_beat() {
    let out = run(Kind::PingPong, &[(0, 0.5), (1, 0.6), (2, 1.0)], &impulse(4 * BEAT, 100));
    let half = BEAT / 2;
    let l = loudest(&out, 0, 1_000, half + half / 2);
    let r = loudest(&out, 1, half + half / 2, 2 * half + half / 2);
    assert!(l.abs_diff(100 + half) <= 3, "left at {l}");
    assert!(r.abs_diff(100 + 2 * half) <= 3, "right at {r}");
    assert!(out[l][0].abs() > 4.0 * out[l][1].abs(), "first repeat not on the left");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_held_helix_keeps_its_loop_ringing_after_the_music_stops() {
    let mut input = mono(&drums(2 * BEAT));
    input.resize(10 * BEAT, [0.0; 2]);
    let out = run(Kind::Helix, &[(1, 1.0)], &input);
    let early = rms(&out[2 * BEAT..4 * BEAT]);
    let late = rms(&out[8 * BEAT..]);
    assert!(early > 0.01 && db(late / early) > -3.0, "loop {early} then {late}");
}

/// The frame of the quietest block in each `cycle` frames, after the first.
fn dips(out: &[[f32; 2]], cycle: usize) -> Vec<usize> {
    let block = 64;
    (1..out.len() / cycle)
        .map(|k| {
            let start = k * cycle;
            (start..start + cycle - block)
                .step_by(block)
                .min_by(|&a, &b| rms(&out[a..a + block]).total_cmp(&rms(&out[b..b + block])))
                .unwrap_or(start)
        })
        .collect()
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn the_triplet_filter_closes_on_triplets_of_the_grid() {
    // Time 0.5: two beats as triplets, 4/3 of a beat.
    let cycle = BEAT * 4 / 3;
    let out = run(Kind::TripletFilter, &[(0, 0.5), (1, 1.0), (2, 0.0)], &sine(4_000.0, 8 * cycle));
    for (k, d) in dips(&out, cycle).into_iter().enumerate() {
        let want = (k + 1) * cycle + cycle / 2;
        assert!(d.abs_diff(want) < cycle / 20, "dip {k} at {d}, wanted {want}");
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn the_triplet_roll_repeats_a_sixth_of_a_beat() {
    let input: Vec<[f32; 2]> = (0..2 * BEAT).map(|i| [(i as f32 * 0.001).sin(); 2]).collect();
    let out = run(Kind::TripletRoll, &[(0, 0.5)], &input);
    let slice = BEAT / 6;
    for i in [slice + 500, 3 * slice + 1_000] {
        assert!((out[i][0] - out[i + slice][0]).abs() < 1e-6, "not a {slice}-frame loop at {i}");
    }
    assert!((out[slice + 500][0] - input[slice + 500][0]).abs() > 0.01, "still live");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn reverse_plays_the_music_backwards() {
    // A tone swelling up over each beat comes out fading down.
    let input: Vec<[f32; 2]> =
        (0..8 * BEAT).map(|i| [(TAU * 1_000.0 * i as f32 / SR).sin() * (i % BEAT) as f32 / BEAT as f32; 2]).collect();
    let out = run(Kind::Reverse, &[(0, 0.75), (1, 1.0)], &input);
    let levels = |x: &[[f32; 2]]| x[2 * BEAT..].chunks(480).map(rms).collect::<Vec<f32>>();
    let falls = |l: Vec<f32>| l.windows(2).filter(|w| w[1] < w[0]).count() as f32 / (l.len() - 1) as f32;
    let (wet, dry) = (falls(levels(&out)), falls(levels(&input)));
    assert!(wet > 0.6 && dry < 0.1, "falling {wet} of the time, dry {dry}");
}

/// The quietest and loudest of `out - input` over 100 ms windows, in dB apart.
fn steadiness(out: &[[f32; 2]], input: &[[f32; 2]]) -> f32 {
    let diff: Vec<[f32; 2]> = out.iter().zip(input).map(|(y, x)| [y[0] - x[0], y[1] - x[1]]).collect();
    let levels: Vec<f32> = diff.chunks(4_800).map(rms).collect();
    let (lo, hi) = levels.iter().fold((f32::MAX, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    db(hi / lo)
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn mobius_climbs_for_ever_without_gaps_and_rides_the_music() {
    let input = vec![[0.3; 2]; 16 * BEAT];
    let out = run(Kind::Mobius, &[(0, 0.4), (1, 1.0)], &input);
    let swing = steadiness(&out[BEAT..], &input[BEAT..]);
    assert!(swing < 6.0, "the tone swells {swing} dB");
    let quiet = run(Kind::Mobius, &[(0, 0.4), (1, 1.0)], &vec![[0.03; 2]; 4 * BEAT]);
    let loud = rms(&out[BEAT..2 * BEAT].iter().map(|f| [f[0] - 0.3, f[1] - 0.3]).collect::<Vec<_>>());
    let soft = rms(&quiet[BEAT..2 * BEAT].iter().map(|f| [f[0] - 0.03, f[1] - 0.03]).collect::<Vec<_>>());
    assert!((db(loud / soft) - 20.0).abs() < 3.0, "tone at {loud} and {soft}");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn the_barber_pole_sweeps_for_ever_at_a_steady_level() {
    let input = mono(&drums(16 * BEAT));
    let out = run(Kind::BarberPole, &[], &input);
    let level = db(rms(&out[2 * BEAT..]) / rms(&input[2 * BEAT..]));
    assert!(level.abs() < 3.0, "{level} dB from dry");
    let windows: Vec<f32> = out[2 * BEAT..]
        .chunks(2 * BEAT)
        .zip(input[2 * BEAT..].chunks(2 * BEAT))
        .map(|(y, x)| db(rms(y) / rms(x)))
        .collect();
    let spread = windows.iter().fold(f32::MIN, |m, &v| m.max(v)) - windows.iter().fold(f32::MAX, |m, &v| m.min(v));
    assert!(spread < 2.0, "level over bars: {windows:?}");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn stretch_slows_the_music_down_keeping_its_pitch() {
    // Silence, then a 440 Hz tone a second in: at half speed it is heard two seconds in.
    let tone = sine(440.0, 10 * BEAT);
    let input: Vec<[f32; 2]> = (0..10 * BEAT).map(|i| if i < 2 * BEAT { [0.0; 2] } else { tone[i] }).collect();
    let out = run(Kind::Stretch, &[(0, 1.0 / 3.0), (1, 0.5), (3, 1.0)], &input);
    assert!(rms(&out[(2.5 * BEAT as f32) as usize..(3.6 * BEAT as f32) as usize]) < 0.01, "the tone came early");
    let tail = &out[5 * BEAT..7 * BEAT];
    assert!(rms(tail) > 0.15, "no tone after: {}", rms(tail));
    let crossings = tail.windows(2).filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0).count() as f32;
    let hz = crossings / (2 * BEAT) as f32 * SR;
    assert!((hz - 440.0).abs() < 15.0, "pitch {hz} Hz");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn freeze_holds_the_sound_after_the_music_stops() {
    let mut input = mono(&drums(BEAT));
    input.resize(8 * BEAT, [0.0; 2]);
    let out = run(Kind::Freeze, &[(0, 0.6667)], &input);
    let held = rms(&out[4 * BEAT..]);
    let dry = rms(&input[..BEAT]);
    assert!(db(held / dry).abs() < 6.0, "held at {} dB", db(held / dry));
}

/// Goertzel power of channel 0 at `hz`.
fn power(x: &[[f32; 2]], hz: f32) -> f32 {
    let w = TAU * hz / SR;
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for f in x {
        let s = f[0] + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    (s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2) / (x.len() * x.len()) as f32
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn ring_mod_moves_a_tone_to_the_sum_and_difference_at_the_drys_level() {
    // Frequency 0.5: a carrier at sqrt(20 * 5000) = 316 Hz.
    let input = sine(1_000.0, BEAT);
    let out = run(Kind::RingMod, &[(0, 0.5), (1, 1.0), (2, 0.0)], &input);
    let tail = &out[BEAT / 2..];
    assert!(power(tail, 1_000.0) < 0.01 * power(tail, 1_316.0), "the tone itself is left");
    assert!(power(tail, 684.0) > 0.3 * power(tail, 1_316.0), "no difference tone");
    let level = db(rms(tail) / rms(&input[BEAT / 2..]));
    assert!(level.abs() < 1.0, "{level} dB");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn formant_and_peak_filter_stay_at_the_drys_level() {
    let input = mono(&drums(12 * BEAT));
    for (kind, set) in [
        (Kind::Formant, &[(3, 1.0)][..]),
        (Kind::Formant, &[(1, 0.0)][..]),
        (Kind::PeakFilter, &[(1, 1.0), (2, 1.0)][..]),
        (Kind::PeakFilter, &[(0, 0.1)][..]),
    ] {
        let out = run(kind, set, &input);
        let level = db(rms(&out[6 * BEAT..]) / rms(&input[6 * BEAT..]));
        assert!(level.abs() < 2.0, "{kind:?} {set:?}: {level} dB");
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn the_bouncer_repeats_closer_and_closer() {
    let input: Vec<[f32; 2]> = (0..8 * BEAT).map(|i| if i < 200 { [1.0; 2] } else { [0.0; 2] }).collect();
    let out = run(Kind::Bouncer, &[(0, 2.0 / 3.0), (1, 0.5), (2, 1.0)], &input);
    let onsets: Vec<usize> = (1..out.len()).filter(|&i| out[i][0] > 0.5 && out[i - 1][0] <= 0.5).collect();
    assert!(onsets.len() > 5, "{onsets:?}");
    let gaps: Vec<usize> = onsets.windows(2).map(|w| w[1] - w[0]).collect();
    // The first bounce half a beat in, then each gap 0.75 of the last.
    assert!(onsets[0].abs_diff(BEAT / 2) < 100 && gaps[0].abs_diff(BEAT * 3 / 8) < 4, "{onsets:?}");
    for g in gaps.windows(2).take(4) {
        let r = g[1] as f32 / g[0] as f32;
        assert!((r - 0.75).abs() < 0.02, "gaps {gaps:?}");
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn the_wormhole_rings_on_after_the_music_stops_and_dies_away() {
    let mut input = mono(&drums(2 * BEAT));
    input.resize(40 * BEAT, [0.0; 2]);
    let out = run(Kind::Wormhole, &[(0, 0.6)], &input);
    let levels: Vec<f32> = out.chunks(BEAT).map(rms).collect();
    assert!(rms(&out[3 * BEAT..4 * BEAT]) > 0.005, "no tail {levels:?}");
    assert!(rms(&out[38 * BEAT..]) < 1e-3, "the tail never ends");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
#[ignore = "writes WAVs: FX_RENDER_DIR=dir cargo test --release -p djsugar-engine fx_added_render -- --ignored"]
fn fx_added_render() {
    let input = mono(&drums(16 * BEAT));
    for kind in ADDED {
        let set: &[(usize, f32)] = match kind {
            Kind::Wormhole => &[(0, 0.8)],
            Kind::Mobius => &[(1, 0.8)],
            _ => &[],
        };
        // Dry for two bars, the effect for two, then its tail.
        let wet = run(kind, set, &input[8 * BEAT..]);
        let mut out: Vec<[f32; 2]> = input[..8 * BEAT].to_vec();
        out.extend(wet);
        let name = AVAILABLE_EFFECTS[kind as usize].to_lowercase().replace(' ', "_");
        write_wav(&format!("added_{name}"), &out);
    }
}
