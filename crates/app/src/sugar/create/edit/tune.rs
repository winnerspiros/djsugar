//! A tune's notes moved by hand: each note heard in the sound stands on the lines of the keys, is dragged to the
//! pitch it is to have, and is sung again there with its own glides and wavering, as much of them as is wanted.

use std::ops::Range;

use djsugar_studio::Sample;
use djsugar_studio::pitch;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::{Create, kit, say};
use super::doc::Doc;
use super::{Ed, Got, Job, Par, Session, Snap, Want, away};
use crate::create::look;
use crate::state::State;
use crate::sugar::fade;

/// Looks at the pitch in a second.
const LOOKS: f32 = 100.0;
/// Looks over which one note's change passes into the next's.
const RAMP: usize = 2;
/// Seconds between two changed parts under which they are worked as one, and heard ahead of each.
const JOIN: f32 = 0.4;
const AHEAD: f32 = 0.2;
/// The fewest keys the view shows, and the furthest a note is moved, in semitones.
const KEYS: f32 = 14.0;
const FAR: f32 = 24.0;

/// A note heard, in frames.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    from: usize,
    to: usize,
    /// The pitch it is sung at on the whole, a key with cents after the point; and the one it is to have.
    at: f32,
    want: f32,
}

/// The notes of the sound while they are tuned.
#[derive(Clone, Debug, PartialEq)]
pub struct Tuning {
    hop: usize,
    /// The pitch as it moves, a look every `hop` frames.
    line: Vec<Option<f32>>,
    notes: Vec<Held>,
    /// The key at the foot of the view, and how many it shows.
    low: f32,
    keys: f32,
}

impl Tuning {
    pub(super) fn hear(s: &Sample) -> Tuning {
        let hop = ((s.rate / LOOKS) as usize).max(1);
        // Both listen to all of it, so they do it at once.
        let (line, notes) = std::thread::scope(|t| {
            let line = t.spawn(|| pitch::contour(s, hop));
            let notes = pitch::tune(s);
            (line.join().unwrap_or_default(), notes)
        });
        let notes: Vec<Held> = notes
            .into_iter()
            .filter_map(|n| {
                // The middle of what was heard in it: a slide into it or a slip off its end does not count.
                let mut own: Vec<f32> =
                    line.get(n.from / hop..(n.to / hop).min(line.len()))?.iter().flatten().copied().collect();
                own.sort_by(f32::total_cmp);
                let at = own.get(own.len() / 2).copied()?;
                Some(Held { from: n.from, to: n.to, at, want: at })
            })
            .collect();
        let ends = notes.iter().map(|n| n.at);
        let (lo, hi) = ends.fold((f32::MAX, f32::MIN), |(lo, hi), k| (lo.min(k), hi.max(k)));
        let keys = (hi - lo + 6.0).max(KEYS);
        Tuning { hop, line, notes, low: ((lo + hi - keys) * 0.5).round() - 0.5, keys }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// What moves each moment to where it is wanted, with `steady` (0 to 1) of its wander about its note taken out;
    /// none when nothing is to move.
    pub(super) fn curve(&self, steady: f32) -> Option<Curve> {
        let mut by = vec![0.0f32; self.line.len()];
        for n in &self.notes {
            let looks = n.from / self.hop..n.to.div_ceil(self.hop).min(by.len());
            let mut off = 0.0;
            for i in looks {
                // Where no pitch is heard, as in a consonant, it goes on as it was.
                if let Some(k) = self.line[i].filter(|k| (k - n.at).abs() < 3.0) {
                    off = n.at - k;
                }
                by[i] = n.want - n.at + steady * off;
            }
        }
        // Eased from look to look, so nothing jumps.
        let raw = by.clone();
        for (i, v) in by.iter_mut().enumerate() {
            let near = &raw[i.saturating_sub(RAMP)..(i + RAMP + 1).min(raw.len())];
            *v = near.iter().sum::<f32>() / near.len() as f32;
        }
        by.iter().any(|v| v.abs() > 0.01).then_some(Curve { hop: self.hop, by })
    }

    /// Every note to the nearest key `fits` takes.
    fn snap(&mut self, fits: impl Fn(u8) -> bool) {
        for n in &mut self.notes {
            let near = (0..128u8).filter(|k| fits(*k));
            let key = near.min_by(|a, b| (f32::from(*a) - n.at).abs().total_cmp(&(f32::from(*b) - n.at).abs()));
            n.want = key.map_or(n.want, f32::from);
        }
    }
}

/// Semitones by which each `hop` frames of a sound are moved.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    hop: usize,
    by: Vec<f32>,
}

impl Curve {
    /// Semitones at frame `i`, on a line between two looks.
    fn at(&self, i: usize) -> f32 {
        let (k, part) = (i / self.hop, (i % self.hop) as f32 / self.hop as f32);
        let of = |k: usize| self.by.get(k).copied().unwrap_or(0.0);
        of(k) + (of(k + 1) - of(k)) * part
    }

    /// The parts of a sound of `n` frames that move, those close together as one.
    fn parts(&self, n: usize, join: usize) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for (k, _) in self.by.iter().enumerate().filter(|(_, v)| v.abs() > 0.01) {
            let (from, to) = ((k.saturating_sub(1) * self.hop).min(n), ((k + 1) * self.hop).min(n));
            match out.last_mut() {
                Some(l) if from <= l.end + join => l.end = to,
                _ => out.push(from..to),
            }
        }
        out.retain(|r| !r.is_empty());
        out
    }

    /// `s` with each part that moves sung anew; everything else is left as it was, to the sample.
    pub(super) fn put_on(&self, s: &Sample) -> Sample {
        let n = s.len();
        let (join, ahead) = ((s.rate * JOIN) as usize, (s.rate * AHEAD) as usize);
        let mut out = s.clone();
        for r in self.parts(n, join) {
            let (a, b) = (r.start.saturating_sub(ahead), (r.end + ahead).min(n));
            let made = s.trimmed(a, b).retuned(|i| self.at(a + i));
            // Passed into over a few milliseconds at either end, where it is not the sound's own.
            let span = ((s.rate * 0.008) as usize).min(r.len() / 2).max(1);
            for i in r.clone() {
                let from = if r.start == 0 { 1.0 } else { (i - r.start) as f32 / span as f32 };
                let to = if r.end == n { 1.0 } else { (r.end - i) as f32 / span as f32 };
                let t = from.min(to).min(1.0);
                out.left[i] += (made.left[i - a] - out.left[i]) * t;
                out.right[i] += (made.right[i - a] - out.right[i]) * t;
            }
        }
        out
    }
}

impl Session {
    pub(super) fn start_tuning(&mut self, t: Box<Tuning>) {
        (self.sel, self.band, self.warp, self.drawing_level) = (None, None, None, None);
        self.tuning = Some(t);
    }

    /// Listens for the notes of all of the sound.
    fn hear_notes(&mut self) {
        let d: Doc = self.doc().clone();
        let span = 0..d.len();
        let slot = away("create-tune", move || Ok(Got::Tune(Box::new(Tuning::hear(&d.read(0..d.len()))))));
        let since = crate::clock::now();
        self.job = Some(Job { want: Want::Try, label: "Listening for notes".into(), span, slot, since });
    }

    /// Points a key is high.
    fn key_high(&self) -> f32 {
        self.wave.h / self.tuning.as_ref().map_or(KEYS, |t| t.keys)
    }

    fn y_of(&self, key: f32) -> f32 {
        let low = self.tuning.as_ref().map_or(0.0, |t| t.low);
        self.wave.y + self.wave.h - (key - low) * self.key_high()
    }

    /// The note under a finger at (x, y), or the nearest over or under it, and the pitch it is to have now.
    pub(super) fn sung_at(&self, x: f32, y: f32) -> Option<(usize, f32)> {
        let t = self.tuning.as_ref()?;
        let near = |n: &Held| x >= self.x_of(n.from) - 6.0 && x <= self.x_of(n.to) + 6.0;
        let all = t.notes.iter().enumerate().filter(|(_, n)| near(n));
        let off = |n: &Held| (self.y_of(n.want) - y).abs();
        all.min_by(|a, b| off(a.1).total_cmp(&off(b.1))).filter(|(_, n)| off(n) < 60.0).map(|(i, n)| (i, n.want))
    }

    /// Note `i` dragged `up` points from the pitch `was`: from key to key, or freely with the snap off.
    pub(super) fn drag_sung(&mut self, i: usize, was: f32, up: f32) {
        let to = was + up / self.key_high();
        let free = self.snap == Snap::Off;
        if let Some(n) = self.tuning.as_mut().and_then(|t| t.notes.get_mut(i)) {
            let to = if free { to } else { to.round() };
            n.want = to.clamp(n.at - FAR, n.at + FAR).clamp(0.0, 127.0);
        }
    }

    /// A warped mark or a note let go: one only touched is picked, to be played.
    pub(super) fn let_go(&mut self, grab: Option<super::Grab>) {
        if let Some(super::Grab::Sung(i, _, false)) = grab
            && let Some(n) = self.tuning.as_ref().and_then(|t| t.notes.get(i))
        {
            (self.sel, self.cursor) = (Some(n.from..n.to).filter(|r| r.len() > 1), n.from);
        }
    }

    /// The notes on the lines of the keys, each with its pitch as it is sung, moved to where it is to be.
    pub(super) fn sung(&self, p: &mut Painter, r: Rect) {
        let Some(t) = &self.tuning else { return };
        let high = self.key_high();
        let seen = |y: f32| y > r.y + 1.0 && y < r.y + r.h - 1.0;
        for k in 0..=t.keys.ceil() as i32 {
            let key = t.low.ceil() as i32 + k;
            let y = self.y_of(key as f32);
            let Ok(pitch) = u8::try_from(key.clamp(0, 127)) else { continue };
            if !seen(y) {
                continue;
            }
            let c = pitch % 12 == 0;
            p.rect(r.x, y, r.w, 1.0, 0.0, if c { kit::LINE } else { kit::LINE_SOFT });
            if c || high >= 13.0 {
                p.text(r.x + 4.0, y + 3.5, Style { colour: kit::TEXT3, ..kit::CAPTION }, &look::name(pitch));
            }
        }
        for (i, n) in t.notes.iter().enumerate() {
            let (a, b) = (self.x_of(n.from).max(r.x), self.x_of(n.to).min(r.x + r.w));
            if b <= a {
                continue;
            }
            let (moved, held) =
                ((n.want - n.at).abs() > 0.01, matches!(self.grab, Some(super::Grab::Sung(k, ..)) if k == i));
            let tall = high.clamp(8.0, 22.0);
            let body = Rect::new(a, self.y_of(n.want) - tall * 0.5, (b - a).max(3.0), tall);
            if body.y < r.y || body.y + body.h > r.y + r.h {
                continue;
            }
            let picked = held || self.sel.as_ref().is_some_and(|q| *q == (n.from..n.to));
            let edge = if picked { look::HEAD } else { fade(kit::NOTE, 0xc0) };
            p.outlined(
                body.x,
                body.y,
                body.w,
                body.h,
                kit::R1,
                fade(kit::NOTE, if moved { 0x90 } else { 0x48 }),
                1.0,
                edge,
            );
            // The line it is sung on, a point every few of the screen's.
            let every = ((self.per * 3.0 / t.hop as f64) as usize).max(1);
            let mut last: Option<(f32, f32)> = None;
            for i in (n.from / t.hop..(n.to / t.hop).min(t.line.len())).step_by(every) {
                // A look that heard an overtone, or the note before, is not this note's line.
                let at = t.line[i]
                    .filter(|k| (k - n.at).abs() < 2.0)
                    .map(|k| (self.x_of(i * t.hop), self.y_of(k + n.want - n.at)));
                if let (Some(l), Some(q)) = (last, at)
                    && q.0 >= r.x
                    && l.0 >= r.x
                    && q.0 <= r.x + r.w
                    && seen(l.1)
                    && seen(q.1)
                {
                    p.line(l, q, 1.5, kit::TEXT);
                }
                last = at;
            }
            if body.w >= 26.0 {
                let key = n.want.round().clamp(0.0, 127.0);
                let cents = ((n.want - key) * 100.0).round();
                let mut name = look::name(key as u8);
                if cents != 0.0 && body.w >= 56.0 {
                    name += &format!(" {cents:+.0}");
                }
                let y = if body.y - 4.0 > r.y + 10.0 { body.y - 4.0 } else { body.y + body.h + 11.0 };
                p.text_in(body.x + 2.0, y, body.w.max(30.0), kit::CAPTION, &name);
            }
        }
    }
}

impl Create {
    pub(super) fn tune_press(&mut self, s: &mut State, t: Ed) {
        let (root, scale) = (self.project.root % 12, self.project.scale);
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        let Some(tuning) = &mut e.tuning else {
            if t == Ed::Tune && !e.doc().is_empty() {
                e.hear_notes();
            }
            return;
        };
        match t {
            Ed::InTune => tuning.snap(|_| true),
            Ed::ToScale => {
                if scale == 0 {
                    say(s, "The song has no scale yet: every key is in it".into());
                }
                tuning.snap(|k| crate::create::in_scale(k, root, scale));
            }
            Ed::AsSung => {
                tuning.notes.iter_mut().for_each(|n| n.want = n.at);
                e.vals[Par::Steady as usize] = 0.0;
            }
            _ => (e.tuning, e.sel) = (None, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Cr, SOUND};
    use super::super::{Act, Home};
    use super::*;
    use crate::state::View;

    const RATE: f32 = 16_000.0;

    /// Notes of a second each at these keys, a tenth of quiet after each.
    fn tune(keys: &[f32]) -> Sample {
        let mut x = Vec::new();
        for k in keys {
            let hz = 440.0 * ((k - 69.0) / 12.0).exp2();
            let n = RATE as usize;
            x.extend((0..n).map(|i| {
                let ends = (i.min(n - i) as f32 / 200.0).min(1.0);
                let t = i as f32 * hz * std::f32::consts::TAU / RATE;
                (t.sin() + 0.5 * (2.0 * t).sin() + 0.25 * (3.0 * t).sin()) * 0.3 * ends
            }));
            x.extend(vec![0.0; 1_600]);
        }
        Sample::mono(RATE, x)
    }

    #[test]
    fn a_flat_note_is_put_on_its_key_and_the_one_beside_it_is_left_to_the_sample() {
        let s = tune(&[56.6, 62.0]);
        let mut t = Tuning::hear(&s);
        assert_eq!(t.notes.len(), 2, "{:?}", t.notes);
        assert!((t.notes[0].at - 56.6).abs() < 0.08 && (t.notes[1].at - 62.0).abs() < 0.08, "{:?}", t.notes);
        assert!(t.curve(0.0).is_none(), "nothing is asked for yet");
        t.notes[0].want = 57.0;
        let out = t.curve(0.0).unwrap().put_on(&s);
        assert_eq!(out.len(), s.len());
        let key = pitch::note(&out, 3_000, 13_000).unwrap();
        assert!((key - 57.0).abs() < 0.08, "{key}");
        assert_eq!(out.left[18_500..], s.left[18_500..]);
    }

    #[test]
    fn steadied_a_wavering_note_holds_still() {
        let mut turn = 0.0f32;
        let x = (0..32_000).map(|i| {
            let key = 60.0 + 0.4 * (i as f32 * 5.0 * std::f32::consts::TAU / RATE).sin();
            turn += 440.0 * ((key - 69.0) / 12.0).exp2() / RATE;
            (turn * std::f32::consts::TAU).sin() * 0.5
        });
        let s = Sample::mono(RATE, x.collect());
        let t = Tuning::hear(&s);
        let sway = |s: &Sample| {
            let all: Vec<f32> = pitch::contour(s, 160)[30..170].iter().flatten().copied().collect();
            all.iter().copied().fold(f32::MIN, f32::max) - all.iter().copied().fold(f32::MAX, f32::min)
        };
        let (was, now) = (sway(&s), sway(&t.curve(1.0).unwrap().put_on(&s)));
        assert!(was > 0.5 && now < was * 0.5, "{was} to {now} semitones");
    }

    #[test]
    fn notes_are_dragged_put_in_the_songs_scale_and_sung_there() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        (s.create.project.root, s.create.project.scale) = (0, 1);
        let d = Doc::new(tune(&[60.8, 66.2]));
        s.create.editor.open = Some(Box::new(Session::new(Home::Nowhere, "Voice".into(), d)));
        let wait = |s: &mut State| {
            for _ in 0..4_000 {
                s.with_create(|c, s| c.ed_tick(s));
                if s.create.editor.open.as_ref().unwrap().job.is_none() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("still working");
        };
        let press = |s: &mut State, t: Ed| s.create_press(Cr::Edit(t), (0.0, 0.0));
        s.create.editor.open.as_deref_mut().unwrap().tab = 2;
        press(&mut s, Ed::Tune);
        wait(&mut s);
        super::super::super::tests::paint_at(&mut s, 900.0, 460.0);
        press(&mut s, Ed::ToScale);
        let e = s.create.editor.open.as_deref_mut().unwrap();
        let want = |e: &Session| e.tuning.as_ref().unwrap().notes.iter().map(|n| n.want).collect::<Vec<_>>();
        assert_eq!(want(e), [60.0, 67.0], "C major has neither C sharp nor F sharp");
        // The first is dragged up two keys.
        let at = (e.x_of(8_000), e.y_of(60.0));
        let up = e.key_high() * 2.0;
        let wave = Cr::Edit(Ed::Wave);
        s.create_press(wave, at);
        s.create_drag(wave, at.0, at.1 - up);
        s.create_release(wave, (at.0, at.1 - up));
        assert_eq!(want(s.create.editor.open.as_deref().unwrap()), [62.0, 67.0]);
        press(&mut s, Ed::Do(Act::Tune));
        wait(&mut s);
        let e = s.create.editor.open.as_deref_mut().unwrap();
        assert!(e.tuning.is_none());
        let x = e.doc().read(0..e.doc().len());
        for (from, to, key) in [(3_000, 13_000, 62.0), (21_000, 31_000, 67.0)] {
            let got = pitch::note(&x, from, to).unwrap();
            assert!((got - key).abs() < 0.1, "{got} for {key}");
        }
    }
}
