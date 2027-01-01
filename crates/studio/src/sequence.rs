//! The arrangement flattened for playing: each clip's pattern notes, swung and cut at the clip's end, become
//! note events at exact sample positions, and audio clips become sample spans mixed on the audio thread.

use std::collections::HashMap;
use std::sync::Arc;

use crate::automation::Ease;
use crate::project::{ClipBody, Pattern, Track};
use crate::sample::{Bank, Sample};
use crate::slides::{Held, ramps};
use crate::tempo::{TempoMap, Tick, swing};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub at: u64,
    pub key: u8,
    /// 0 lets the note go, or moves it.
    pub velocity: f32,
    /// The note's own pan, bend and two modulations, given as it starts.
    pub pan: f32,
    pub bend: f32,
    pub modulation: f32,
    pub mod_y: f32,
    /// The MIDI channel it goes out on, 1 to 16; 0 for the instrument's own.
    pub channel: u8,
    /// How fast the key is let go, 0 to 1, given as it ends.
    pub release: f32,
    /// Neither a start nor an end: a slide has the sounding key at this pan, bend and modulation by now.
    pub moves: bool,
}

/// The fewest frames between two steps of a slide.
const SLIDE_STEP: u64 = 64;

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

/// The note events of a track, sorted with releases before starts at the same sample. A key struck again while
/// it sounds is let go first, so the older note's end never cuts the newer one. Slides move what they carry.
pub fn events(track: &Track, patterns: &[Pattern], tempo: &TempoMap) -> Vec<Event> {
    // Each pattern's notes as they start, swung, so the clips' notes come out nearly in order.
    let used = |id: u32| track.clips.iter().any(|c| matches!(c.body, ClipBody::Pattern { id: i, .. } if i == id));
    let by_id: HashMap<u32, _> = patterns
        .iter()
        .filter(|p| p.len > 0 && used(p.id))
        .map(|p| {
            let heard = p.notes.iter().enumerate().filter(|(_, n)| !n.mute);
            let mut order: Vec<_> = heard.map(|(i, n)| (swing(n.start, p.swing_grid, p.swing), i)).collect();
            order.sort_unstable();
            (p.id, (p, order))
        })
        .collect();
    let mut clock = tempo.clock();
    let mut at = |t: Tick| clock(t).round().max(0.0) as u64;
    // Each note's start, and where it would end.
    let mut notes: Vec<(Event, u64, u32)> = Vec::new();
    let mut slides: Vec<Held> = Vec::new();
    for (place, clip) in track.clips.iter().enumerate().filter(|(_, c)| !c.mute && c.len > 0) {
        let ClipBody::Pattern { id, offset } = clip.body else { continue };
        let Some((p, order)) = by_id.get(&id) else { continue };
        let end = clip.start + clip.len;
        // Each repeat of the pattern that overlaps the clip.
        let mut rep = offset.div_euclid(p.len);
        while clip.start + rep * p.len - offset < end {
            let base = clip.start + rep * p.len - offset;
            for &(swung, i) in order {
                // One played early is heard at the clip's start when that is where its own place is.
                let on = if swung < 0 && base == clip.start { base } else { base + swung };
                if on >= end {
                    break;
                }
                let n = &p.notes[i];
                if on < clip.start || !lucky(n.chance, clip.start, rep, i) {
                    continue;
                }
                // A clip's slides move its own notes.
                let group = (place as u32) << 8 | u32::from(n.group);
                if n.carry {
                    let (at, end) = (at(on), at(on + n.len.max(1)));
                    let (key, bend, pan, modulation) = (n.key, n.bend, n.pan, n.modulation);
                    slides.push(Held { at, end, key, group, bend, pan, modulation });
                    continue;
                }
                let e = Event {
                    at: at(on),
                    key: n.key,
                    velocity: n.velocity.clamp(0.001, 1.0),
                    pan: n.pan,
                    bend: n.bend,
                    modulation: n.modulation,
                    mod_y: n.mod_y,
                    channel: n.channel,
                    release: n.release,
                    moves: false,
                };
                notes.push((e, at((on + n.len.max(1)).min(end)), group));
            }
            rep += 1;
        }
    }
    notes.sort_by_key(|n| n.0.at);
    // From the last back, each note ends where its key is struck next, if that comes first.
    let mut next = [u64::MAX; 256];
    let mut ends: Vec<Event> = Vec::with_capacity(notes.len());
    for (e, off, _) in notes.iter_mut().rev() {
        let again = &mut next[usize::from(e.key)];
        *off = (*off).min(*again);
        ends.push(Event { at: *off, velocity: 0.0, ..*e });
        *again = e.at;
    }
    ends.reverse();
    ends.sort_by_key(|e| e.at);
    let mut out = Vec::with_capacity(notes.len() * 2);
    let mut ends = ends.into_iter().peekable();
    let moves = slid(&notes, slides);
    for (e, ..) in notes {
        while let Some(end) = ends.next_if(|x| x.at <= e.at) {
            out.push(end);
        }
        out.push(e);
    }
    out.extend(ends);
    if moves.is_empty() {
        return out;
    }
    // Among the rest in time, after a note that starts just then.
    out.extend(moves);
    out.sort_by_key(|e| e.at);
    out
}

/// The moves `slides` make of `notes`, each with where it ends and its group, in time order.
fn slid(notes: &[(Event, u64, u32)], mut slides: Vec<Held>) -> Vec<Event> {
    if slides.is_empty() {
        return Vec::new();
    }
    slides.sort_by_key(|s| s.at);
    let held = |&(e, end, group): &(Event, u64, u32)| {
        let Event { at, key, bend, pan, modulation, .. } = e;
        Held { at, end, key, group, bend, pan, modulation }
    };
    let held: Vec<Held> = notes.iter().map(held).collect();
    let mut out = Vec::new();
    for r in ramps(&held, &slides) {
        let e = Event { velocity: 0.0, moves: true, ..notes[r.note].0 };
        out.extend(r.steps(SLIDE_STEP).map(|(at, [bend, pan, modulation])| Event { at, bend, pan, modulation, ..e }));
    }
    out.sort_by_key(|e| e.at);
    out
}

/// A fade over `frames`, bent by `ease`; at the clip's end it is read backwards.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fade {
    frames: u64,
    ease: Ease,
}

/// An audio clip in samples.
#[derive(Clone, Debug)]
pub struct Span {
    pub start: u64,
    pub end: u64,
    /// The sample frame heard first, and how far each frame moves through the sample: negative backwards.
    from: f64,
    step: f64,
    left: f32,
    right: f32,
    fade_in: Fade,
    fade_out: Fade,
    sample: Arc<Sample>,
}

/// Frames gained and faded at a time.
const RUN: usize = 64;

impl Span {
    /// Whether the other plays the same sound at the same place.
    pub(crate) fn same(&self, o: &Span) -> bool {
        let place = |s: &Span| (s.start, s.end, s.from, s.step, s.left, s.right);
        let fades = |s: &Span| [(s.fade_in.frames, s.fade_in.ease), (s.fade_out.frames, s.fade_out.ease)];
        place(self) == place(o) && fades(self) == fades(o) && Arc::ptr_eq(&self.sample, &o.sample)
    }

    /// Adds what the clip plays from sample `pos` on to `left` and `right`.
    pub fn mix(&self, pos: u64, left: &mut [f32], right: &mut [f32]) {
        let until = self.end.min(pos + left.len().min(right.len()) as u64);
        let mut at = self.start.max(pos);
        while at < until {
            let n = ((until - at) as usize).min(RUN);
            let k = (at - pos) as usize;
            self.run(at - self.start, &mut left[k..k + n], &mut right[k..k + n]);
            at += n as u64;
        }
    }

    /// Whether any of `n` frames from `f` of the clip are in a fade.
    fn fading(&self, f: u64, n: usize) -> bool {
        f < self.fade_in.frames || f + n as u64 + self.fade_out.frames > self.end - self.start
    }

    fn run(&self, f: u64, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let first = self.from + f as f64 * self.step;
        let (l, r) = (&self.sample.left[..], &self.sample.right[..]);
        if self.step == 1.0 && !self.fading(f, n) {
            // As recorded: copied with the gain, whole vectors at a time.
            let a = (first as usize).min(l.len());
            for (o, x) in left.iter_mut().zip(&l[a..]) {
                *o += x * self.left;
            }
            for (o, x) in right.iter_mut().zip(&r[a.min(r.len())..]) {
                *o += x * self.right;
            }
            return;
        }
        let mut gains = [1.0f32; RUN];
        if self.fading(f, n) {
            let len = self.end - self.start;
            for (i, g) in gains[..n].iter_mut().enumerate() {
                let f = f + i as u64;
                if f < self.fade_in.frames {
                    *g = self.fade_in.ease.at(f as f32 / self.fade_in.frames as f32);
                }
                let left = len - 1 - f.min(len - 1);
                if left < self.fade_out.frames {
                    *g *= self.fade_out.ease.at(left as f32 / self.fade_out.frames as f32);
                }
            }
        }
        for i in 0..n {
            let p = first + i as f64 * self.step;
            if p < 0.0 || p >= l.len() as f64 {
                continue;
            }
            left[i] += read(l, p) * gains[i] * self.left;
            right[i] += read(r, p) * gains[i] * self.right;
        }
    }
}

/// The sample between frames, on a cubic through the four around it.
#[inline]
fn read(b: &[f32], p: f64) -> f32 {
    let i = p as usize;
    let t = (p - i as f64) as f32;
    let x = |k: usize| b.get(k).copied().unwrap_or(0.0);
    let (b0, c0) = (x(i), x(i + 1));
    if t == 0.0 {
        return b0;
    }
    let (a, d) = (if i > 0 { x(i - 1) } else { 0.0 }, x(i + 2));
    let slope = 0.5 * (c0 - a);
    let c2 = a - 2.5 * b0 + 2.0 * c0 - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b0 - c0);
    ((c3 * t + c2) * t + slope) * t + b0
}

/// The audio clips of a track, in order of their starts.
pub fn spans(track: &Track, bank: &Bank, tempo: &TempoMap, rate: f32) -> Vec<Span> {
    let mut out = Vec::new();
    let at = |t: Tick| tempo.sample_at(t as f64).round().max(0.0) as u64;
    for clip in track.clips.iter().filter(|c| !c.mute) {
        let ClipBody::Audio(a) = &clip.body else { continue };
        let Some(s) = bank.get(a.sample) else { continue };
        let (start, end) = (at(clip.start), at(clip.start + clip.len));
        if end <= start || s.is_empty() {
            continue;
        }
        // At the song's rate from here on, the offset too.
        let offset = a.offset as f64 * f64::from(rate / s.rate);
        let s = crate::sample::at_rate(s, rate);
        let step = 2f64.powf(f64::from(a.tune) / 12.0);
        let (from, step) = if a.reverse { ((s.len() - 1) as f64 - offset, -step) } else { (offset, step) };
        let (pl, pr) = crate::dsp::pan_gains(a.pan);
        let gain = crate::dsp::db_to_gain(a.gain_db) * std::f32::consts::SQRT_2;
        // Fades that would cross meet instead.
        let len = end - start;
        let fade_in = (at(clip.start + a.fade_in.0) - start).min(len);
        let fade_out = (end - at(clip.start + clip.len - a.fade_out.0).min(end)).min(len - fade_in);
        out.push(Span {
            start,
            end,
            from,
            step,
            left: gain * pl,
            right: gain * pr,
            fade_in: Fade { frames: fade_in, ease: a.fade_in.1 },
            fade_out: Fade { frames: fade_out, ease: a.fade_out.1 },
            sample: s,
        });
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
        p.track_mut(t).unwrap().clips.push(Clip::pattern(PPQ, 2 * PPQ, pat));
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

    #[test]
    fn a_key_struck_again_is_let_go_first_and_ends_with_its_last_note() {
        let (mut p, t) = project();
        p.patterns[0].notes = vec![Note::new(0, PPQ, 60, 1.0), Note::new(PPQ / 4, PPQ / 4, 60, 0.5)];
        p.track_mut(t).unwrap().clips[0].len = PPQ;
        let ev = events(p.track(t).unwrap(), &p.patterns, &TempoMap::new(120.0));
        let got: Vec<(u64, f32)> = ev.iter().map(|e| (e.at - 24_000, e.velocity)).collect();
        assert_eq!(got, [(0, 1.0), (6000, 0.0), (6000, 0.5), (12_000, 0.0)]);
    }

    /// One clip of a rising sample on a track, mixed in blocks of `block` from before it starts to past its end.
    fn heard(edit: impl Fn(&mut crate::project::AudioClip), rate: f32, block: usize) -> Vec<f32> {
        let mut bank = Bank::default();
        bank.insert(1, Sample::mono(rate, (0..30_000).map(|i| i as f32).collect()));
        let mut p = Project::new("A");
        let t = p.add_track("A", TrackSource::Audio);
        let mut a = crate::project::AudioClip::new(1);
        edit(&mut a);
        p.track_mut(t).unwrap().clips.push(Clip::new(PPQ, PPQ, ClipBody::Audio(a)));
        let spans = spans(p.track(t).unwrap(), &bank, &p.tempo, 48_000.0);
        let (mut l, mut r) = (vec![0.0; 72_000], vec![0.0; 72_000]);
        for (k, (l, r)) in l.chunks_mut(block).zip(r.chunks_mut(block)).enumerate() {
            crate::rt_guard::assert_no_alloc(|| spans[0].mix((k * block) as u64, l, r));
        }
        l
    }

    #[test]
    fn an_audio_clip_plays_from_its_place_whatever_the_block() {
        for block in [64, 1000, 72_000] {
            let l = heard(|a| a.offset = 10, 48_000.0, block);
            assert_eq!((l[23_999], l[24_000 + 48_000 / 2]), (0.0, 0.0), "only within the clip");
            assert!((l[24_000] - 10.0).abs() < 1e-3 && (l[25_000] - 1010.0).abs() < 1e-2);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn an_audio_clip_reverses_fades_tunes_and_takes_other_rates() {
        let near = |a: f32, b: f32| assert!((a - b).abs() < b.abs() * 1e-3 + 0.01, "{a} for {b}");
        let back = heard(|a| a.reverse = true, 48_000.0, 64);
        near(back[24_000], 29_999.0);
        near(back[24_100], 29_899.0);
        let faded = heard(|a| (a.fade_in, a.fade_out) = ((PPQ / 4, Ease::LINE), (PPQ / 4, Ease::LINE)), 48_000.0, 64);
        near(faded[24_000 + 3000], 1500.0);
        near(faded[24_000 + 12_000], 12_000.0);
        near(faded[47_999 - 3000], 20_999.0 / 2.0);
        assert_eq!((faded[24_000], faded[47_999]), (0.0, 0.0));
        near(heard(|a| a.tune = 12.0, 48_000.0, 64)[24_000 + 1000], 2000.0);
        near(heard(|_| (), 24_000.0, 64)[24_000 + 1001], 500.5);
    }

    #[test]
    fn an_early_note_plays_at_the_clips_start_and_a_late_one_rings_into_the_next_pass() {
        let (mut p, t) = project();
        p.patterns[0].notes = vec![Note::new(-20, PPQ / 8, 60, 1.0), Note::new(PPQ + PPQ / 4, PPQ / 8, 62, 0.5)];
        let ev = events(p.track(t).unwrap(), &p.patterns, &TempoMap::new(120.0));
        let ons: Vec<(u64, u8)> = ev.iter().filter(|e| e.velocity > 0.0).map(|e| (e.at - 24_000, e.key)).collect();
        assert_eq!(ons, [(0, 60), (23_500, 60), (30_000, 62)], "the last pass's late note is past the clip");
    }

    #[test]
    fn a_slide_is_not_heard_and_carries_its_own_colour_to_its_key() {
        let (mut p, t) = project();
        let other = Note { group: 1, ..Note::new(0, PPQ, 48, 0.5) };
        let slide = Note { carry: true, ..Note::new(PPQ / 4, PPQ / 4, 67, 1.0) };
        p.patterns[0].notes = vec![Note::new(0, PPQ, 60, 1.0), other, slide];
        p.track_mut(t).unwrap().clips[0].len = PPQ;
        let ev = events(p.track(t).unwrap(), &p.patterns, &TempoMap::new(120.0));
        let ons: Vec<u8> = ev.iter().filter(|e| e.velocity > 0.0).map(|e| e.key).collect();
        assert_eq!(ons, [60, 48]);
        let moves: Vec<&Event> = ev.iter().filter(|e| e.moves).collect();
        assert!(moves.iter().all(|e| e.key == 60 && e.at > 30_000 && e.at <= 36_000));
        assert_eq!((moves.len(), moves[69].at, moves[69].bend), (70, 36_000, 7.0));
        assert!(ev.windows(2).all(|w| w[0].at <= w[1].at));
        assert_eq!(ev.iter().filter(|e| e.velocity == 0.0 && !e.moves).count(), 2, "each note ends once");
        // A slide in another clip of the track moves nothing here.
        p.patterns[0].notes.pop();
        let alone = p.add_pattern("Slide", PPQ, vec![slide]);
        p.track_mut(t).unwrap().clips.push(Clip::pattern(PPQ, PPQ, alone));
        assert!(events(p.track(t).unwrap(), &p.patterns, &p.tempo).iter().all(|e| !e.moves));
    }

    #[test]
    fn a_muted_clip_is_left_out() {
        let (mut p, t) = project();
        p.track_mut(t).unwrap().clips[0].mute = true;
        assert!(events(p.track(t).unwrap(), &p.patterns, &p.tempo).is_empty());
    }
}
