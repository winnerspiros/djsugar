//! What Create does with the note heard in a sound: a sample put in tune across the keys, a hummed or played
//! tune written out as notes, and a recording of several notes made a multi-sample.

use std::fmt::Write;

use djsugar_studio::Sample;
use djsugar_studio::pitch::{self, Sung};

use super::{NAMES, Note, PPQ, STEP};

/// The Root key and the Tune (semitones) that make a sample heard on `key` play every key in tune.
pub fn tuning(key: f32) -> (f32, f32) {
    let root = key.round().clamp(0.0, 127.0);
    (root, root - key)
}

/// A heard key's name and how far off it is in cents: "A2", "F#4 +18".
pub fn name(key: f32) -> String {
    let near = key.round().clamp(0.0, 127.0);
    let cents = ((key - near) * 100.0).round() as i32;
    let note = format!("{}{}", NAMES[near as usize % 12], near as i32 / 12 - 1);
    if cents == 0 { note } else { format!("{note} {cents:+}") }
}

/// The notes of a tune heard in a sound at `rate`, as a song at `bpm` plays them: those that start within `span`
/// (frames) for as long as they last in it, the first at the very start, each on the nearest step and at least a
/// step long, none over the next.
pub fn notes(sung: &[Sung], rate: f32, bpm: f64, span: (usize, usize)) -> Vec<Note> {
    let step = |frame: usize| {
        let ticks = frame as f64 / f64::from(rate.max(1.0)) * bpm / 60.0 * f64::from(PPQ);
        (ticks / f64::from(STEP)).round() as u32
    };
    let mut kept = sung.iter().filter(|n| (span.0..span.1).contains(&n.from)).peekable();
    let Some(first) = kept.peek().map(|n| step(n.from)) else { return Vec::new() };
    let mut out: Vec<Note> = Vec::new();
    for n in kept {
        let mut at = step(n.from).saturating_sub(first) * STEP;
        if let Some(last) = out.last_mut() {
            at = at.max(last.at + STEP);
            last.len = last.len.min(at - last.at);
        }
        let len = step(n.to.min(span.1)).saturating_sub(step(n.from)).max(1) * STEP;
        out.push(Note::new(at, len, n.key, (40.0 + 87.0 * n.level.clamp(0.0, 1.0)).round() as u8));
    }
    out
}

/// A note found in a recording: its frames and the key it is heard on, cents after the point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub from: usize,
    pub to: usize,
    pub key: f32,
    /// The frames of it that go round while its key is held, when it is steady enough to.
    pub hold: Option<(usize, usize)>,
}

/// Seconds before a note sounds that its attack may begin: a breath, a pick, a hammer.
const ATTACK: f32 = 0.05;

/// The notes of the tune `sung` in `s`, each from the hit of `hits` (frames) just before it when there is one, so
/// its attack is kept, and with the key heard over the whole of it.
pub fn found(s: &Sample, sung: &[Sung], hits: &[usize]) -> Vec<Found> {
    let reach = (s.rate * ATTACK) as usize;
    let mut ended = 0;
    let each = sung.iter().map(|n| {
        let near = |h: &&usize| (n.from.saturating_sub(reach).max(ended)..=n.from).contains(*h);
        let from = hits.iter().rfind(near).copied().unwrap_or(n.from);
        ended = n.to;
        let key = pitch::note(s, n.from, n.to).unwrap_or(f32::from(n.key));
        Found { from, to: n.to, key, hold: hold(s, n.from, n.to, key) }
    });
    each.collect()
}

/// Milliseconds one turn of a held note fades into the next.
pub const FADE: f32 = 10.0;

/// Seconds a held part lasts at least, and how much alike its ends have to be, 1 being the same.
const ROUND: f32 = 0.1;
const ALIKE: f32 = 0.9;
/// Seconds the search for the first end goes back at most: a longer turn is no better heard.
const SEARCH: f32 = 4.0;
/// How much louder one part of a held note may be than another: a note that falls away more is struck, not held.
const STEADY: f32 = 1.4;

/// The frames of the note on `key` between `from` and `to` that can go round without its being heard: from a
/// place in its steady part to the later one whose wave is most like it. None when it does not hold steady.
fn hold(s: &Sample, from: usize, to: usize, key: f32) -> Option<(usize, usize)> {
    let period = s.rate / (440.0 * ((key - 69.0) / 12.0).exp2());
    let near = (2.0 * period).max(0.01 * s.rate) as usize;
    let least = (4.0 * period).max(ROUND * s.rate) as usize;
    let x: Vec<f32> = s.left.get(from..to)?.iter().zip(s.right.get(from..to)?).map(|(l, r)| l + r).collect();
    // Past its attack, and short of where it ends.
    let first = (x.len() * 3 / 10).max(near);
    let end = x.len().checked_sub((x.len() / 8).max(near))?;
    let last = end.checked_sub(least).filter(|last| *last > first)?;
    let power = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32;
    let parts = x[first..end].chunks_exact((end - first) / 4).map(power);
    let (low, high) = parts.fold((f32::MAX, 0.0f32), |(a, b), p| (a.min(p), b.max(p)));
    if low <= 0.0 || high > low * STEADY * STEADY {
        return None;
    }
    // Every fourth frame tells enough of a wave to find its place.
    let round = |at: usize| x[at - near..at + near].iter().step_by(4);
    let own = round(end).map(|v| v * v).sum::<f32>();
    let score = |at: usize| {
        let (mut both, mut its) = (0.0f32, 0.0f32);
        for (a, b) in round(at).zip(round(end)) {
            both += a * b;
            its += a * a;
        }
        let like = both / (own * its).sqrt().max(1e-12);
        // Of two as good the longer: its turns are heard less.
        (like, like + 0.02 * (end - at) as f32 / (end - first) as f32)
    };
    let first_tried = last.saturating_sub((SEARCH * s.rate) as usize).max(first);
    let best = (first_tried..=last).map(|at| (score(at), at)).max_by(|a, b| a.0.1.total_cmp(&b.0.1))?;
    (best.0.0 >= ALIKE).then_some((from + best.1, from + end))
}

/// How many keys `found` has a note of its own for.
pub fn keys(found: &[Found]) -> usize {
    let mut keys: Vec<i32> = found.iter().map(|f| f.key.round() as i32).collect();
    keys.sort_unstable();
    keys.dedup();
    keys.len()
}

/// Whether an SFZ map can name `file`: an equals sign, say, would be read as another word.
pub fn can_name(file: &str) -> bool {
    let text = format!("<group> sample={file}\n<region> key=60\n");
    djsugar_studio::instrument::multi::from_sfz(&text, &|_| None).files == [file]
}

/// A recording of several notes as a multi-sample, in SFZ's words: each note heard, the longest take of it, plays in
/// tune on its own key and those halfway to the next, for as long as a key is held where it is steady. None with fewer
/// than two notes apart.
pub fn keys_sfz(file: &str, found: &[Found]) -> Option<String> {
    let mut best: Vec<(u8, Found)> = Vec::new();
    for f in found.iter().filter(|f| f.to > f.from) {
        let key = f.key.round().clamp(0.0, 127.0) as u8;
        match best.iter_mut().find(|b| b.0 == key) {
            Some(b) if b.1.to - b.1.from >= f.to - f.from => {}
            Some(b) => b.1 = *f,
            None => best.push((key, *f)),
        }
    }
    best.sort_unstable_by_key(|b| b.0);
    if best.len() < 2 {
        return None;
    }
    let mut text = format!(
        "// Made by DJ Sugar from the notes heard in one recording.\n<group> sample={file} ampeg_release=0.1\n"
    );
    for (i, (key, f)) in best.iter().enumerate() {
        let low = if i == 0 { 0 } else { (best[i - 1].0 + key) / 2 + 1 };
        let high = best.get(i + 1).map_or(127, |next| (key + next.0) / 2);
        let cents = ((f32::from(*key) - f.key) * 100.0).round();
        let (from, last) = (f.from, f.to - 1);
        let _ = write!(
            text,
            "<region> lokey={low} hikey={high} pitch_keycenter={key} tune={cents} offset={from} end={last}"
        );
        if let Some((a, b)) = f.hold {
            let _ = write!(text, " loop_mode=loop_sustain loop_start={a} loop_end={}", b - 1);
        }
        text.push('\n');
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_studio::instrument::multi::from_sfz;
    use djsugar_studio::instrument::region::Looping;
    use djsugar_studio::instrument::sampler::knob;
    use djsugar_studio::instrument::{Instrument, Sampler};

    fn sung(from: usize, to: usize, key: u8, level: f32) -> Sung {
        Sung { from, to, key, level }
    }

    #[test]
    fn a_sample_heard_flat_of_a_key_is_rooted_there_and_tuned_up() {
        assert_eq!(tuning(33.0), (33.0, 0.0));
        let (root, tune) = tuning(59.75);
        assert_eq!(root, 60.0);
        assert!((tune - 0.25).abs() < 1e-5);
        let (root, tune) = tuning(45.4);
        assert!(root == 45.0 && (tune + 0.4).abs() < 1e-5);
        assert_eq!([name(33.0), name(59.75), name(66.18), name(0.0)], ["A1", "C4 -25", "F#4 +18", "C-1"]);
    }

    #[test]
    fn a_tune_lands_on_the_steps_from_the_start_of_the_pattern() {
        // At 120 BPM and 48 kHz a step is 6000 frames.
        let heard = [
            sung(13_000, 24_500, 60, 1.0),
            sung(24_600, 30_100, 62, 0.5),
            sung(30_200, 31_000, 64, 0.2),
            sung(31_100, 60_000, 65, 0.0),
        ];
        let got = notes(&heard, 48_000.0, 120.0, (0, usize::MAX));
        let places: Vec<(u32, u32, u8)> = got.iter().map(|n| (n.at / STEP, n.len / STEP, n.pitch)).collect();
        assert_eq!(places, [(0, 2, 60), (2, 1, 62), (3, 1, 64), (4, 5, 65)], "two in one step part ways");
        assert_eq!(got.iter().map(|n| n.vel).collect::<Vec<_>>(), [127, 84, 57, 40]);
        // Twice as fast a song takes twice the steps.
        assert_eq!(notes(&heard, 48_000.0, 240.0, (0, usize::MAX))[1].at, 4 * STEP);
    }

    #[test]
    fn notes_heard_in_one_recording_share_the_keys_between_them_and_read_back_as_written() {
        let f = |from, to, key| Found { from, to, key, hold: (from == 31_000).then_some((40_000, 45_000)) };
        // C3 twice (the longer take wins), E3 a fifth of a semitone flat, A3.
        let heard = [f(100, 9000, 48.0), f(10_000, 30_000, 48.04), f(31_000, 50_000, 51.8), f(51_000, 70_000, 57.0)];
        assert_eq!(keys(&heard), 3);
        let text = keys_sfz("/my sounds/take 1.wav", &heard).unwrap();
        let m = from_sfz(&text, &|_| None);
        assert_eq!(m.files, ["/my sounds/take 1.wav"]);
        let got: Vec<_> = m.regions.iter().map(|r| (r.keys, r.root, r.from, r.to)).collect();
        assert_eq!(
            got,
            [
                ((0, 50), Some(48), 10_000, Some(30_000)),
                ((51, 54), Some(52), 31_000, Some(50_000)),
                ((55, 127), Some(57), 51_000, Some(70_000)),
            ]
        );
        let held: Vec<_> = m.regions.iter().map(|r| (r.looping, r.loop_frames)).collect();
        assert_eq!(held, [(None, None), (Some(Looping::Held), Some((40_000, 45_000))), (None, None)]);
        let tunes: Vec<f32> = m.regions.iter().map(|r| r.tune).collect();
        assert!((tunes[0] + 0.04).abs() < 1e-3 && (tunes[1] - 0.2).abs() < 1e-3 && tunes[2] == 0.0, "{tunes:?}");
        assert_eq!(keys_sfz("x.wav", &heard[..2]), None, "one note is a sample, not a map");
        assert_eq!(keys_sfz("x.wav", &[]), None);
        assert!(can_name("/my sounds/Ünder $1 (take 1).wav") && can_name("C:/x.wav"));
        assert!(["/a=b.wav", "/a <b>.wav", "/a\\b.wav", "/a//b.wav", "/a\nb.wav"].iter().all(|n| !can_name(n)));
    }

    #[test]
    fn a_found_note_starts_at_its_attack_and_has_the_key_heard_in_it() {
        let rate = 48_000.0;
        let tone = |key: f32, n: usize| {
            let hz = 440.0 * 2f32.powf((key - 69.0) / 12.0);
            (0..n).map(move |i| 0.4 * (std::f32::consts::TAU * hz * i as f32 / rate).sin())
        };
        let mut sound = vec![0.0; 4800];
        sound.extend(tone(57.3, 24_000));
        sound.extend(vec![0.0; 4800]);
        sound.extend(tone(64.0, 24_000));
        let s = Sample::mono(rate, sound);
        let sung = pitch::tune(&s);
        assert_eq!(sung.iter().map(|n| n.key).collect::<Vec<_>>(), [57, 64]);
        assert!(sung[0].from.abs_diff(4800) < 100 && sung[1].from.abs_diff(33_600) < 100, "{sung:?}");
        // A hit long before a note or after its start is not its attack; one just before it is.
        let got = found(&s, &sung, &[0, 4000, 4700, 33_000, 34_000]);
        assert_eq!(got.iter().map(|f| f.from).collect::<Vec<_>>(), [4700, 33_000]);
        assert!((got[0].key - 57.3).abs() < 0.05 && (got[1].key - 64.0).abs() < 0.05, "{got:?}");
        assert_eq!(found(&s, &sung, &[])[1].from, sung[1].from, "no hit: where it is clear");
        assert_eq!(keys(&got), 2);
    }

    #[test]
    fn a_recording_on_disk_is_heard_mapped_and_loaded_as_a_multi_sample() {
        let dir = std::env::temp_dir().join(format!("create-ear-{}", std::process::id()));
        let maps = dir.join("maps");
        std::fs::create_dir_all(&maps).unwrap();
        let rate = 48_000u32;
        // Three plucked notes with silence between: A2, a little flat E3, C4.
        let mut mono: Vec<f32> = vec![0.0; 2400];
        for key in [45.0f32, 51.85, 60.0] {
            let hz = 440.0 * 2f32.powf((key - 69.0) / 12.0);
            mono.extend((0..28_800).map(|i| {
                let t = i as f32 / rate as f32;
                0.5 * (-3.0 * t).exp()
                    * ((std::f32::consts::TAU * hz * t).sin() + 0.4 * (2.0 * std::f32::consts::TAU * hz * t).sin())
            }));
            mono.extend(std::iter::repeat_n(0.0, 4800));
        }
        let flat: Vec<f32> = mono.iter().flat_map(|x| [*x, *x]).collect();
        let take = dir.join("my take 1.wav");
        std::fs::write(&take, crate::sounds::wav(2, rate, &flat)).unwrap();

        let s = super::super::pads::read(&take).unwrap();
        let hits = djsugar_studio::onsets::Onsets::find(&s).at(0.6);
        assert_eq!(hits.len(), 3, "{hits:?}");
        let notes = found(&s, &pitch::tune(&s), &hits);
        let heard: Vec<f32> = notes.iter().map(|n| n.key).collect();
        assert_eq!(heard.len(), 3, "{heard:?}");
        assert!(heard.iter().zip([45.0, 51.85, 60.0]).all(|(a, b)| (a - b).abs() < 0.05), "{heard:?}");
        for (n, at) in notes.iter().zip([2400usize, 36_000, 69_600]) {
            assert!(n.from.abs_diff(at) < 480 && n.to > at + 14_400 && n.to <= at + 31_000, "{n:?} from {at}");
        }

        let map = maps.join("keys.sfz");
        std::fs::write(&map, keys_sfz(&take.to_string_lossy(), &notes).unwrap()).unwrap();
        let loaded = super::super::pads::load(&map, 0).expect("the map plays");
        assert_eq!(
            (loaded.sounds.len(), loaded.sounds[0].len()),
            (1, s.len()),
            "the one file, found by its whole path"
        );
        let zones: Vec<_> = loaded.regions.iter().map(|r| (r.keys, r.root)).collect();
        assert_eq!(zones, [((0, 48), Some(45)), ((49, 56), Some(52)), ((57, 127), Some(60))]);
        assert!((loaded.regions[1].tune - 0.15).abs() < 0.05, "the flat one is tuned up: {}", loaded.regions[1].tune);
        assert!(loaded.regions.iter().all(|r| r.to.is_some_and(|to| to > r.from && to <= s.len())));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_steady_note_goes_round_while_its_key_is_held_and_a_struck_one_rings_out() {
        let rate = 48_000.0;
        // A voice with some wobble, and a string that falls away.
        let tone = |key: f32, falls: f32, n: usize| {
            let hz = 440.0 * 2f32.powf((key - 69.0) / 12.0);
            let wave = move |i: usize| {
                let t = i as f32 / rate;
                let at = std::f32::consts::TAU * (hz * t + 0.05 * (31.0 * t).sin());
                let rise = (t / 0.03).min(1.0) * ((n - i) as f32 / 2400.0).min(1.0);
                0.3 * rise * (-falls * t).exp() * (at.sin() + 0.5 * (2.0 * at).sin() + 0.3 * (3.0 * at).sin())
            };
            (0..n).map(wave)
        };
        for key in [45.0, 57.2, 72.0] {
            let s = Sample::mono(rate, tone(key, 0.0, 48_000).collect());
            let (a, b) = hold(&s, 0, 48_000, key).unwrap_or_else(|| panic!("{key} holds"));
            assert!(a >= 14_400 && b <= 42_000 && b - a >= 4800, "{key}: {a} {b}");
            let struck = Sample::mono(rate, tone(key, 3.0, 48_000).collect());
            assert_eq!(hold(&struck, 0, 48_000, key), None, "{key} struck");
            // Held four times as long as it was sung, it sounds on as loud, with no click where it goes round.
            let whole = Found { from: 0, to: 48_000, key, hold: Some((a, b)) };
            let other = Found { key: key + 24.0, ..whole };
            let m = from_sfz(&keys_sfz("x", &[whole, other]).unwrap(), &|_| None);
            let jump = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            let most = jump(&s.left);
            let mut bank = djsugar_studio::Bank::default();
            bank.insert(0, s);
            let mut sm = Sampler::of(&m.regions, &bank, rate);
            sm.set(knob::LOOP_FADE, FADE);
            sm.note_on(key.round() as u8, 1.0);
            let (mut l, mut r) = (vec![0.0; 192_000], vec![0.0; 192_000]);
            l.chunks_mut(64).zip(r.chunks_mut(64)).for_each(|(l, r)| sm.render(l, r));
            let loud = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
            for part in l[14_400..].chunks(9600) {
                let share = loud(part) / loud(&l[9600..14_400]);
                assert!((0.8..1.25).contains(&share), "{key}: {share}");
            }
            assert!(jump(&l) < 1.3 * most, "{key}: {} {most}", jump(&l));
            sm.note_off(key.round() as u8);
            l.chunks_mut(64).zip(r.chunks_mut(64)).for_each(|(l, r)| sm.render(l, r));
            assert!(sm.idle(), "and ends when it is let go");
        }
        assert_eq!(hold(&Sample::mono(rate, vec![0.0; 48_000]), 0, 48_000, 60.0), None);
        // A long drone is held by its end.
        let drone = Sample::mono(rate, tone(45.0, 0.0, 960_000).collect());
        let (a, b) = hold(&drone, 0, 960_000, 45.0).expect("it holds");
        assert!((4800..=197_000).contains(&(b - a)), "{a} {b}");
        for n in [0, 10, 3000] {
            assert_eq!(hold(&Sample::mono(rate, vec![0.1; n]), 0, n, 60.0), None, "{n} frames are too few");
        }
    }

    #[test]
    fn only_the_part_kept_becomes_notes() {
        let heard = [sung(0, 6000, 50, 1.0), sung(12_000, 18_000, 52, 1.0), sung(24_000, 30_000, 54, 1.0)];
        let got = notes(&heard, 48_000.0, 120.0, (10_000, 20_000));
        assert_eq!(got.iter().map(|n| (n.at, n.len, n.pitch)).collect::<Vec<_>>(), [(0, STEP, 52)]);
        let long = [sung(0, 6000, 50, 1.0), sung(12_000, 48_000, 52, 1.0)];
        let cut = notes(&long, 48_000.0, 120.0, (0, 24_000));
        assert_eq!(
            cut.iter().map(|n| (n.at, n.len)).collect::<Vec<_>>(),
            [(0, STEP), (2 * STEP, 2 * STEP)],
            "cut short"
        );
        assert!(notes(&heard, 48_000.0, 120.0, (40_000, 50_000)).is_empty());
        assert!(notes(&[], 48_000.0, 120.0, (0, usize::MAX)).is_empty());
    }
}
