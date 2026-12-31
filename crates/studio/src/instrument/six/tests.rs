use super::patch::OPS;
use super::*;
use crate::fx::Transport;
use crate::instrument::Instrument;
use crate::instrument::{InstrumentSpec, Kind};
use crate::rt_guard::assert_no_alloc;
use crate::sample::Bank;

const RATE: f32 = 48_000.0;

/// A synth whose first operator is a plain held sine and the rest silent, with these knobs turned.
fn six(knobs: &[(usize, f32)]) -> Six {
    let mut s = new(RATE);
    let plain = (0..OPS)
        .flat_map(|o| [(at::op(o, at::SUSTAIN), 1.0), (at::op(o, at::BREAK), 1.0), (at::op(o, at::TOUCH), 0.0)]);
    for (i, v) in plain
        .chain([(at::op(1, at::LEVEL), 0.0), (at::push(0, 1), 0.0), (at::VOLUME, 0.0)])
        .chain(knobs.iter().copied())
    {
        s.set(i, v);
    }
    s
}

fn render(s: &mut Six, frames: usize) -> [Vec<f32>; 2] {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    assert_no_alloc(|| {
        for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            s.render(l, r);
        }
    });
    [l, r]
}

/// A held note's middle, once it has settled.
fn held(knobs: &[(usize, f32)], key: u8) -> Vec<f32> {
    let mut s = six(knobs);
    s.note_on(key, 1.0);
    render(&mut s, 4800);
    let [l, _] = render(&mut s, 9600);
    l
}

/// How strong `hz` is in `x`.
fn at_hz(x: &[f32], hz: f32) -> f32 {
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        let hann = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
        let (s, c) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(RATE)).sin_cos();
        (re, im) = (re + f64::from(*v) * hann * c, im + f64::from(*v) * hann * s);
    }
    (re.hypot(im) * 2.0 / x.len() as f64) as f32
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn one_operator_is_a_plain_sine_at_the_pitch_asked() {
    let x = held(&[], 69);
    assert!((at_hz(&x, 440.0) - 1.0).abs() < 0.02);
    assert!(at_hz(&x, 880.0) < 1e-3 && at_hz(&x, 1320.0) < 1e-3);
    // Half, thrice with a share more, and a pitch of its own whatever the key.
    assert!(at_hz(&held(&[(at::op(0, at::TIMES), 0.0)], 69), 220.0) > 0.95);
    assert!(at_hz(&held(&[(at::op(0, at::TIMES), 3.0), (at::op(0, at::FINE), 0.5)], 69), 1980.0) > 0.95);
    assert!(at_hz(&held(&[(at::op(0, at::TIE), 1.0), (at::op(0, at::FIXED), 81.0)], 40), 880.0) > 0.95);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_pushed_operator_has_the_sidebands_fm_gives() {
    // Pushed by a turn over tau times two: an index of two.
    let depth = (2.0 / std::f32::consts::TAU / 2.0).sqrt();
    let x = held(&[(at::op(1, at::LEVEL), 1.0), (at::op(1, at::TIMES), 3.0), (at::push(0, 1), depth)], 60);
    let hz = crate::dsp::key_to_hz(60.0);
    // Bessel's numbers for two: 0.224 of the note itself, 0.577 three either side, 0.353 six.
    for (n, want) in [(1.0, 0.224), (4.0, 0.577), (2.0, 0.577), (7.0, 0.353), (5.0, 0.353)] {
        let got = at_hz(&x, hz * n);
        assert!((got - want).abs() < 0.03, "{n}: {got}, not {want}");
    }
    let half = held(&[(at::op(1, at::LEVEL), 1.0), (at::push(0, 1), depth), (at::BRIGHTNESS, -1.0)], 60);
    assert!(at_hz(&half, hz) > 0.95, "all the brightness taken away leaves the sine");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn an_operator_fed_back_becomes_a_saw_and_a_ring_of_them_stays_whole() {
    let x = held(&[(at::push(0, 0), 0.4)], 57);
    let two = at_hz(&x, 440.0) / at_hz(&x, 220.0);
    assert!((0.3..0.7).contains(&two), "{two}");
    let ring: Vec<_> = (0..OPS)
        .flat_map(|o| {
            [
                (at::op(o, at::LEVEL), 1.0),
                (at::op(o, at::OUT), 1.0),
                (at::push(o, (o + 1) % OPS), 1.0),
                (at::push(o, o), -1.0),
            ]
        })
        .collect();
    let x = held(&ring, 48);
    assert!(x.iter().all(|v| v.is_finite()) && peak(&x) <= 6.0 && rms(&x) > 0.1);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn high_notes_pushed_hard_do_not_fold_back() {
    let hard = [(at::op(1, at::LEVEL), 1.0), (at::op(1, at::TIMES), 7.0), (at::push(0, 1), 1.0)];
    let x = held(&hard, 96);
    let hz = crate::dsp::key_to_hz(96.0);
    // Anything between the harmonics came back from past the top.
    let between = [0.3f32, 0.7, 1.37, 2.6, 3.4, 4.45].iter().map(|n| at_hz(&x, hz * n)).fold(0.0, f32::max);
    assert!(between < 0.01, "{between}");
    assert!(peak(&x) > 0.3);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn an_envelope_falls_to_its_break_and_on_to_its_sustain() {
    let t = |s: f32| (s / 10.0).cbrt();
    let mut s = six(&[
        (at::op(0, at::FASTER), 0.0),
        (at::op(0, at::ATTACK), t(0.1)),
        (at::op(0, at::DECAY), t(0.1)),
        (at::op(0, at::BREAK), 0.75),
        (at::op(0, at::FALL), t(0.2)),
        (at::op(0, at::SUSTAIN), 0.5),
        (at::op(0, at::RELEASE), t(0.2)),
    ]);
    s.note_on(81, 1.0);
    let [x, _] = render(&mut s, 24_000);
    let near = |at: usize| peak(&x[at - 120..at + 120]);
    assert!((near(2400) - 0.5).abs() < 0.05, "half way up: {}", near(2400));
    assert!((near(4800) - 1.0).abs() < 0.05);
    let db = |v: f32| crate::dsp::gain_to_db(v);
    assert!((db(near(9600)) + 18.0).abs() < 1.0, "{}", db(near(9600)));
    assert!((db(near(23_000)) + 36.0).abs() < 1.0, "{}", db(near(23_000)));
    s.note_off(81);
    render(&mut s, 12_000);
    assert!(s.idle(), "let go, it ends");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_sound_that_dies_away_frees_its_voice_while_the_key_is_down() {
    let mut s = six(&[(at::op(0, at::SUSTAIN), 0.0), (at::op(0, at::FALL), 0.1), (at::op(0, at::DECAY), 0.1)]);
    s.note_on(60, 1.0);
    render(&mut s, 4800);
    assert!(s.idle());
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_note_whose_level_starts_at_nothing_can_still_be_brought_up() {
    let mut s = six(&[(at::op(0, at::LEVEL), 0.0)]);
    s.note_on(60, 1.0);
    render(&mut s, 960);
    s.set(at::op(0, at::LEVEL), 1.0);
    assert!(peak(&render(&mut s, 2400)[0]) > 0.5);
    s.note_off(60);
    render(&mut s, 48_000);
    assert!(s.idle());
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn copies_spread_to_the_sides_and_a_note_leans_where_it_is_put() {
    let mut s = six(&[(at::COPIES, 4.0), (at::SPREAD, 20.0), (at::WIDTH, 1.0)]);
    s.note_on(60, 1.0);
    let [l, r] = render(&mut s, 9600);
    assert!(l.iter().zip(&r).any(|(l, r)| (l - r).abs() > 0.2));
    let mut s = six(&[(at::FILTER, 2.0)]);
    s.note_on(60, 1.0);
    s.pan(60, 1.0);
    let [l, r] = render(&mut s, 2400);
    assert!(peak(&l[64..]) < 1e-3 && peak(&r) > 0.5);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn taken_voices_and_notes_let_go_make_no_steps() {
    let mut s = six(&[]);
    let mut all = Vec::new();
    for k in 0..40u8 {
        s.note_on(40 + k, 0.3);
        all.extend(render(&mut s, 480).into_iter().next().unwrap());
        s.note_off(40 + k.saturating_sub(20));
    }
    // Sixteen sines at up to a kilohertz.
    let step = all.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(step < 16.0 * 0.06, "{step}");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_read_bank_plays_and_every_layout_can_be_laid() {
    let bank = bank::read(&bank::tests::made());
    let mut inst = InstrumentSpec { kind: Kind::Six, params: bank[0].knobs.clone() }.build(&Bank::default(), RATE);
    let (mut l, mut r) = (vec![0.0; 9600], vec![0.0; 9600]);
    inst.note_on(60, 0.8);
    inst.render(&mut l, &mut r);
    assert!((0.05..1.0).contains(&peak(&l)), "{}", peak(&l));
    for (n, layout) in LAYOUTS.iter().enumerate() {
        let mut p = PARAMS.map(|d| d.default);
        (0..OPS).for_each(|o| p[at::op(o, at::LEVEL)] = 0.8);
        layout.lay(&mut p, 0.4);
        let mut inst = InstrumentSpec { kind: Kind::Six, params: p.to_vec() }.build(&Bank::default(), RATE);
        l.fill(0.0);
        inst.note_on(48, 0.8);
        inst.render(&mut l, &mut r);
        assert!((0.02..1.5).contains(&peak(&l)), "layout {}: {}", n + 1, peak(&l));
    }
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn every_knob_is_heard() {
    // All of it a little, so that each knob has something to act on.
    let mut knobs = vec![(at::COPIES, 2.0), (at::CHORUS, 0.3), (at::MODE, 1.0), (at::GLIDE, 0.15)];
    for o in 0..OPS {
        let own =
            [(at::LEVEL, 0.85), (at::OUT, 0.6), (at::TIMES, 1.0 + o as f32), (at::SUSTAIN, 0.5), (at::ATTACK, 0.08)];
        knobs.extend(own.map(|(k, v)| (at::op(o, k), v)));
        // One keeps a pitch of its own, for the knob that sets it.
        knobs.extend([(at::op(o, at::DECAY), 0.15), (at::op(o, at::FALL), 0.2), (at::op(o, at::TIE), 0.0)]);
        knobs.extend([(at::op(o, at::LOW_KEYS), 0.2), (at::op(o, at::HIGH_KEYS), -0.2), (at::op(o, at::MIDDLE), 48.0)]);
    }
    knobs.extend((at::PUSH..at::LFO).map(|i| (i, 0.25)));
    knobs.extend([
        (at::LFO_RATE, 3.5),
        (at::LFO_RISE, 0.1),
        (at::LFO_PITCH, 0.3),
        (at::LFO_BRIGHT, 0.3),
        (at::LFO_VOLUME, 0.3),
    ]);
    knobs.extend([
        (at::BEND, 3.0),
        (at::FILTER, 2.0),
        (at::CUTOFF, 90.0),
        (at::DRIVE, 0.3),
        (at::TRACK, 0.5),
        (at::SWEEP, 1.0),
    ]);
    let phrase = |turned: &[(usize, f32)]| {
        let mut s = new(RATE);
        s.transport(Transport { bpm: 120.0, beat: 0.0, playing: true });
        knobs.iter().chain(turned).for_each(|&(i, v)| s.set(i, v));
        s.note_on(45, 0.6);
        let mut out = render(&mut s, 3200).concat();
        s.note_on(52, 0.9);
        out.extend(render(&mut s, 2400).concat());
        s.note_off(52);
        s.note_off(45);
        out.extend(render(&mut s, 3200).concat());
        out
    };
    let differs = |a: &[f32], b: &[f32]| a.iter().zip(b).any(|(a, b)| (a - b).abs() > 1e-3);
    let plain = phrase(&[]);
    assert!(plain == phrase(&[]) && plain.iter().all(|v| v.is_finite()) && peak(&plain) > 0.05);
    for (i, d) in PARAMS.iter().enumerate() {
        // A pitch of its own is heard once the operator keeps one.
        let fixed = (0..OPS).find(|&o| i == at::op(o, at::FIXED)).map(|o| (at::op(o, at::TIE), 1.0));
        let first: Vec<_> = fixed.into_iter().collect();
        let base = if first.is_empty() { plain.clone() } else { phrase(&first) };
        let heard = [d.min, d.max, (d.min + d.max) * 0.5].iter().any(|v| {
            let turned: Vec<_> = first.iter().copied().chain([(i, *v)]).collect();
            differs(&phrase(&turned), &base)
        });
        assert!(heard, "{} does nothing", d.name);
    }
}
