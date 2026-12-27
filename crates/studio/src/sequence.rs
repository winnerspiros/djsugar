//! The arrangement flattened for playing: each clip's pattern notes, swung and cut at the clip's end, become
//! note events at exact sample positions, and audio clips become sample spans.

use std::sync::Arc;

use crate::project::{ClipBody, Pattern, Track};
use crate::sample::{Bank, Sample};
use crate::tempo::{TempoMap, Tick, swing};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub at: u64,
    pub key: u8,
    /// 0 lets the note go.
    pub velocity: f32,
    /// The note's own pan, bend and modulation, given as it starts.
    pub pan: f32,
    pub bend: f32,
    pub modulation: f32,
}

/// Whether pass `rep` of note `i` in a clip at `start` plays, by its chance: the same every render.
fn lucky(chance: f32, start: Tick, rep: Tick, i: usize) -> bool {
    if chance >= 1.0 {
        return true;
    }
    let mut z = (start as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ ((rep as u64) << 20) ^ i as u64;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (((z ^ (z >> 31)) >> 40) as f32) < chance * (1u64 << 24) as f32
}

/// An audio clip in samples.
#[derive(Clone, Debug)]
pub struct Span {
    pub start: u64,
    pub end: u64,
    pub offset: u64,
    pub gain: f32,
    pub sample: Arc<Sample>,
}

/// The note events of a track, sorted with releases before starts at the same sample.
pub fn events(track: &Track, patterns: &[Pattern], tempo: &TempoMap) -> Vec<Event> {
    let mut out = Vec::new();
    let at = |t: Tick| tempo.sample_at(t as f64).round().max(0.0) as u64;
    for clip in &track.clips {
        let ClipBody::Pattern { id, offset } = clip.body else { continue };
        let Some(p) = patterns.iter().find(|p| p.id == id) else { continue };
        if p.len <= 0 || clip.len <= 0 {
            continue;
        }
        let end = clip.start + clip.len;
        // Each repeat of the pattern that overlaps the clip.
        let mut rep = offset.div_euclid(p.len);
        loop {
            let base = clip.start + rep * p.len - offset;
            if base >= end {
                break;
            }
            for (i, n) in p.notes.iter().enumerate() {
                let start = swing(n.start, p.swing_grid, p.swing);
                let (on, off) = (base + start, (base + start + n.len.max(1)).min(end));
                if on < clip.start || on >= end || n.start >= p.len || n.mute || !lucky(n.chance, clip.start, rep, i) {
                    continue;
                }
                let (pan, bend, modulation) = (n.pan, n.bend, n.modulation);
                let velocity = n.velocity.clamp(0.001, 1.0);
                out.push(Event { at: at(on), key: n.key, velocity, pan, bend, modulation });
                out.push(Event { at: at(off), key: n.key, velocity: 0.0, pan, bend, modulation });
            }
            rep += 1;
        }
    }
    out.sort_by(|a, b| a.at.cmp(&b.at).then(a.velocity.total_cmp(&b.velocity)));
    out
}

/// The audio clips of a track, resampled to `rate` where needed.
pub fn spans(track: &Track, bank: &Bank, tempo: &TempoMap, rate: f32) -> Vec<Span> {
    let mut out = Vec::new();
    for clip in &track.clips {
        let ClipBody::Audio { sample, offset, gain_db } = clip.body else { continue };
        let Some(s) = bank.get(sample) else { continue };
        let s = if (s.rate - rate).abs() < 0.5 { s.clone() } else { Arc::new(s.at_rate(rate)) };
        let start = tempo.sample_at(clip.start as f64).round() as u64;
        let end = tempo.sample_at((clip.start + clip.len) as f64).round() as u64;
        out.push(Span { start, end, offset, gain: crate::dsp::db_to_gain(gain_db), sample: s });
    }
    out.sort_by_key(|s| s.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Clip, Note, Project, TrackSource};
    use crate::{PPQ, TempoMap};

    fn project() -> (Project, u16) {
        let mut p = Project::new("S");
        let notes = (0..4).map(|i| Note::new(i * PPQ / 4, PPQ / 8, 60, 1.0)).collect();
        let pat = p.add_pattern("Run", PPQ, notes);
        let t = p.add_track("T", TrackSource::Audio);
        p.track_mut(t).unwrap().clips.push(Clip {
            start: PPQ,
            len: 2 * PPQ,
            body: ClipBody::Pattern { id: pat, offset: 0 },
        });
        (p, t)
    }

    #[test]
    fn notes_land_on_exact_samples() {
        let (p, t) = project();
        let ev = events(p.track(t).unwrap(), &p.patterns, &TempoMap::new(120.0));
        let ons: Vec<u64> = ev.iter().filter(|e| e.velocity > 0.0).map(|e| e.at).collect();
        // A 16th at 120 BPM is 6000 samples; the clip starts on beat two (24000).
        let want: Vec<u64> = (0..8).map(|i| 24_000 + i * 6000).collect();
        assert_eq!(ons, want);
        assert_eq!(ev.iter().filter(|e| e.velocity == 0.0).count(), 8);
    }

    #[test]
    fn swing_delays_the_off_steps() {
        let (mut p, t) = project();
        p.patterns[0].swing = 0.5;
        let ev = events(p.track(t).unwrap(), &p.patterns, &TempoMap::new(120.0));
        let ons: Vec<u64> = ev.iter().filter(|e| e.velocity > 0.0).map(|e| e.at).take(4).collect();
        assert_eq!(ons, [24_000, 31_500, 36_000, 43_500]);
    }

    #[test]
    fn muted_notes_are_silent_and_chance_thins_the_passes_alike_each_time() {
        let (mut p, t) = project();
        p.patterns[0].notes[0].mute = true;
        p.patterns[0].notes[1].chance = 0.5;
        p.track_mut(t).unwrap().clips[0].len = PPQ * 64;
        let tempo = TempoMap::new(120.0);
        let ev = events(p.track(t).unwrap(), &p.patterns, &tempo);
        let ons = |ev: &[Event], key_at: u64| ev.iter().filter(|e| e.velocity > 0.0 && e.at % 24_000 == key_at).count();
        assert_eq!(ons(&ev, 0), 0, "the muted note never plays");
        let half = ons(&ev, 6000);
        assert!((16..48).contains(&half), "about half of 64 passes: {half}");
        assert_eq!(ons(&ev, 12_000), 64, "the others every pass");
        assert_eq!(ev, events(p.track(t).unwrap(), &p.patterns, &tempo), "the same passes each render");
    }

    #[test]
    fn clips_cut_their_notes() {
        let (mut p, t) = project();
        p.track_mut(t).unwrap().clips[0].len = PPQ / 2 + PPQ / 16;
        let ev = events(p.track(t).unwrap(), &p.patterns, &TempoMap::new(120.0));
        assert_eq!(ev.iter().filter(|e| e.velocity > 0.0).count(), 3);
        assert_eq!(ev.last().unwrap().at, 24_000 + 13_500);
    }
}
