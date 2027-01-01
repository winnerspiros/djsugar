use super::*;
use crate::instrument::{InstrumentSpec, Kind};
use crate::rt_guard::assert_no_alloc;
use crate::sample::{Bank, Sample};

const RATE: f32 = 48_000.0;

/// A steady tone of 440 Hz on key 60, shaped by these knobs.
fn tone(knobs: &[(usize, f32)]) -> Box<dyn Instrument> {
    let mut bank = Bank::default();
    let wave = (0..RATE as usize * 8).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / RATE).sin() * 0.5);
    bank.insert(1, Sample::mono(RATE, wave.collect()));
    spec(Kind::Sampler { sample: 1, slices: Vec::new() }, knobs).build(&bank, RATE)
}

fn spec(kind: Kind, knobs: &[(usize, f32)]) -> InstrumentSpec {
    let mut shape = PARAMS.map(|d| d.default).to_vec();
    knobs.iter().for_each(|&(i, v)| shape[i] = v);
    InstrumentSpec { shape, ..InstrumentSpec::new(kind) }
}

fn run(i: &mut dyn Instrument, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    assert_no_alloc(|| {
        for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            i.render(l, r);
        }
    });
    (l, r)
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn hz(x: &[f32]) -> f32 {
    let c = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
    c as f32 * RATE / x.len() as f32
}

/// The knob setting that is `ms` milliseconds.
fn ms(ms: f32) -> f32 {
    (ms / 10_000.0).cbrt()
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn every_knob_has_its_place_and_a_shape_at_rest_changes_nothing() {
    assert_eq!(KNOBS[part(PAN, at::FREE)].desc.name, "Pan LFO starts");
    assert_eq!(KNOBS[part(CUTOFF, at::RATE)].desc.name, "Cutoff LFO rate");
    assert_eq!(knobs::GROUPS.iter().map(|g| g.count).sum::<usize>(), KNOBS.len());
    let mut names: Vec<&str> = PARAMS.iter().map(|d| d.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), PARAMS.len(), "files keep them by name");
    let (mut a, mut b) = (tone(&[]), tone(&[]));
    let mut bank = Bank::default();
    let wave = (0..RATE as usize).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / RATE).sin() * 0.5);
    bank.insert(1, Sample::mono(RATE, wave.collect()));
    let mut plain = InstrumentSpec::new(Kind::Sampler { sample: 1, slices: Vec::new() }).build(&bank, RATE);
    for i in [&mut a, &mut b, &mut plain] {
        i.note_on(60, 1.0);
        i.note_on(64, 0.5);
    }
    let (shaped, plain) = (run(a.as_mut(), 9600).0, run(plain.as_mut(), 9600).0);
    assert!(shaped.iter().zip(&plain).all(|(a, b)| (a - b).abs() < 1e-5));
}

#[test]
fn the_volume_envelope_holds_a_note_past_its_key_and_ends_it() {
    let v = |k| part(VOLUME, k);
    let knobs = [(v(at::AMOUNT), 1.0), (v(at::ATTACK), ms(100.0)), (v(at::SUSTAIN), 0.5), (v(at::DECAY), ms(50.0))];
    let mut i = tone(&[&knobs[..], &[(v(at::RELEASE), ms(200.0))]].concat());
    i.note_on(60, 1.0);
    let l = run(i.as_mut(), 9600).0;
    assert!(peak(&l[..240]) < 0.05 && peak(&l[4300..5000]) > 0.4, "it rises");
    assert!((peak(&l[8600..]) - 0.25).abs() < 0.02, "and stays at half");
    i.note_off(60);
    let l = run(i.as_mut(), 12_000).0;
    assert!(peak(&l[1000..2000]) > 0.05, "heard after its key is up, though its sampler lets go in 30 ms");
    assert_eq!(peak(&l[9700..]), 0.0);
    run(i.as_mut(), 48_000);
    assert!(i.idle());
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn the_filter_cuts_and_its_envelope_touch_and_key_open_it() {
    let loud = |knobs: &[(usize, f32)], key: u8, vel: f32| {
        let mut i = tone(&[&[(at::FILTER, 2.0), (at::CUTOFF, 40.0)], knobs].concat());
        i.note_on(key, vel);
        peak(&run(i.as_mut(), 4800).0[2400..]) / vel
    };
    let shut = loud(&[], 60, 1.0);
    assert!(shut < 0.02, "{shut}");
    let open = [(part(CUTOFF, at::AMOUNT), 6.0), (part(CUTOFF, at::SUSTAIN), 1.0)];
    assert!(loud(&open, 60, 1.0) > 0.4);
    assert!(loud(&[(at::TOUCH_CUTOFF, 8.0)], 60, 1.0) > loud(&[(at::TOUCH_CUTOFF, 8.0)], 60, 0.3) * 4.0);
    assert!(loud(&[(at::KEY_CUTOFF, 2.0)], 84, 1.0) > loud(&[], 84, 1.0) * 10.0);
    // The picture of it says the same: 440 Hz is some 2.4 octaves over the cut.
    let drawn = response(2, 40.0, 0.0, 440.0);
    assert!((drawn - 20.0 * (shut * 2.0).log10()).abs() < 3.0, "{drawn} for {shut}");
    assert!(response(1, 60.0, 0.0, 20.0).abs() < 0.5 && response(3, 60.0, 0.0, 20.0) < -40.0);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn pitch_glides_from_the_last_key_and_an_lfo_shakes_it() {
    let mut i = tone(&[(at::GLIDE, ms(100.0))]);
    i.note_on(60, 1.0);
    run(i.as_mut(), 2400);
    i.note_off(60);
    run(i.as_mut(), 9600);
    i.note_on(72, 1.0);
    let l = run(i.as_mut(), 24_000).0;
    let (first, last) = (hz(&l[..1200]), hz(&l[12_000..]));
    assert!(first < 640.0 && (last - 880.0).abs() < 8.0, "from the old key to the new: {first} {last}");
    let mut i = tone(&[(at::GLIDE, ms(100.0)), (at::GLIDE_WHEN, 1.0)]);
    i.note_on(60, 1.0);
    i.note_off(60);
    run(i.as_mut(), 9600);
    i.note_on(72, 1.0);
    assert!((hz(&run(i.as_mut(), 4800).0) - 880.0).abs() < 25.0, "only joined notes glide");
    let mut i = tone(&[(part(PITCH, at::LFO), 12.0), (part(PITCH, at::WAVE), 2.0), (part(PITCH, at::RATE), 1.0)]);
    i.note_on(60, 1.0);
    let l = run(i.as_mut(), 24_000).0;
    let (up, down) = (hz(&l[1000..11_000]), hz(&l[13_000..23_000]));
    assert!((up - 880.0).abs() < 10.0 && (down - 220.0).abs() < 10.0, "a square: {up} then {down}");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn voices_are_limited_and_one_voice_goes_back_to_the_key_still_down() {
    let sounding = |i: &mut Box<dyn Instrument>| {
        run(i.as_mut(), 1200);
        let l = run(i.as_mut(), 24_000).0;
        hz(&l)
    };
    let mut two = tone(&[(at::VOICES, 2.0)]);
    [60, 72, 84].iter().for_each(|&k| two.note_on(k, 1.0));
    run(two.as_mut(), 1200);
    two.note_off(84);
    two.note_off(72);
    run(two.as_mut(), 9600);
    assert_eq!(peak(&run(two.as_mut(), 4800).0), 0.0, "the first of three was cut");
    for mode in [1.0, 2.0] {
        let mut one = tone(&[(at::MODE, mode)]);
        one.note_on(60, 1.0);
        run(one.as_mut(), 1200);
        one.note_on(72, 1.0);
        assert!((sounding(&mut one) - 880.0).abs() < 8.0);
        one.note_off(72);
        assert!((sounding(&mut one) - 440.0).abs() < 8.0, "back to the first");
        one.note_off(60);
        run(one.as_mut(), 9600);
        assert_eq!(peak(&run(one.as_mut(), 480).0), 0.0);
    }
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn a_joined_note_goes_on_with_its_envelope_and_glides() {
    let env = [(part(VOLUME, at::AMOUNT), 1.0), (part(VOLUME, at::ATTACK), ms(200.0))];
    let mut i = tone(&[&env[..], &[(at::MODE, 2.0), (at::GLIDE, ms(50.0))]].concat());
    i.note_on(60, 1.0);
    run(i.as_mut(), 14_400);
    i.note_on(72, 1.0);
    i.note_off(60);
    let l = run(i.as_mut(), 24_000).0;
    assert!(peak(&l[..480]) > 0.4, "not struck anew");
    assert!((hz(&l[12_000..]) - 880.0).abs() < 8.0);
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
fn pan_and_volume_follow_their_lfos_in_time_with_the_song() {
    let mut i = tone(&[(part(PAN, at::LFO), 1.0), (part(PAN, at::WAVE), 2.0), (part(PAN, at::SYNC), 5.0)]);
    i.transport(Transport { bpm: 120.0, beat: 0.0, playing: false });
    i.note_on(60, 1.0);
    // A square a beat long: a quarter of a second on the right, then on the left.
    let (l, r) = run(i.as_mut(), 24_000);
    assert!(peak(&l[1000..11_000]) < 0.01 && peak(&r[1000..11_000]) > 0.4);
    assert!(peak(&l[13_000..23_000]) > 0.4 && peak(&r[13_000..23_000]) < 0.01);
    let mut i = tone(&[(part(VOLUME, at::LFO), 1.0), (part(VOLUME, at::RATE), 1.0), (part(VOLUME, at::FREE), 1.0)]);
    i.note_on(60, 1.0);
    let l = run(i.as_mut(), 24_000).0;
    assert!(peak(&l[5500..6500]) > 0.48 && peak(&l[17_800..18_200]) < 0.03);
}

#[test]
#[cfg_attr(miri, ignore = "minutes under Miri: every instrument's arithmetic, interpreted")]
fn every_instrument_can_be_shaped_and_falls_silent() {
    let mut bank = Bank::default();
    bank.insert(1, Sample::mono(RATE, (0..24_000).map(|i| (i as f32 * 0.05).sin()).collect()));
    for kind in [
        Kind::Synth,
        Kind::Drums,
        Kind::Bass808,
        Kind::Deep { table: None },
        Kind::Trio,
        Kind::Bass,
        Kind::Struck,
        Kind::Organ,
        Kind::Drum,
        Kind::Epiano,
        Kind::Piano,
        Kind::Sampler { sample: 1, slices: Vec::new() },
    ] {
        let env = [(part(VOLUME, at::AMOUNT), 1.0), (part(VOLUME, at::RELEASE), ms(50.0)), (at::VOICES, 4.0)];
        let t = std::time::Instant::now();
        let mut i = spec(kind.clone(), &env).build(&bank, RATE);
        eprintln!("{kind:?} built in {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
        for key in [36, 38, 42, 46, 48, 50] {
            i.note_on(key, 0.9);
            run(i.as_mut(), 640);
        }
        assert!(peak(&run(i.as_mut(), 4800).0) > 0.02, "{kind:?} is heard");
        i.all_off();
        run(i.as_mut(), 4800);
        assert_eq!(peak(&run(i.as_mut(), 480).0), 0.0, "{kind:?} is let go with its envelope");
    }
}

#[test]
fn an_instruments_own_glide_and_one_voice_are_kept_and_a_closed_hat_still_ends_the_open_one() {
    // The 808 plays one note at a time and glides between joined ones, though each is on another of it.
    let mut i = spec(Kind::Bass808, &[(at::RESONANCE, 0.0)]).build(&Bank::default(), RATE);
    i.note_on(48, 1.0);
    run(i.as_mut(), 9600);
    i.note_on(60, 1.0);
    i.note_off(48);
    let l = run(i.as_mut(), 24_000).0;
    assert!((hz(&l[14_000..]) - 261.6).abs() < 6.0, "one note, at the second key: {}", hz(&l[14_000..]));
    let mut kit = spec(Kind::Drums, &[(at::VOICES, 8.0)]).build(&Bank::default(), RATE);
    let ring = |kit: &mut Box<dyn Instrument>, close: bool| {
        kit.note_on(crate::instrument::DRUM_KEYS[5], 1.0);
        run(kit.as_mut(), 2400);
        if close {
            kit.note_on(crate::instrument::DRUM_KEYS[4], 0.001);
        }
        let loud = peak(&run(kit.as_mut(), 2400).0);
        run(kit.as_mut(), 96_000);
        loud
    };
    assert!(ring(&mut kit, false) > 20.0 * ring(&mut kit, true));
}

#[test]
fn a_bent_808_moves() {
    let mut i = InstrumentSpec::new(Kind::Bass808).build(&Bank::default(), RATE);
    i.note_on(48, 1.0);
    run(i.as_mut(), 9600);
    i.expression(48, 12.0, 0.0, 0.0);
    let l = run(i.as_mut(), 24_000).0;
    assert!((hz(&l[2400..]) - 261.6).abs() < 6.0, "{}", hz(&l[2400..]));
}
