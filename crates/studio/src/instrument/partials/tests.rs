use super::*;
use crate::dsp::key_to_hz;
use crate::instrument::Instrument;
use crate::rt_guard::assert_no_alloc;
use crate::sample::Sample;

const RATE: f32 = 48_000.0;

/// A synth at its plainest, a held saw, with these knobs turned.
fn synth(image: Option<Arc<Image>>, knobs: &[(usize, f32)]) -> Partials {
    let mut s = new(RATE, image);
    let plain = [(at::ATTACK, 0.0), (at::WIDTH, 0.0), (at::TOUCH, 0.0), (at::VOLUME, 0.0), (at::RELEASE, 0.1)];
    plain.iter().chain(knobs).for_each(|&(i, v)| s.set(i, v));
    s
}

fn render(s: &mut Partials, frames: usize) -> [Vec<f32>; 2] {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    assert_no_alloc(|| {
        for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            s.render(l, r);
        }
    });
    [l, r]
}

fn held(knobs: &[(usize, f32)], key: u8) -> Vec<f32> {
    let mut s = synth(None, knobs);
    s.note_on(key, 1.0);
    render(&mut s, 2400);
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
fn a_saw_has_a_saws_partials_and_none_that_fold_back() {
    let x = held(&[], 57);
    let one = at_hz(&x, 220.0);
    for h in [2.0f32, 5.0, 20.0, 60.0] {
        let got = at_hz(&x, 220.0 * h) * h / one;
        assert!((got - 1.0).abs() < 0.05, "{h}: {got}");
    }
    assert!(at_hz(&x, 330.0) < one * 0.002);
    // At the top of the keyboard only what can be sounded is.
    let x = held(&[(at::BRIGHT, 1.0)], 108);
    let hz = key_to_hz(108.0);
    assert!(at_hz(&x, hz) > 0.05 && at_hz(&x, RATE - hz * 9.0) < 1e-3 && at_hz(&x, hz * 0.5) < 1e-3);
    let square = held(&[(at::SHAPE_A, 1.0)], 57);
    assert!(at_hz(&square, 440.0) < 1e-3 && at_hz(&square, 660.0) > 0.1);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn the_filter_falls_at_its_slope_and_rings_at_its_corner() {
    let open = held(&[], 45);
    // Six decibels an octave, and twenty-eight.
    for (slope, db) in [(0.0f32, 6.0), (0.5, 28.5)] {
        let x = held(&[(at::CUTOFF, 81.0), (at::SLOPE, slope), (at::TRACK, 0.0)], 45);
        let drop = |hz: f32| crate::dsp::gain_to_db(at_hz(&x, hz) / at_hz(&open, hz));
        assert!(drop(440.0).abs() < 0.3, "{}", drop(440.0));
        assert!((drop(1760.0) + db).abs() < 0.6 && (drop(3520.0) + db * 2.0).abs() < 1.0, "{slope}: {}", drop(1760.0));
    }
    let rung = held(&[(at::CUTOFF, 81.0), (at::RESONANCE, 1.0), (at::TRACK, 0.0)], 45);
    assert!(at_hz(&rung, 880.0) > at_hz(&open, 880.0) * 10.0);
    let thin = held(&[(at::LOW_CUT, 81.0), (at::TRACK, 0.0)], 45);
    assert!(at_hz(&thin, 110.0) < at_hz(&open, 110.0) * 0.1 && at_hz(&thin, 1760.0) > at_hz(&open, 1760.0) * 0.95);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn stretched_partials_move_away_from_the_note_and_the_first_stays() {
    let x = held(&[(at::STRETCH, 1.0)], 57);
    assert!(at_hz(&x, 220.0) > 0.4 && at_hz(&x, 440.0) < 0.02);
    assert!(at_hz(&x, 220.0 * 2f32.powf(1.12)) > 0.2);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_plucked_note_loses_its_top_first() {
    let mut s = synth(None, &[(at::PLUCK, 0.7)]);
    s.note_on(45, 1.0);
    let [early, _] = render(&mut s, 4800);
    render(&mut s, 24_000);
    let [late, _] = render(&mut s, 4800);
    let left = |hz: f32| at_hz(&late, hz) / at_hz(&early, hz);
    assert!(left(110.0) > 0.9 && left(1100.0) < 0.2, "{} {}", left(110.0), left(1100.0));
}

/// A voice of sorts: a buzz through two throats' resonances, half a second high and half a second low.
fn sung() -> Sample {
    let mut out = vec![0.0f32; RATE as usize];
    for h in 1..=30 {
        let hz = 200.0 * h as f32;
        for (i, o) in out.iter_mut().enumerate() {
            let throat = if i < 24_000 { 800.0f32 } else { 2400.0 };
            let level = 1.0 / (1.0 + ((hz - throat) / 250.0).powi(2));
            *o += 0.2 * level * (std::f32::consts::TAU * hz * i as f32 / RATE + (h * h) as f32).sin();
        }
    }
    Sample::mono(RATE, out)
}

/// The mean pitch of what sounds, by how strong each two hundred hertz are.
fn colour(x: &[f32], hz: f32) -> f32 {
    let all: Vec<(f32, f32)> = (1..=24).map(|h| (hz * h as f32, at_hz(x, hz * h as f32))).collect();
    all.iter().map(|(f, a)| f * a * a).sum::<f32>() / all.iter().map(|(_, a)| a * a).sum::<f32>()
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_sample_taken_apart_keeps_its_vowel_on_another_key_and_plays_at_any_speed() {
    let image = Arc::new(Image::new(&sung()).unwrap());
    let root = image.root.round() as u8;
    assert_eq!(root, 55);
    let own = [(at::SHAPE_A, patch::OWN as f32)];
    let part = |knobs: &[(usize, f32)], key: u8, skip: usize| {
        let all: Vec<_> = own.iter().chain(knobs).copied().collect();
        let mut s = synth(Some(image.clone()), &all);
        s.note_on(key, 1.0);
        render(&mut s, skip);
        let [l, _] = render(&mut s, 9600);
        l
    };
    let hz = key_to_hz(f32::from(root));
    let (a, b) = (colour(&part(&[], root, 4800), hz), colour(&part(&[], root, 31_000), hz));
    assert!((a - 800.0).abs() < 150.0 && (b - 2400.0).abs() < 250.0, "{a} then {b}");
    // Half an octave up the throat is the same; let go of, it goes up with the note.
    let up = key_to_hz(f32::from(root) + 7.0);
    let kept = colour(&part(&[], root + 7, 4800), up);
    let grown = colour(&part(&[(at::KEEP, 0.0)], root + 7, 4800), up);
    assert!((kept - 800.0).abs() < 170.0 && (grown - 1200.0).abs() < 200.0, "{kept} {grown}");
    // At half speed the change comes at a second; stood still, never; backwards, it starts with the end.
    let slow = colour(&part(&[(at::SPEED, 0.5)], root, 31_000), hz);
    let still = colour(&part(&[(at::SPEED, 0.0), (at::START, 0.9)], root, 4800), hz);
    let back = colour(&part(&[(at::SPEED, -1.0)], root, 4800), hz);
    assert!((slow - 800.0).abs() < 150.0 && still > 2000.0 && back > 2000.0, "{slow} {still} {back}");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_sample_ends_with_its_note_or_goes_round() {
    let image = Arc::new(Image::new(&sung()).unwrap());
    let own = (at::SHAPE_A, patch::OWN as f32);
    let mut once = synth(Some(image.clone()), &[own]);
    once.note_on(55, 1.0);
    render(&mut once, 60_000);
    assert!(once.idle(), "over with the sample, the key still down");
    for way in [1.0, 2.0] {
        for speed in [1.0, -1.0, 2.0] {
            let mut s = synth(Some(image.clone()), &[own, (at::LOOP, way), (at::SPEED, speed), (at::START, 0.2)]);
            s.note_on(55, 1.0);
            render(&mut s, 150_000);
            let [l, _] = render(&mut s, 9600);
            assert!(rms(&l) > 0.05 && peak(&l) < 3.0, "{way} at {speed}: {}", rms(&l));
        }
    }
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_shape_blended_with_a_sample_sounds_on_after_it() {
    let image = Arc::new(Image::new(&sung()).unwrap());
    let own = [(at::SHAPE_A, patch::OWN as f32), (at::SHAPE_B, 0.0), (at::BLEND, 0.1), (at::LFO_RATE, 2.0)];
    let mut s = synth(Some(image), &[&own[..], &[(at::LFO_BLEND, 0.3)]].concat());
    s.note_on(55, 1.0);
    render(&mut s, 96_000);
    assert!(!s.idle() && rms(&render(&mut s, 24_000)[0]) > 0.005, "its saw is heard where the LFO lets it");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_note_let_go_ends_and_many_make_no_steps() {
    let mut s = synth(None, &[(at::SHAPE_A, 3.0)]);
    let mut all = Vec::new();
    for k in 0..30u8 {
        s.note_on(40 + k, 0.3);
        all.extend(render(&mut s, 480).into_iter().next().unwrap());
    }
    let step = all.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(step < 16.0 * 0.04, "{step}");
    (0..30).for_each(|k| s.note_off(40 + k));
    render(&mut s, 4800);
    assert!(s.idle());
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn every_knob_is_heard() {
    let image = Arc::new(Image::new(&sung()).unwrap());
    let own = patch::OWN as f32;
    let knobs = [
        (at::SHAPE_B, own),
        (at::BLEND, 0.4),
        (at::SHIMMER, 0.4),
        (at::SHIMMER_RATE, 2.0),
        (at::COMB, 0.5),
        (at::TURN, 1.0),
        (at::CUTOFF, 90.0),
        (at::RESONANCE, 0.4),
        (at::LOW_CUT, 40.0),
        (at::SWEEP, 1.5),
        (at::F_ATTACK, 0.1),
        (at::F_DECAY, 0.15),
        (at::F_SUSTAIN, 0.4),
        (at::ATTACK, 0.1),
        (at::DECAY, 0.15),
        (at::SUSTAIN, 0.6),
        (at::LFO_RATE, 3.0),
        (at::LFO_RISE, 0.1),
        (at::VIBRATO, 0.3),
        (at::LFO_CUTOFF, 0.3),
        (at::LFO_BLEND, 0.3),
        (at::START, 0.5),
        (at::SPEED, 1.9),
        (at::COPIES, 2.0),
        (at::MODE, 1.0),
        (at::GLIDE, 0.15),
        (at::CHORUS, 0.3),
    ];
    let phrase = |turned: &[(usize, f32)]| {
        let mut s = new(RATE, Some(image.clone()));
        s.transport(crate::fx::Transport { bpm: 120.0, beat: 0.0, playing: true });
        knobs.iter().chain(turned).for_each(|&(i, v)| s.set(i, v));
        s.note_on(45, 0.6);
        let mut out = render(&mut s, 9600).concat();
        s.note_on(52, 0.9);
        out.extend(render(&mut s, 9600).concat());
        s.note_off(52);
        s.note_off(45);
        out.extend(render(&mut s, 4800).concat());
        out
    };
    let plain = phrase(&[]);
    assert!(plain == phrase(&[]) && plain.iter().all(|v| v.is_finite()) && peak(&plain) > 0.05);
    for (i, d) in PARAMS.iter().enumerate() {
        let heard = [d.min, d.max, (d.min + d.max) * 0.5]
            .iter()
            .any(|v| phrase(&[(i, *v)]).iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3));
        assert!(heard, "{} does nothing", d.name);
    }
}
