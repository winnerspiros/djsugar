//! A channel's part of a pattern as the engine plays it: its steps and notes, then what the channel does with them:
//! chords, arpeggio, gate, echoes, how many voices, cutting and being cut by its group, swing and shift.

use djsugar_studio as studio;
use studio::figure::{self, Arp, Figure};
use studio::instrument::Kind as Inst;
use studio::tempo::swing;

use super::rack::{Channel, Note, Pattern, Play, Sound};
use super::render::TICK;
use super::{COLOURS, Project, STEP};

/// The engine's ticks in a step.
const STEPS: i64 = STEP as i64 * TICK;

/// What a channel's notes are made with, the same for every pattern.
#[derive(Clone, Copy, Debug)]
pub struct Voice {
    /// The channel's place.
    on: usize,
    /// The key a step plays, and whether its keys are pitches.
    key: u8,
    pitched: bool,
    /// How long a step's sound lasts when it plays whole.
    ring: Option<i64>,
}

impl Voice {
    pub fn new(p: &Project, on: usize, ring: Option<i64>) -> Self {
        let ch = &p.channels[on];
        Voice { on, key: ch.step_key(), pitched: ch.pitched(), ring }
    }
}

/// Holds the note before each that slides into it, for a legato join.
fn hold_into_slides(all: &mut [figure::Slid]) {
    for k in 1..all.len() {
        if all[k].1 {
            let to = all[k].0.start + TICK * 4;
            let before = &mut all[k - 1].0;
            before.len = before.len.max(to - before.start);
        }
    }
}

/// The steps and notes of channel `from`'s part of `pat`, `whole` steps long, as they are given to channel `v`, and
/// the engine's ticks they repeat after; the slides that carry them apart.
fn given(p: &Project, pat: &Pattern, whole: u32, from: usize, v: Voice) -> ([Vec<figure::Slid>; 2], i64) {
    let Voice { on, key, pitched, ring } = v;
    let ch = &p.channels[on];
    let round = pat.loop_in(from, whole).max(1) * STEP;
    let len = i64::from(round) * TICK;
    let held = ring.filter(|_| ch.play.gate == 0).unwrap_or(STEPS);
    // The steps in front, so a note on the same place is the one sorted after.
    let steps = pat.steps[from].iter().zip(0..).filter(|(v, k)| **v > 0 && k * STEP < round).map(|(&vel, k)| {
        let h = pat.hit(from, k as usize);
        let (pan, fine, modulation, mod_y, chance) = (h.pan, h.fine, h.modulation, h.mod_y, h.chance);
        let n = Note { pan, fine, modulation, mod_y, chance, release: h.release, ..Note::new(0, 1, key, vel) };
        let at = i64::from(k) * STEPS + i64::from(h.shift) * TICK;
        (raised(studio::Note { start: at, len: held, ..engine(&n) }, i32::from(h.pitch), pitched), false)
    });
    let mut steps: Vec<figure::Slid> = steps.collect();
    // A step rings on over the next, but its arpeggio ends there.
    if ch.play.arp != Arp::Off {
        for k in 1..steps.len() {
            let to = steps[k].0.start - steps[k - 1].0.start;
            steps[k - 1].0.len = steps[k - 1].0.len.min(to.max(1));
        }
    }
    let written = pat.notes[from].iter().filter(|n| !n.mute && n.at < round).map(|n| (engine(n), n.slide));
    let mut all: Vec<figure::Slid> = steps.into_iter().chain(written).collect();
    // Slides are heard only through the notes they carry: nothing that is done to those is done to them but what
    // moves them in time or pitch.
    let mut slides: Vec<figure::Slid> = all.extract_if(.., |n| n.0.carry).collect();
    slides.sort_by_key(|n| (n.0.start, n.0.key));
    all.sort_by_key(|n| (n.0.start, n.0.key));
    if ch.play.glide {
        all.iter_mut().skip(1).for_each(|n| n.1 = true);
    }
    hold_into_slides(&mut all);
    ([all, slides], len)
}

/// What channel `c`'s chord and arpeggio make of its part of `pat`, as notes to keep in their place, those that are
/// muted and those that slide others as they were; a step sounds for `ring` where that is as long as its sample. The channel's gate is left to
/// shorten them as they play, and what an arpeggio runs on past the end of the pattern is left off.
pub fn worked_out(p: &Project, pat: &Pattern, c: usize, ring: Option<i64>) -> Vec<Note> {
    let ([given, _], round) = given(p, pat, pat.ticks() / STEP, c, Voice::new(p, c, ring));
    let play = &p.channels[c].play;
    // As long as they would be before the channel's gate, which stays on.
    let gate = if play.arp != Arp::Off && play.gate > 0 { i64::from(play.gate) } else { 100 };
    let figure = play.figure((p.root, p.scale), 0.0, p.channels[c].pitched());
    let ours = |t: i64| (t.max(0) as f64 / TICK as f64).round() as u32;
    let seven = |v: f32| (v * 127.0).round().clamp(0.0, 127.0) as u8;
    let note = |(n, slide): figure::Slid| Note {
        slide,
        chance: (n.chance * 100.0).round() as u8,
        pan: (n.pan * 64.0).round().clamp(-64.0, 63.0) as i8,
        fine: (n.bend * 100.0).round().clamp(-100.0, 100.0) as i8,
        modulation: seven(n.modulation),
        mod_y: seven(n.mod_y),
        colour: n.channel,
        release: (n.release * 128.0).round().min(127.0) as u8,
        ..Note::new(
            ours(n.start),
            ours(n.start + n.len).saturating_sub(ours(n.start)).max(1),
            n.key,
            seven(n.velocity).max(1),
        )
    };
    let made = figure.play(given).into_iter().filter(|n| n.0.start < round);
    let made = made.map(|(n, slide)| note((studio::Note { len: (n.len * 100 / gate).max(1), ..n }, slide)));
    let mut all: Vec<Note> = made.chain(pat.notes[c].iter().filter(|n| n.mute || n.carry).copied()).collect();
    all.sort_by_key(|n| (n.at, n.pitch));
    all
}

/// The step of channel `c`'s arpeggio pattern heard `at` steps into `pat` as it plays round.
pub fn arp_step(p: &Project, pat: &Pattern, c: usize, at: f32) -> Option<usize> {
    let ([given, _], round) = given(p, pat, pat.ticks() / STEP, c, Voice::new(p, c, None));
    let figure = p.channels[c].play.figure((p.root, p.scale), 0.0, p.channels[c].pitched());
    figure.step_at(given, (at * STEPS as f32) as i64 % round.max(1))
}

/// Channel `from`'s part of pattern `pat`, `whole` steps long, as channel `v` plays it, itself or one layered under
/// it, and the engine's ticks it repeats after.
pub fn notes(p: &Project, pat: &Pattern, whole: u32, from: usize, v: Voice) -> (Vec<studio::Note>, i64) {
    let Voice { on, pitched, .. } = v;
    let ([mut all, mut slides], len) = given(p, pat, whole, from, v);
    let ch = &p.channels[on];
    let play = &ch.play;
    // The song's swing comes after, on every note alike.
    let figure = play.figure((p.root, p.scale), 0.0, pitched);
    all = figure.play(all);
    if !slides.is_empty() {
        // A slide of a chord is one too, whole at once.
        let chord = figure::Chord { strum: 0, ..figure.chord };
        slides = Figure { chord, arp: figure::Arpeggio { order: Arp::Off, ..figure.arp }, ..figure }.play(slides);
    }
    // A chord is the written key's; only then do the channel's root and tracking move what it makes.
    if play.track != [0.0; 3] || play.root != 60 {
        all.iter_mut().chain(&mut slides).for_each(|n| n.0 = tracked(n.0, play, pitched));
    }
    if play.gate > 0 && play.arp == Arp::Off {
        all.iter_mut().for_each(|n| n.0.len = (n.0.len * i64::from(play.gate) / 100).max(1));
        // Cut shorter, a slide is still a slide.
        hold_into_slides(&mut all);
    }
    if play.echoes > 0 {
        let step = i64::from(play.echo_step.max(1)) * TICK;
        let first = all.clone();
        let own = slides.clone();
        for k in 1..=play.echoes {
            let fall = play.echo_fall.powi(i32::from(k));
            let by = i32::from(play.echo_pitch) * i32::from(k);
            all.extend(first.iter().filter(|(n, _)| n.velocity * fall > 0.01).filter_map(|&(n, _)| {
                if pitched && !(0..128).contains(&(i32::from(n.key) + by)) {
                    return None;
                }
                // Each echo is carried by its own slides' echo.
                let (start, group) = (n.start + step * i64::from(k), echoed(n.group, k));
                let n = studio::Note { start, group, velocity: n.velocity * fall, ..n };
                Some((raised(n, by, pitched), false))
            }));
            slides.extend(own.iter().map(|&(n, _)| {
                let (start, group) = (n.start + step * i64::from(k), echoed(n.group, k));
                (raised(studio::Note { start, group, ..n }, by, pitched), false)
            }));
        }
        all.sort_by_key(|n| (n.0.start, n.0.key));
    }
    if play.mono || play.cut > 0 {
        cut(p, (pat, whole), (from, on), len, &mut all);
    }
    if play.voices > 0 {
        limit(usize::from(play.voices), &mut all);
    }
    let amount = p.swing * play.swing;
    let grid = STEPS;
    let shift = i64::from(play.shift) * TICK;
    all.append(&mut slides);
    for (n, _) in &mut all {
        // Both ends swing, so a note cut by the next still meets it.
        let end = swing(n.start + n.len, grid, amount);
        n.start = swing(n.start, grid, amount);
        n.len = (end - n.start).max(1);
        n.start += shift;
    }
    // The song's pitch moves tunes; drums stay the drums they are.
    tune(ch, ch.pitch + if pitched { p.pitch } else { 0.0 }, pitched, &mut all);
    (all.into_iter().map(|n| n.0).collect(), len)
}

/// The group echo `k` of a note in `group` is carried in: apart from every colour's own.
fn echoed(group: u8, k: u8) -> u8 {
    group.saturating_add(k.saturating_mul(COLOURS.len() as u8))
}

/// A written note in the engine's units.
fn engine(n: &Note) -> studio::Note {
    studio::Note {
        chance: f32::from(n.chance) / 100.0,
        pan: f32::from(n.pan) / 64.0,
        bend: f32::from(n.fine) / 100.0,
        modulation: f32::from(n.modulation) / 127.0,
        mod_y: f32::from(n.mod_y) / 127.0,
        channel: n.colour,
        release: f32::from(n.release) / 128.0,
        carry: n.carry,
        group: n.colour,
        ..studio::Note::new(i64::from(n.at) * TICK, i64::from(n.len) * TICK, n.pitch, f32::from(n.vel) / 127.0)
    }
}

/// `n` with its velocity, pan and modulation moved by how far its key is from the channel's middle one, and its key
/// by the channel's root.
fn tracked(n: studio::Note, play: &Play, pitched: bool) -> studio::Note {
    let far = (f32::from(n.key) - f32::from(play.track_mid)) / 64.0;
    let [vel, pan, modulation] = play.track.map(|t| t * far);
    let n = studio::Note {
        velocity: (n.velocity + vel).clamp(0.01, 1.0),
        pan: (n.pan + pan).clamp(-1.0, 1.0),
        modulation: (n.modulation + modulation).clamp(0.0, 1.0),
        ..n
    };
    if pitched { raised(n, 60 - i32::from(play.root), true) } else { n }
}

/// Ends the oldest note sounding wherever one more than `most` would: `all` in order of their starts.
fn limit(most: usize, all: &mut [(studio::Note, bool)]) {
    let mut on: std::collections::VecDeque<usize> = std::collections::VecDeque::with_capacity(most + 1);
    for k in 0..all.len() {
        let start = all[k].0.start;
        on.retain(|&i| all[i].0.start + all[i].0.len > start);
        if on.len() >= most
            && let Some(old) = on.pop_front()
        {
            all[old].0.len = (start - all[old].0.start).max(1);
        }
        on.push_back(k);
    }
}

/// `n` moved by semitones: to another key where keys are pitches, else bent.
fn raised(n: studio::Note, by: i32, pitched: bool) -> studio::Note {
    match pitched {
        true => studio::Note { key: (i32::from(n.key) + by).clamp(0, 127) as u8, ..n },
        false => studio::Note { bend: n.bend + by as f32, ..n },
    }
}

/// Ends each note where the next one of the channel starts (one voice), or where any of its cut group does.
fn cut(p: &Project, (pat, whole): (&Pattern, u32), (from, on): (usize, usize), len: i64, all: &mut [figure::Slid]) {
    let group = p.channels[on].play.cut;
    let mut stops: Vec<i64> = all.iter().filter(|n| !n.1).map(|n| n.0.start).collect();
    for (c, _) in p.channels.iter().enumerate().filter(|(c, o)| group > 0 && *c != on && o.play.cut == group && !o.mute)
    {
        // On its own count another channel never falls in the same places twice; only one that keeps step cuts.
        if pat.loop_in(c, whole) != pat.loop_in(from, whole) {
            continue;
        }
        let steps = pat.steps[c].iter().zip(0..).filter(|(v, _)| **v > 0);
        stops.extend(steps.map(|(_, k)| i64::from(k) * STEPS + i64::from(pat.hit(c, k as usize).shift) * TICK));
        stops.extend(pat.notes[c].iter().filter(|n| !n.mute && !n.carry).map(|n| i64::from(n.at) * TICK));
    }
    stops.sort_unstable();
    for (n, _) in all.iter_mut() {
        // Round the end to the first of the next pass.
        let next = stops.get(stops.partition_point(|&s| s <= n.start)).copied();
        if let Some(stop) = next.or(stops.first().map(|s| s + len)).filter(|&s| s > n.start) {
            n.len = n.len.min(stop - n.start);
        }
    }
}

/// Channel `ch` moved by `pitch` semitones, put on its notes: whole semitones as other keys where keys are pitches, else as a bend.
fn tune(ch: &Channel, pitch: f32, pitched: bool, all: &mut [figure::Slid]) {
    if pitch == 0.0 || matches!(ch.sound, Sound::Drum(_)) {
        return;
    }
    let whole = if pitched { pitch.round() } else { 0.0 };
    for (n, _) in all {
        n.key = n.key.saturating_add_signed(whole as i8).min(127);
        n.bend += pitch - whole;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PPQ, Play, SCALES};
    use super::*;

    fn bass(notes: &[Note]) -> Project {
        let mut p = Project::default();
        p.patterns[0].notes[4] = notes.to_vec();
        p
    }

    fn notes(p: &Project, pat: &Pattern, from: usize, on: usize, ring: Option<i64>) -> (Vec<studio::Note>, i64) {
        super::notes(p, pat, pat.ticks() / STEP, from, Voice::new(p, on, ring))
    }

    /// Each note's start, length and key, times in Create's ticks.
    fn heard(p: &Project, c: usize) -> Vec<(i64, i64, u8)> {
        let (notes, _) = notes(p, &p.patterns[0], c, c, None);
        notes.iter().map(|n| (n.start / TICK, n.len / TICK, n.key)).collect()
    }

    #[test]
    fn a_channel_makes_a_chord_of_every_key_its_own_or_the_songs() {
        let mut p = bass(&[Note::new(0, 24, 60, 100), Note::new(24, 24, 62, 100), Note::new(48, 24, 71, 100)]);
        let keys = |p: &Project| heard(p, 4).iter().map(|n| n.2).collect::<Vec<u8>>();
        let chord = |name: &str| Play::CHORDS.iter().position(|c| c.0 == name).unwrap() as u8;
        p.channels[4].play.chord = chord("Minor 7");
        assert_eq!(heard(&p, 4)[..4], [(0, 24, 60), (0, 24, 63), (0, 24, 67), (0, 24, 70)]);
        assert_eq!(keys(&p).len(), 12);
        // In C major, C plays C major, D plays D minor and B what is left: B, D and F.
        (p.root, p.scale) = (0, SCALES.iter().position(|s| s.0 == "Major").unwrap());
        p.channels[4].play.chord = chord("In key");
        assert_eq!(keys(&p), [60, 64, 67, 62, 65, 69, 71, 74, 77]);
        p.channels[4].play.chord = chord("Sevenths in key");
        assert_eq!(keys(&p)[..4], [60, 64, 67, 71]);
        // A song in no scale takes the major one's chords.
        p.scale = SCALES.iter().position(|s| s.0 == "Chromatic").unwrap();
        assert_eq!(keys(&p)[..4], [60, 64, 67, 71]);
        p.scale = SCALES.iter().position(|s| s.0 == "Major").unwrap();
        // A key outside the scale takes the chord of the step below it, on itself.
        p.patterns[0].notes[4] = vec![Note::new(0, 24, 61, 100)];
        assert_eq!(keys(&p), [61, 65, 68, 72]);
        // The arpeggio takes the chord a note at a time, and a chord at the top of the keys loses what is over them.
        p.patterns[0].notes[4] = vec![Note::new(0, 96, 60, 100)];
        (p.channels[4].play.chord, p.channels[4].play.arp, p.channels[4].play.arp_step) = (chord("Major"), Arp::Up, 24);
        assert_eq!(heard(&p, 4), [(0, 24, 60), (24, 24, 64), (48, 24, 67), (72, 24, 60)]);
        p.patterns[0].notes[4] = vec![Note::new(0, 24, 125, 100)];
        p.channels[4].play.arp = Arp::Off;
        assert_eq!(keys(&p), [125]);
        // A drum is no chord.
        let alone = heard(&p, 0);
        p.channels[0].play.chord = chord("Major");
        assert_eq!(heard(&p, 0), alone);
    }

    #[test]
    fn a_chord_of_the_channels_own_is_laid_out_and_strummed_and_a_step_of_the_arpeggio_slides() {
        let mut p = bass(&[Note::new(0, 96, 60, 100)]);
        let play = &mut p.channels[4].play;
        (play.voicing.own, play.voicing.strum) = (1 | 1 << 5 | 1 << 14, 3);
        play.voicing.lay.bass = true;
        assert_eq!(heard(&p, 4), [(0, 96, 48), (3, 93, 60), (6, 90, 65), (9, 87, 74)]);
        // As an arpeggio: every other step is slid into, which makes the channel one voice that glides.
        let play = &mut p.channels[4].play;
        (play.voicing, play.arp, play.arp_step) = (Default::default(), Arp::Up, 24);
        (play.octaves, play.run.count, play.run.gate) = (2, 2, 50);
        play.run.steps[1].glide = true;
        assert!(play.slides());
        assert_eq!(heard(&p, 4), [(0, 28, 60), (24, 12, 72), (48, 28, 60), (72, 12, 72)]);
        p.channels[4].play.gate = 50;
        assert_eq!(heard(&p, 4)[1], (24, 6, 72), "the channel's gate shortens it further");
    }

    #[test]
    fn the_step_of_the_pattern_heard_is_known_as_the_pattern_plays_round() {
        let mut p = bass(&[Note::new(0, 192, 60, 100), Note::new(240, 96, 55, 80)]);
        let play = &mut p.channels[4].play;
        (play.arp, play.arp_step, play.run.count) = (Arp::Up, STEP, 3);
        let at = |p: &Project, step: f32| p.arp_step(0, 4, step);
        assert_eq!(
            [0.5, 1.2, 4.0, 9.0, 10.1, 11.9, 17.5].map(|s| at(&p, s)),
            [Some(0), Some(1), Some(1), None, Some(0), Some(1), Some(1)]
        );
        p.channels[4].play.arp = Arp::Off;
        assert_eq!(at(&p, 0.5), None);
    }

    #[test]
    fn what_an_arpeggio_plays_is_worked_out_as_notes_that_sound_the_same() {
        let muted = Note { mute: true, ..Note::new(48, 24, 90, 100) };
        let mut p = bass(&[Note { pan: -20, ..Note::new(0, 192, 60, 100) }, muted, Note::new(192, 96, 55, 80)]);
        p.channels[4].play.gate = 50;
        let play = &mut p.channels[4].play;
        super::super::figures::ARPS[7].put(play);
        super::super::figures::STAMPS[1].put(play);
        let before = notes(&p, &p.patterns[0], 4, 4, None).0;
        let out = worked_out(&p, &p.patterns[0], 4, None);
        assert!(out.contains(&muted));
        assert!(out.iter().any(|n| n.slide) && out[0].pan == -20);
        (p.channels[4].play, p.patterns[0].notes[4]) = (Play { gate: 50, ..Play::default() }, out);
        let after = notes(&p, &p.patterns[0], 4, 4, None).0;
        assert_eq!(after.len(), before.len());
        for (a, b) in after.iter().zip(&before) {
            assert_eq!((a.start, a.key), (b.start, b.key));
            assert!((a.len - b.len).abs() <= TICK && (a.velocity - b.velocity).abs() < 0.01, "{a:?} {b:?}");
        }
    }

    #[test]
    fn an_arpeggio_climbs_its_octaves_and_turns() {
        let mut p = bass(&[Note::new(0, 96, 60, 100), Note::new(0, 96, 64, 100), Note::new(96, 24, 50, 100)]);
        (p.channels[4].play.arp, p.channels[4].play.arp_step) = (Arp::Up, 24);
        assert_eq!(heard(&p, 4), [(0, 24, 60), (24, 24, 64), (48, 24, 60), (72, 24, 64), (96, 24, 50)]);
        (p.channels[4].play.arp, p.channels[4].play.octaves) = (Arp::UpDown, 2);
        let keys: Vec<u8> = heard(&p, 4).iter().map(|n| n.2).collect();
        assert_eq!(keys, [60, 64, 72, 76, 50]);
        p.channels[4].play.arp = Arp::Random;
        assert_eq!(heard(&p, 4), heard(&p, 4));
    }

    #[test]
    fn a_ringing_steps_arpeggio_ends_at_the_next_step() {
        let mut p = Project::default();
        p.patterns[0].steps[0] = vec![0; 16];
        (p.patterns[0].steps[0][0], p.patterns[0].steps[0][4]) = (100, 40);
        p.patterns[0].hit_mut(0, 4).pitch = 5;
        p.channels[0].play = Play { arp: Arp::Up, ..Play::default() };
        let (n, _) = notes(&p, &p.patterns[0], 0, 0, Some(8 * STEPS));
        assert_eq!(n.iter().map(|n| n.bend).collect::<Vec<_>>(), [[0.0; 4].as_slice(), &[5.0; 8]].concat());
        assert_eq!(worked_out(&p, &p.patterns[0], 0, Some(8 * STEPS)).len(), 12, "each as long as it rang");
    }

    #[test]
    fn echoes_fall_and_climb_and_the_gate_shortens() {
        let mut p = bass(&[Note::new(0, 24, 60, 127)]);
        let play = &mut p.channels[4].play;
        (play.echoes, play.echo_step, play.echo_fall, play.echo_pitch, play.gate) = (2, 36, 0.5, 12, 50);
        assert_eq!(heard(&p, 4), [(0, 12, 60), (36, 12, 72), (72, 12, 84)]);
        let v: Vec<f32> = notes(&p, &p.patterns[0], 4, 4, None).0.iter().map(|n| n.velocity).collect();
        assert_eq!(v, [1.0, 0.5, 0.25]);
    }

    #[test]
    fn one_voice_and_a_cut_group_end_a_note_at_the_next() {
        let mut p = bass(&[Note::new(0, 96, 60, 100), Note::new(48, 96, 64, 100)]);
        p.channels[4].play.mono = true;
        assert_eq!(heard(&p, 4), [(0, 48, 60), (48, 96, 64)]);
        p.channels[4].play.mono = false;
        // The hat on the third step, in the same group, is the first to come.
        (p.channels[4].play.cut, p.channels[2].play.cut) = (1, 1);
        assert_eq!(heard(&p, 4)[1], (48, 96, 64), "it starts on a hat, the next comes at step six");
        p.patterns[0].steps[2][1] = 90;
        assert_eq!(heard(&p, 4)[0], (0, 24, 60));
    }

    #[test]
    fn a_voice_too_many_ends_the_oldest() {
        let mut p = bass(&[Note::new(0, 96, 60, 100), Note::new(24, 96, 64, 100), Note::new(48, 96, 67, 100)]);
        p.channels[4].play.voices = 2;
        assert_eq!(heard(&p, 4), [(0, 48, 60), (24, 96, 64), (48, 96, 67)]);
        p.channels[4].play.voices = 1;
        assert_eq!(heard(&p, 4), [(0, 24, 60), (24, 24, 64), (48, 96, 67)]);
    }

    #[test]
    fn a_gliding_channel_joins_its_notes_and_its_synth_glides() {
        let mut p = bass(&[Note::new(0, 24, 60, 100), Note::new(48, 24, 64, 100)]);
        p.channels[4].play.glide = true;
        assert_eq!(heard(&p, 4)[0], (0, 52, 60), "held into the next");
        let glides = |p: &Project| {
            let b = super::super::render::to_studio(p, &p.clips, 0, &mut super::super::render::Decoded::default());
            let studio::TrackSource::Instrument(s) = &b.project.tracks[4].source else { panic!("a synth") };
            s.descs().iter().position(|d| d.name == "Glide").map(|i| s.value(i) > 0.0)
        };
        assert_eq!(glides(&p), Some(true));
        p.channels[4].play.glide = false;
        assert_eq!(glides(&p), Some(false));
    }

    #[test]
    fn a_root_moves_keys_and_a_high_key_tracks_its_note() {
        let mut p = bass(&[Note::new(0, 24, 76, 64)]);
        let play = &mut p.channels[4].play;
        (play.root, play.track) = (48, [-1.0, 1.0, 0.5]);
        let n = notes(&p, &p.patterns[0], 4, 4, None).0[0];
        assert_eq!((n.key, n.pan, n.modulation), (88, 0.25, 0.125));
        assert!((n.velocity - (64.0 / 127.0 - 0.25)).abs() < 1e-6);
        p.channels[0].play.root = 48;
        let kick = p.channels[0].step_key();
        assert_eq!(notes(&p, &p.patterns[0], 0, 0, None).0[0].key, kick, "a drum's key is the drum");
        p.patterns[0].hit_mut(0, 0).release = 127;
        assert!(notes(&p, &p.patterns[0], 0, 0, None).0[0].release > 0.9);
    }

    #[test]
    fn a_drum_pitched_by_step_echo_or_arpeggio_is_bent_and_stays_that_drum() {
        let mut p = Project::default();
        let key = p.channels[0].step_key();
        p.patterns[0].hit_mut(0, 4).pitch = 5;
        let play = &mut p.channels[0].play;
        (play.echoes, play.echo_step, play.echo_pitch) = (1, STEP, -2);
        let (n, _) = notes(&p, &p.patterns[0], 0, 0, None);
        assert!(n.iter().all(|n| n.key == key), "{n:?}");
        assert_eq!(n.iter().take(4).map(|n| n.bend).collect::<Vec<_>>(), [0.0, -2.0, 5.0, 3.0]);
        p.channels[0].play = Play { arp: Arp::Up, arp_step: STEP / 2, octaves: 2, ..Play::default() };
        let (n, _) = notes(&p, &p.patterns[0], 0, 0, None);
        assert_eq!((n[1].key, n[1].bend), (key, 12.0));
    }

    #[test]
    fn a_slide_goes_through_what_the_channel_does_and_cuts_nothing() {
        let slide = |at, len, key| Note { carry: true, ..Note::new(at, len, key, 100) };
        let mut p = bass(&[Note::new(0, 96, 60, 100), slide(24, 24, 67)]);
        let play = &mut p.channels[4].play;
        (play.mono, play.gate, play.echoes, play.echo_step, play.echo_pitch) = (true, 50, 1, 48, 12);
        p.channels[4].pitch = 2.0;
        let got = |p: &Project| -> Vec<(i64, i64, u8, bool, u8)> {
            let (notes, _) = notes(p, &p.patterns[0], 4, 4, None);
            notes.iter().map(|n| (n.start / TICK, n.len / TICK, n.key, n.carry, n.group)).collect()
        };
        let own = COLOURS.len() as u8;
        assert_eq!(
            got(&p),
            [(0, 48, 62, false, 0), (48, 48, 74, false, own), (24, 24, 69, true, 0), (72, 24, 81, true, own)],
            "gated, echoed and tuned; the slide keeps its length and no voice is cut by it"
        );
        // In a chord the slide is one too.
        p.channels[4].pitch = 0.0;
        p.channels[4].play =
            Play { chord: Play::CHORDS.iter().position(|c| c.0 == "Major").unwrap() as u8, ..Play::default() };
        let keys = |on: bool| got(&p).iter().filter(|n| n.3 == on).map(|n| n.2).collect::<Vec<_>>();
        assert_eq!((keys(false), keys(true)), (vec![60, 64, 67], vec![67, 71, 74]));
    }

    #[test]
    fn a_whole_sample_rings_until_its_next_step_and_swing_moves_both_ends() {
        let mut p = Project::default();
        p.patterns[0].steps[0] = vec![0; 16];
        p.patterns[0].steps[0][0] = 100;
        p.patterns[0].steps[0][1] = 100;
        p.channels[0].play.mono = true;
        p.swing = 1.0;
        let (n, _) = notes(&p, &p.patterns[0], 0, 0, Some(10 * STEPS));
        assert_eq!((n[0].len, n[1].start), (STEPS * 3 / 2, STEPS * 3 / 2), "swung late, and the first held up to it");
        p.channels[0].play.gate = 50;
        assert_eq!(notes(&p, &p.patterns[0], 0, 0, Some(10 * STEPS)).0[0].len, STEPS / 2);
    }

    #[test]
    fn a_shorter_loop_leaves_out_the_steps_past_it() {
        let mut p = Project::default();
        p.patterns[0].loops[0] = 6;
        let (n, len) = notes(&p, &p.patterns[0], 0, 0, None);
        assert_eq!((n.len(), len), (2, 6 * STEPS));
        assert_eq!(p.patterns[0].loop_of(1), 16);
    }

    #[test]
    fn pitch_moves_keys_and_bends_the_rest_and_early_steps_start_before() {
        let mut p = bass(&[Note::new(0, PPQ, 60, 100)]);
        p.channels[4].pitch = -1.75;
        let n = notes(&p, &p.patterns[0], 4, 4, None).0[0];
        assert_eq!((n.key, n.bend), (58, 0.25));
        // The song's own pitch moves it too, and no drum.
        let drum = notes(&p, &p.patterns[0], 0, 0, None).0[0];
        p.pitch = -2.25;
        let n = notes(&p, &p.patterns[0], 4, 4, None).0[0];
        assert_eq!((n.key, n.bend), (56, 0.0));
        assert_eq!(notes(&p, &p.patterns[0], 0, 0, None).0[0], drum);
        p.patterns[0].hit_mut(0, 0).shift = -3;
        assert_eq!(notes(&p, &p.patterns[0], 0, 0, None).0[0].start, -3 * TICK);
    }
}
