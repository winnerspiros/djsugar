//! A full desk: 125 inserts beside the master with ten effects each. Every slot is heard, passed by and carried to
//! another place without a click or an allocation. What it costs is in the `speed` example.

use crate::fx::{EffectKind, EffectSpec};
use crate::param::{INSERT_MIX, INSERT_ON, Slot};
use crate::project::Output;
use crate::rt_guard::assert_no_alloc;
use crate::{Bank, Clip, Engine, PPQ, ParamId, Project, Sample, Setup, Studio, TrackSource, connect};

const RATE: f32 = 48_000.0;
const INSERTS: usize = 125;
const SLOTS: usize = 10;

/// The first knob of a stereo width is how wide: 0 folds the sides into their middle.
fn mono() -> EffectSpec {
    EffectSpec { params: vec![0.0], ..EffectSpec::new(EffectKind::Width) }
}

/// A steady level on the left alone into each of the first `played` of 125 inserts, every one with ten effects that
/// leave it as it is; and the inserts' ids.
fn desk(played: usize) -> (Project, Bank, Vec<u16>) {
    let mut p = Project::new("Desk");
    let mut bank = Bank::default();
    bank.insert(1, Sample::stereo(RATE, vec![0.004; 192_000], vec![0.0; 192_000]));
    let ids: Vec<u16> = (1..=INSERTS).map(|n| p.add_bus(&format!("Insert {n}"))).collect();
    for (n, &id) in ids.iter().enumerate() {
        p.strip_mut(id).unwrap().inserts = vec![EffectSpec::new(EffectKind::Width); SLOTS];
        if n < played {
            let t = p.add_track("Level", TrackSource::Audio);
            let t = p.track_mut(t).unwrap();
            t.clips.push(Clip::audio(0, 8 * PPQ, 1));
            t.strip.output = Output::Bus(id);
        }
    }
    (p, bank, ids)
}

fn live(p: &Project, bank: &Bank) -> (Studio, Engine) {
    let (s, e) = connect(p, bank, Setup { helpers: Some(0), ..Setup::new(RATE) });
    s.play();
    (s, e)
}

/// The next `frames` frames, both sides, allocating nothing.
fn play(e: &mut Engine, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    assert_no_alloc(|| {
        for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            e.process_planar(l, r);
        }
    });
    (l, r)
}

/// The biggest step from one frame to the next.
fn step(x: &[f32]) -> f32 {
    x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn every_one_of_125_inserts_is_heard_through_its_ten_slots() {
    let (mut p, bank, ids) = desk(INSERTS);
    let (s, mut e) = live(&p, &bank);
    let (l, r) = play(&mut e, 4096);
    assert!((l[4000] - 0.5).abs() < 1e-3 && r[4000].abs() < 1e-6, "all 125 on the left: {} {}", l[4000], r[4000]);
    // The last slot of the last insert folds its level into the middle, and its light and its mix are its own.
    p.strip_mut(ids[INSERTS - 1]).unwrap().inserts[SLOTS - 1] = mono();
    s.load(&p, &bank);
    let right = |e: &mut Engine| play(e, 4096).1[4000];
    assert!((right(&mut e) - 0.002).abs() < 1e-5);
    let slot = Slot::Insert(SLOTS as u8 - 1);
    let knob = |index| ParamId::new(ids[INSERTS - 1], slot, index);
    s.set_param(knob(INSERT_MIX), 0.5);
    assert!((right(&mut e) - 0.001).abs() < 1e-5, "half of it mixed in");
    s.set_param(knob(INSERT_ON), 0.0);
    assert!(right(&mut e).abs() < 1e-6, "passed by");
    s.set_param(knob(INSERT_ON), 1.0);
    assert!((right(&mut e) - 0.001).abs() < 1e-5, "and back as it was");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_slot_carried_while_it_plays_does_not_click_and_keeps_its_echoes() {
    let (mut p, mut bank, ids) = desk(1);
    let tone = (0..192_000).map(|i| (i as f32 * 0.03).sin() * 0.3).collect();
    bank.insert(1, Sample::mono(RATE, tone));
    let echo = EffectSpec { params: vec![375.0, 0.5], ..EffectSpec::new(EffectKind::Delay) };
    let chain = &mut p.strip_mut(ids[0]).unwrap().inserts;
    (chain[0], chain[5]) = (echo.clone(), EffectSpec { mix: 0.3, ..mono() });
    let whole = play(&mut live(&p, &bank).1, 48_000).0;
    let (s, mut e) = live(&p, &bank);
    let mut out = play(&mut e, 24_064).0;
    // All in the chain treat both sides alike, so in any order they give the same sound.
    p.strip_mut(ids[0]).unwrap().inserts[..].rotate_left(1);
    s.load(&p, &bank);
    out.extend(play(&mut e, 48_000 - 24_064).0);
    let off = out.iter().zip(&whole).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(off < step(&whole) * 0.5, "led over by less than a step of the sound, and no echo lost: {off}");
    // Carried to another insert its echoes end there and then, without a click; nor does one put in or taken out.
    let smooth = step(&out) + 0.02;
    let (from, to) = (ids[0], ids[1]);
    let spec = p.strip_mut(from).unwrap().inserts.pop().unwrap();
    assert_eq!(spec, echo);
    p.strip_mut(to).unwrap().inserts[SLOTS - 1] = spec;
    let line = |out: &[f32], after: &[f32]| step(&[&out[out.len() - 100..], after].concat());
    for edit in 0..3 {
        match edit {
            1 => p.strip_mut(from).unwrap().inserts.insert(0, EffectSpec::new(EffectKind::Distortion)),
            2 => drop(p.strip_mut(from).unwrap().inserts.remove(0)),
            _ => {}
        }
        s.load(&p, &bank);
        let after = play(&mut e, 9_600).0;
        let jump = line(&out, &after);
        assert!(jump < smooth.max(step(&after[2_000..]) + 0.02), "edit {edit}: {jump}");
        out = after;
    }
}
