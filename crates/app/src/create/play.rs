//! A channel's part of a pattern as the engine plays it: its steps and notes, then what the channel does with them:
//! chords, arpeggio, gate, echoes, one voice, cutting and being cut by its group, swing and shift.

use djsugar_studio as studio;
use studio::arp::Riff;
use studio::instrument::Kind as Inst;
use studio::tempo::swing;

use super::rack::{Arp, Channel, Hit, Note, Pattern, Play, Sound};
use super::render::TICK;
use super::{NOTE_COLOURS, Project, STEP};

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

/// Channel `from`'s part of pattern `pat`, `whole` steps long, as channel `v` plays it, itself or one layered under
/// it, and the engine's ticks it repeats after.
pub fn notes(p: &Project, pat: &Pattern, whole: u32, from: usize, v: Voice) -> (Vec<studio::Note>, i64) {
    let Voice { on, key, pitched, ring } = v;
    let ch = &p.channels[on];
    let round = pat.loop_in(from, whole).max(1) * STEP;
    let len = i64::from(round) * TICK;
    let held = ring.filter(|_| ch.play.gate == 0).unwrap_or(STEPS);
    // The steps in front, so a note on the same place is the one sorted after.
    let steps = pat.steps[from].iter().zip(0..).filter(|(v, k)| **v > 0 && k * STEP < round).map(|(&vel, k)| {
        let h = pat.hit(from, k as usize);
        let Hit { pan, fine, modulation, mod_y, chance, release, .. } = h;
        let n = Note { pan, fine, modulation, mod_y, chance, release, ..Note::new(0, 1, key, vel) };
        let at = i64::from(k) * STEPS + i64::from(h.shift) * TICK;
        (raised(studio::Note { start: at, len: held, ..engine(&n) }, i32::from(h.pitch), pitched), false)
    });
    let written = pat.notes[from].iter().filter(|n| !n.mute && n.at < round).map(|n| (engine(n), n.slide));
    let (lo, hi) = ch.play.keys;
    // A slide goes where it likes: it is the note it carries that is in the channel's range or not.
    let mine = |n: &studio::Note| n.carry || (lo..=hi).contains(&n.key);
    let mut all: Vec<(studio::Note, bool)> = steps.chain(written).filter(|(n, _)| mine(n)).collect();
    // Slides are heard only through the notes they carry: nothing that is done to those is done to them but what
    // moves them in time or pitch.
    let mut slides: Vec<(studio::Note, bool)> = all.extract_if(.., |n| n.0.carry).collect();
    all.sort_by_key(|n| (n.0.start, n.0.key));
    if from != on {
        layered(&p.channels[from], on, &mut all);
    }
    // A slide holds the note before into this one, for a legato join.
    for k in 1..all.len() {
        if all[k].1 {
            let to = all[k].0.start + TICK * 4;
            let before = &mut all[k - 1].0;
            before.len = before.len.max(to - before.start);
        }
    }
    let play = &ch.play;
    if play.chord > 0 && pitched {
        for of in [&mut all, &mut slides] {
            let keys = std::mem::take(of);
            for (n, slide) in keys {
                let over = play.chord_over(n.key, p.root, p.scale);
                let tones = over.into_iter().map(|by| i32::from(n.key) + by).filter(|key| (0..128).contains(key));
                of.extend(tones.map(|key| (studio::Note { key: key as u8, ..n }, slide)));
            }
            of.sort_by_key(|n| (n.0.start, n.0.key));
        }
    }
    if play.arp != Arp::Off {
        all = arpeggio(&all, play, pitched);
    }
    if play.gate > 0 {
        all.iter_mut().for_each(|n| n.0.len = (n.0.len * i64::from(play.gate) / 100).max(1));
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
    let (keys, bend) = moved(p, on, pitched);
    for (n, _) in &mut all {
        n.key = n.key.saturating_add_signed(keys).min(127);
        n.bend += bend;
    }
    (all.into_iter().map(|n| n.0).collect(), len)
}

/// The group echo `k` of a note in `group` is carried in: apart from every colour's own.
fn echoed(group: u8, k: u8) -> u8 {
    group.saturating_add(k.saturating_mul(NOTE_COLOURS.len() as u8))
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

/// `n` moved by semitones: to another key where keys are pitches, else bent.
fn raised(n: studio::Note, by: i32, pitched: bool) -> studio::Note {
    match pitched {
        true => studio::Note { key: (i32::from(n.key) + by).clamp(0, 127) as u8, ..n },
        false => studio::Note { bend: n.bend + by as f32, ..n },
    }
}

/// What the engine makes of keys played live on `ch`, as [`notes`] does of a pattern's.
pub fn riff(ch: &Channel) -> Option<Riff> {
    let play = &ch.play;
    (play.arp != Arp::Off || play.echoes > 0).then(|| Riff {
        arp: play.arp,
        step: i64::from(play.arp_step.max(1)) * TICK,
        gate: f32::from(play.arp_gate) / 100.0,
        repeat: play.arp_repeat,
        octaves: play.octaves,
        slide: play.arp_slide,
        echoes: play.echoes,
        echo_step: i64::from(play.echo_step.max(1)) * TICK,
        echo_fall: play.echo_fall,
        echo_pitch: play.echo_pitch,
        pitched: ch.pitched(),
    })
}

/// What of `over`'s notes channel `on`, one of those layered under it, plays. Notes struck together stay together.
fn layered(over: &Channel, on: usize, all: &mut Vec<(studio::Note, bool)>) {
    let Some(i) = over.layers.iter().position(|&l| l == on) else { return };
    let (mut turn, mut last) = (0, None);
    all.retain_mut(|(n, _)| {
        if last.replace(n.start).is_some_and(|l| l != n.start) {
            turn += 1;
        }
        let luck = shuffled(n.start as u64, 0);
        let share = over.play.layering.share((i, over.layers.len()), n.velocity, turn, luck);
        n.velocity *= share;
        share > 0.0
    });
}

/// Notes that start together taken one at a time in `play`'s order, a step each, for as long as they were held.
fn arpeggio(all: &[(studio::Note, bool)], play: &Play, pitched: bool) -> Vec<(studio::Note, bool)> {
    let (order, octaves) = (play.arp, play.octaves.max(1));
    let step = i64::from(play.arp_step.max(1)) * TICK;
    let mut out = Vec::new();
    for chord in all.chunk_by(|a, b| a.0.start == b.0.start) {
        let up = (0..i32::from(octaves)).flat_map(|o| chord.iter().map(move |n| (o * 12, n.0)));
        let fits = |&(by, n): &(i32, studio::Note)| !pitched || i32::from(n.key) + by < 128;
        let notes: Vec<studio::Note> = up.filter(fits).map(|(by, n)| raised(n, by, pitched)).collect();
        let start = chord[0].0.start;
        let end = chord.iter().map(|n| n.0.start + n.0.len).max().unwrap_or(start);
        // The next chord takes over.
        let next = all.iter().map(|n| n.0.start).find(|&s| s > start).unwrap_or(i64::MAX);
        let end = end.min(next);
        for (k, at) in (start..end).step_by(step as usize).enumerate() {
            let k = k / usize::from(play.arp_repeat.max(1));
            let held = (step.min(end - at) * i64::from(play.arp_gate) / 100).max(1);
            // One that glides on is held a little into the next.
            let slides = play.arp_slide && k > 0;
            let len = if play.arp_slide && at + step < end { held.max(step + TICK * 4) } else { held };
            let play = |n: studio::Note| (studio::Note { start: at, len, ..n }, slides);
            match order {
                Arp::Together => {
                    let one = chord.len().min(notes.len());
                    out.extend(
                        notes
                            .chunks(one.max(1))
                            .cycle()
                            .nth(k % usize::from(octaves))
                            .into_iter()
                            .flatten()
                            .copied()
                            .map(play),
                    );
                }
                Arp::Random => out.push(play(notes[shuffled(start as u64, k as u64) as usize % notes.len()])),
                _ => out.push(play(notes[order.at(notes.len(), k)])),
            }
        }
    }
    out
}

/// The same scattered number each time for a place in a run.
pub fn shuffled(a: u64, b: u64) -> u64 {
    let z = (a.wrapping_mul(31).wrapping_add(b).wrapping_add(1)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let z = (z ^ (z >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    (z ^ (z >> 32)) >> 8
}

/// Ends each note where the next one of the channel starts (one voice), or where any of its cut group does.
fn cut(
    p: &Project,
    (pat, whole): (&Pattern, u32),
    (from, on): (usize, usize),
    len: i64,
    all: &mut [(studio::Note, bool)],
) {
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

/// How far channel `on`'s own pitch and root key, and the song's pitch, move what it plays: in keys where those are
/// pitches, and the rest, or all, as a bend.
pub fn moved(p: &Project, on: usize, pitched: bool) -> (i8, f32) {
    let ch = &p.channels[on];
    if matches!(ch.sound, Sound::Drum(_)) {
        return (0, 0.0);
    }
    let root = 60.0 - f32::from(ch.play.root);
    let by = ch.pitch + root + if pitched { p.pitch } else { 0.0 };
    let whole = if pitched { by.round() } else { 0.0 };
    (whole as i8, by - whole)
}

#[cfg(test)]
mod tests {
    use super::super::{Layering, PPQ, Play, SCALES};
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
    fn a_slide_out_of_a_channels_range_still_carries_a_note_in_it() {
        let slide = Note { carry: true, ..Note::new(24, 24, 72, 100) };
        let mut p = bass(&[Note::new(0, 96, 60, 100), slide, Note::new(0, 24, 72, 100)]);
        p.channels[4].play.keys = (48, 64);
        let (n, _) = notes(&p, &p.patterns[0], 4, 4, None);
        let mut got: Vec<(u8, bool)> = n.iter().map(|n| (n.key, n.carry)).collect();
        got.sort_unstable();
        assert_eq!(got, [(60, false), (72, true)], "the high note is another channel's, the slide to it is not");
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
    fn an_arpeggio_repeats_holds_and_glides() {
        let mut p = bass(&[Note::new(0, 96, 60, 100), Note::new(0, 96, 64, 100)]);
        assert_eq!(riff(&p.channels[4]), None, "keys play as they are");
        let play = &mut p.channels[4].play;
        (play.arp, play.arp_step, play.arp_repeat, play.arp_gate) = (Arp::Up, 24, 2, 50);
        assert_eq!(heard(&p, 4), [(0, 12, 60), (24, 12, 60), (48, 12, 64), (72, 12, 64)]);
        let live = riff(&p.channels[4]).expect("keys played live go the same way");
        assert_eq!((live.arp, live.step, live.repeat, live.gate), (Arp::Up, 24 * TICK, 2, 0.5));
        let play = &mut p.channels[4].play;
        (play.arp, play.arp_repeat, play.octaves, play.arp_gate) = (Arp::Together, 1, 2, 100);
        assert_eq!(heard(&p, 4)[..4], [(0, 24, 60), (0, 24, 64), (24, 24, 72), (24, 24, 76)]);
        // One that glides is held into the next, all but the last.
        let play = &mut p.channels[4].play;
        (play.arp, play.octaves, play.arp_slide) = (Arp::Up, 1, true);
        assert_eq!(heard(&p, 4), [(0, 28, 60), (24, 28, 64), (48, 28, 60), (72, 24, 64)]);
    }

    #[test]
    fn a_root_moves_the_keys_a_range_picks_them_and_layers_share_them() {
        let at = |k: u32| k * 24;
        let mut p = bass(&[Note::new(0, 24, 48, 20), Note::new(at(1), 24, 60, 120), Note::new(at(2), 24, 72, 120)]);
        (p.channels[4].play.root, p.channels[4].play.keys) = (48, (50, 72));
        assert_eq!(heard(&p, 4), [(24, 24, 72), (48, 24, 84)], "the lowest is left out, the rest an octave up");
        p.channels[4].play = Play::default();
        // Two more layered under it: what channel 4 plays, as each of them does.
        for c in 0..2 {
            p.set_sound(c, Sound::Preset(0));
        }
        p.channels[4].layers = vec![0, 1];
        let under = |p: &Project, on: usize| {
            let all = notes(p, &p.patterns[0], 4, on, None).0;
            all.iter().map(|n| n.start / TICK / 24).collect::<Vec<_>>()
        };
        assert_eq!((under(&p, 0), under(&p, 1)), (vec![0, 1, 2], vec![0, 1, 2]));
        p.channels[4].play.layering = Layering::Turns;
        assert_eq!((under(&p, 0), under(&p, 1)), (vec![0, 2], vec![1]));
        p.channels[4].play.layering = Layering::Random;
        let (a, b) = (under(&p, 0), under(&p, 1));
        assert_eq!((a.len() + b.len(), under(&p, 0)), (3, a), "each on one of them, the same every time");
        p.channels[4].play.layering = Layering::Touch;
        let loud = |on: usize| notes(&p, &p.patterns[0], 4, on, None).0.iter().map(|n| n.velocity).collect::<Vec<_>>();
        assert!(loud(0)[0] > loud(1)[0] && loud(0)[1] < loud(1)[1], "{:?} {:?}", loud(0), loud(1));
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
        let own = NOTE_COLOURS.len() as u8;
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
