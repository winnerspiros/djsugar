//! What Create does with the note heard in a sound: a sample put in tune across the keys, and a hummed or played
//! tune written out as notes.

use djsugar_studio::pitch::Sung;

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
/// (frames), the first at the very start, each on the nearest step and at least a step long, none over the next.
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
        let len = step(n.to).saturating_sub(step(n.from)).max(1) * STEP;
        out.push(Note::new(at, len, n.key, (40.0 + 87.0 * n.level.clamp(0.0, 1.0)).round() as u8));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn only_the_part_kept_becomes_notes() {
        let heard = [sung(0, 6000, 50, 1.0), sung(12_000, 18_000, 52, 1.0), sung(24_000, 30_000, 54, 1.0)];
        let got = notes(&heard, 48_000.0, 120.0, (10_000, 20_000));
        assert_eq!(got.iter().map(|n| (n.at, n.pitch)).collect::<Vec<_>>(), [(0, 52)]);
        assert!(notes(&heard, 48_000.0, 120.0, (40_000, 50_000)).is_empty());
        assert!(notes(&[], 48_000.0, 120.0, (0, usize::MAX)).is_empty());
    }
}
