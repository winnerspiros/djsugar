//! The playlist's part of the project: clips of patterns, sound, automation and cues, their tracks, and the
//! operations on clips and on whole stretches of the song.

use std::path::PathBuf;

use djsugar_studio::automation::Ease;
use djsugar_studio::param::ParamId;

use super::rack::MOST_STEPS;
use super::{Marker, Note, Pattern, Project, STEP};

/// A place an automation clip passes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Its share of the clip's length.
    pub at: f32,
    /// The knob's place, 0 to 1, as [`Project::learned`] gives it.
    pub level: f32,
    /// How it goes to the next point.
    pub ease: Ease,
}

impl Point {
    /// Joined to the next by a straight line.
    pub fn new(at: f32, level: f32) -> Self {
        Point { at, level, ease: Ease::LINE }
    }
}

/// The level of automation `points` at share `f` of the clip.
pub fn level_at(points: &[Point], f: f32) -> f32 {
    let i = points.partition_point(|q| q.at <= f);
    match (i.checked_sub(1).and_then(|k| points.get(k)), points.get(i)) {
        (Some(a), Some(b)) if b.at > a.at => a.level + (b.level - a.level) * a.ease.at((f - a.at) / (b.at - a.at)),
        (Some(a), _) => a.level,
        (None, Some(b)) => b.level,
        (None, None) => 0.5,
    }
}

/// `points` before and after share `f` of their clip, each part over the whole of its own clip and the line the same.
fn cut_points(points: &[Point], f: f32) -> (Vec<Point>, Vec<Point>) {
    let mid = level_at(points, f);
    // A shape cut through that is more than one bend is drawn by the bends it is made of.
    let mut all: Vec<Point> = Vec::with_capacity(points.len() + 1);
    for (i, p) in points.iter().enumerate() {
        match points.get(i + 1) {
            Some(q) if p.at < f && q.at > f && p.ease.cut(0.5).is_none() => {
                let (dt, dl) = (q.at - p.at, q.level - p.level);
                all.extend(p.ease.parts().into_iter().map(|(t, l, ease)| Point {
                    at: p.at + dt * t,
                    level: p.level + dl * l,
                    ease,
                }));
            }
            _ => all.push(*p),
        }
    }
    let i = all.partition_point(|q| q.at < f);
    let (mut before, mut after) = (all[..i].to_vec(), all[i..].to_vec());
    let mut start = Point::new(f, mid);
    if let (Some(a), Some(b)) = (before.last_mut(), after.first())
        && b.at > a.at
        && let Some((l, r)) = a.ease.cut((f - a.at) / (b.at - a.at))
    {
        (a.ease, start.ease) = (l, r);
    }
    if !before.is_empty() {
        before.push(Point::new(f, mid));
    }
    if after.first().is_none_or(|p| p.at > f) {
        after.insert(0, start);
    }
    before.iter_mut().for_each(|p| p.at /= f);
    after.iter_mut().for_each(|p| p.at = (p.at - f) / (1.0 - f));
    if before.is_empty() {
        before.push(Point::new(0.0, mid));
    }
    (before, after)
}

/// The `points` of a clip `was` ticks long for one that starts `from` ticks into it, before it when under 0, and is
/// `len` long: the line stays where it was in time, level before its first point and after its last.
pub fn reframed(points: &[Point], was: u32, from: i64, len: u32) -> Vec<Point> {
    let (from, len, mut whole) = (from as f32, len.max(1) as f32, was as f32);
    let (mut v, mut start) = (points.to_vec(), 0.0);
    if from + len < whole {
        whole = from + len;
        v = cut_points(&v, whole / was as f32).0;
    }
    if from > 0.0 {
        start = from;
        v = cut_points(&v, start / whole).1;
    }
    v.iter_mut().for_each(|p| p.at = ((start + p.at * (whole - start) - from) / len).clamp(0.0, 1.0));
    v
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Pattern(usize),
    /// A sound file from its start.
    Audio(PathBuf),
    /// The place of knob `param` (a place in the project, as MIDI learn names it) over the clip.
    Automation {
        param: ParamId,
        points: Vec<Point>,
    },
    /// A special effect device fired over the clip, if armed for auto cues.
    Cue(usize),
}

/// A clip on the playlist, placed in steps, and in ticks between them by `fine`.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub track: usize,
    pub at: u32,
    pub len: u32,
    pub kind: Kind,
    /// Its own name; empty shows what it plays.
    pub name: String,
    /// Steps into its pattern or sound it starts from, so a cut clip plays on from the cut.
    pub offset: u32,
    /// Ticks, less than a step, on top of `at`, `len` and `offset`: set by [`Clip::set_ticks`].
    pub fine: (u8, u8, u8),
    /// Of [`super::COLOURS`]; 0 takes its kind's own.
    pub colour: u8,
    /// Playing in the launcher now; not kept in the file.
    pub launched: bool,
    /// Kept in its place but not heard.
    pub mute: bool,
    /// Clips of one group are taken together; 0 for none.
    pub group: u32,
    /// Audio only: fade in and out in steps, on a curve of [`CURVES`], played backwards, fitted to the tempo.
    pub fades: (u32, u32),
    pub curve: u8,
    pub reverse: bool,
    pub fit: bool,
    /// Audio only: the file's own beats a minute for the fit, 0 as heard in it. The stems of one song share theirs.
    pub tempo: f32,
    /// Audio only: its level (1 as it is), pan (-1 to 1), semitones up, and how many times as fast it plays, on
    /// top of any fit. Pitch and speed leave each other alone.
    pub gain: f32,
    pub clip_pan: f32,
    pub pitch: f32,
    pub speed: f32,
    /// Audio only: every take recorded here, the one playing among them; a cut piece can play another.
    pub takes: Vec<PathBuf>,
}

/// Ticks as whole steps and the ticks over.
fn split(ticks: u32) -> (u32, u8) {
    (ticks / STEP, (ticks % STEP) as u8)
}

impl Clip {
    pub fn new(track: usize, at: u32, len: u32, kind: Kind) -> Self {
        Clip {
            track,
            at,
            len,
            kind,
            name: String::new(),
            offset: 0,
            fine: (0, 0, 0),
            colour: 0,
            launched: false,
            mute: false,
            group: 0,
            fades: (0, 0),
            curve: 0,
            reverse: false,
            fit: false,
            tempo: 0.0,
            gain: 1.0,
            clip_pan: 0.0,
            pitch: 0.0,
            speed: 1.0,
            takes: Vec::new(),
        }
    }

    pub fn at_ticks(&self) -> u32 {
        self.at * STEP + u32::from(self.fine.0)
    }

    pub fn len_ticks(&self) -> u32 {
        self.len * STEP + u32::from(self.fine.1)
    }

    pub fn offset_ticks(&self) -> u32 {
        self.offset * STEP + u32::from(self.fine.2)
    }

    pub fn end_ticks(&self) -> u32 {
        self.at_ticks() + self.len_ticks()
    }

    /// Placed at `at` for `len` ticks, at least one, from `offset` ticks into what it plays.
    pub fn set_ticks(&mut self, at: u32, len: u32, offset: u32) {
        let (a, l, o) = (split(at), split(len.max(1)), split(offset));
        (self.at, self.len, self.offset) = (a.0, l.0, o.0);
        self.fine = (a.1, l.1, o.1);
    }

    /// Longer or shorter by its end, what it plays left where it is in time: an automation line is cut or held level.
    pub fn resize(&mut self, len: u32) {
        let (was, len) = (self.len_ticks(), len.max(1));
        if let Kind::Automation { points, .. } = &mut self.kind {
            *points = reframed(points, was, 0, len);
        }
        self.set_ticks(self.at_ticks(), len, self.offset_ticks());
    }

    /// Which take plays, from 1, and how many there are.
    pub fn take_of(&self) -> Option<(usize, usize)> {
        let Kind::Audio(path) = &self.kind else { return None };
        let i = self.takes.iter().position(|t| t == path)?;
        Some((i + 1, self.takes.len()))
    }

    /// The clip from `by` steps in on: it plays on from there, automation keeping the points after it.
    pub fn cut_front(&self, by: u32) -> Clip {
        self.halves(by * STEP).map_or_else(|| self.clone(), |h| h.1)
    }

    /// The clip cut `by` ticks in, both parts playing what they did; none when the cut is not inside it.
    pub fn halves(&self, by: u32) -> Option<(Clip, Clip)> {
        let len = self.len_ticks();
        if by == 0 || by >= len {
            return None;
        }
        let (mut a, mut b) = (self.clone(), self.clone());
        a.set_ticks(self.at_ticks(), by, self.offset_ticks());
        b.set_ticks(self.at_ticks() + by, len - by, self.offset_ticks() + by);
        a.fades = (self.fades.0.min(a.len), 0);
        b.fades = (0, self.fades.1.min(b.len));
        if let Kind::Automation { param, points } = &self.kind {
            let (l, r) = cut_points(points, by as f32 / len as f32);
            (a.kind, b.kind) =
                (Kind::Automation { param: *param, points: l }, Kind::Automation { param: *param, points: r });
        }
        Some((a, b))
    }
}

/// The shapes a fade follows, and the gain each gives at share `t` of the way in.
pub const CURVES: [&str; 4] = ["Lin", "Exp", "Log", "S"];

/// Fade shape `kind` of [`CURVES`] as the engine draws it. The third is even in power, for crossfades.
pub fn fade_ease(kind: u8) -> Ease {
    match kind {
        1 => Ease::Curve(0.414),
        2 => Ease::Curve(-0.414),
        3 => Ease::Smooth(0.414),
        _ => Ease::LINE,
    }
}

pub fn curve(kind: u8, t: f32) -> f32 {
    fade_ease(kind).at(t)
}

/// The least and most a track's height goes to, in percent of the view's row.
pub const SIZES: (u8, u8) = (50, 250);

/// A track of the playlist. Tracks past the last one kept are plain.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Empty shows its number.
    pub name: String,
    /// Of [`super::COLOURS`].
    pub colour: u8,
    pub mute: bool,
    pub solo: bool,
    /// The strip its audio clips play into.
    pub strip: usize,
    /// Its height in percent of the view's row, 50 to 250; it keeps it through the view's zoom when `fixed`.
    pub size: u8,
    pub fixed: bool,
    /// Its clips stay on it, moved along it only.
    pub content: bool,
    /// Grouped under the track above, and whether what is grouped under this one is folded away.
    pub under: bool,
    pub folded: bool,
}

impl Default for Track {
    fn default() -> Self {
        Track {
            name: String::new(),
            colour: 0,
            mute: false,
            solo: false,
            strip: 0,
            size: 100,
            fixed: false,
            content: false,
            under: false,
            folded: false,
        }
    }
}

/// A part of the song on its way elsewhere: what it plays, its markers, and the tempo and metre it plays in.
struct Section {
    len: u32,
    clips: Vec<Clip>,
    marks: Vec<Marker>,
    tempo: Vec<(u32, f32)>,
    metre: Vec<(u32, (u8, u8))>,
}

impl Project {
    /// Every clip list there is: the open arrangement's, those put away and the launcher's.
    pub(super) fn all_clips(&mut self) -> impl Iterator<Item = &mut Vec<Clip>> {
        self.arrangements.iter_mut().map(|a| &mut a.clips).chain([&mut self.clips, &mut self.stage])
    }

    /// Points automation, and the gear tied to knobs, to where `at` says each knob went; what a knob that is gone had
    /// goes too.
    pub(super) fn aim_automation(&mut self, at: impl Fn(ParamId) -> Option<ParamId>) {
        for clips in self.all_clips() {
            clips.retain_mut(|c| match &mut c.kind {
                Kind::Automation { param, .. } => at(*param).map(|id| *param = id).is_some(),
                _ => true,
            });
        }
        self.ties.retain_mut(|line| {
            let Some((key, rest)) = line.split_once('\t') else { return false };
            let Ok(id) = key.parse::<u32>() else { return true };
            // Whichever is open is no channel or strip of its own.
            let id = ParamId::unpack(id);
            if id.strip == super::links::OPEN {
                return true;
            }
            let Some(id) = at(id) else { return false };
            *line = format!("{}\t{rest}", id.pack());
            true
        });
    }

    pub fn track(&self, i: usize) -> Track {
        self.tracks.get(i).cloned().unwrap_or_default()
    }

    /// Track `i` to change, plain ones made up to it.
    pub fn track_mut(&mut self, i: usize) -> &mut Track {
        if self.tracks.len() <= i {
            self.tracks.resize(i + 1, Track::default());
        }
        &mut self.tracks[i]
    }

    /// Whether clip `c` is heard: neither it nor its track muted, and its track soloed when any is.
    pub fn plays(&self, c: &Clip) -> bool {
        let t = self.tracks.get(c.track);
        let solo = self.tracks.iter().any(|t| t.solo);
        !c.mute && t.is_none_or(|t| !t.mute) && (!solo || t.is_some_and(|t| t.solo))
    }

    /// Cuts clip `i` at `tick` of the song; the later part goes to the end of the clips. False when it is not over it.
    pub fn cut_clip(&mut self, i: usize, tick: u32) -> bool {
        let halves = self.clips.get(i).and_then(|c| c.halves(tick.checked_sub(c.at_ticks())?));
        let Some((a, b)) = halves else { return false };
        self.clips[i] = a;
        self.clips.push(b);
        true
    }

    /// Clip `i` cut on every `grid` steps of the song it lies over; the pieces it became.
    pub fn chop_clip(&mut self, i: usize, grid: u32) -> usize {
        let Some(c) = self.clips.get(i) else { return 0 };
        let grid = grid.max(1) * STEP;
        let (from, to) = (c.at_ticks() / grid + 1, c.end_ticks().div_ceil(grid));
        // From the last cut back, so the piece left at `i` is always the one still to cut.
        1 + (from..to).rev().filter(|k| self.cut_clip(i, k * grid)).count()
    }

    /// The pattern clips among `clips` play copies of their own; clips that shared a pattern share its copy.
    pub fn make_unique(&mut self, clips: &[usize]) {
        let mut made: Vec<(usize, usize)> = Vec::new();
        for &i in clips {
            let Some(Kind::Pattern(p)) = self.clips.get(i).map(|c| &c.kind) else { continue };
            let p = *p;
            let copy = made.iter().find(|m| m.0 == p).map(|m| m.1).unwrap_or_else(|| {
                let n = self.clone_pattern(p);
                made.push((p, n));
                n
            });
            self.clips[i].kind = Kind::Pattern(copy);
        }
    }

    /// The pattern clips among `clips` made one, playing the same from a pattern of its own; its place. None when
    /// fewer than two are pattern clips or they span more than a pattern holds.
    pub fn merge_clips(&mut self, clips: &[usize]) -> Option<usize> {
        let mut from: Vec<usize> = clips.to_vec();
        from.sort_unstable();
        from.dedup();
        from.retain(|&i| matches!(self.clips.get(i).map(|c| &c.kind), Some(Kind::Pattern(_))));
        let first = *from.iter().min_by_key(|&&i| self.clips[i].at_ticks()).filter(|_| from.len() > 1)?;
        let start = self.clips[first].at * STEP;
        let end = from.iter().map(|&i| self.clips[i].end_ticks()).max()?;
        let len = (end - start).div_ceil(STEP);
        if len > MOST_STEPS {
            return None;
        }
        let Kind::Pattern(named) = self.clips[first].kind else { return None };
        let name = format!("{} merged", self.patterns[named].name);
        let mut made = Pattern::new(name, self.channels.len(), len);
        made.colour = self.patterns[named].colour;
        for &i in from.iter().filter(|&&i| !self.clips[i].mute) {
            self.unroll(&self.clips[i], start, &mut made);
        }
        let n = self.patterns.len();
        self.patterns.push(made);
        let clip = Clip {
            colour: self.clips[first].colour,
            ..Clip::new(self.clips[first].track, start / STEP, len, Kind::Pattern(n))
        };
        for &i in from.iter().rev() {
            self.clips.remove(i);
        }
        self.clips.push(clip);
        Some(self.clips.len() - 1)
    }

    /// Writes what pattern clip `c` plays into `to`, which starts at tick `start` of the song. A step stays a step
    /// where its place in `to` is a free one.
    fn unroll(&self, c: &Clip, start: u32, to: &mut Pattern) {
        let Kind::Pattern(p) = c.kind else { return };
        let pat = &self.patterns[p];
        let (at, len, offset) = (c.at_ticks(), c.len_ticks(), c.offset_ticks());
        for (ch, channel) in self.channels.iter().enumerate().filter(|(ch, _)| !pat.is_empty(*ch)) {
            let (key, round) = (channel.step_key(), (pat.loop_of(ch) * STEP).max(1));
            // Where in the clip tick `t` of the pattern's pass `rep` falls, when it does.
            let place = |rep: u32, t: u32| (rep * round + t).checked_sub(offset).filter(|&x| x < len);
            let steps: Vec<Note> = pat.step_notes(ch, key, channel.pitched()).collect();
            let hits = pat.steps[ch].iter().enumerate().filter(|(_, v)| **v > 0);
            for rep in offset / round..=(offset + len) / round {
                for ((k, &vel), as_note) in hits.clone().zip(&steps) {
                    let Some(x) = place(rep, k as u32 * STEP).filter(|_| (k as u32) * STEP < round) else { continue };
                    let song = at + x - start;
                    let slot = (song / STEP) as usize;
                    if song.is_multiple_of(STEP) && to.steps[ch][slot] == 0 {
                        to.steps[ch][slot] = vel;
                        *to.hit_mut(ch, slot) = pat.hit(ch, k);
                    } else {
                        let late = i32::from(pat.hit(ch, k).shift);
                        to.notes[ch].push(Note { at: song.saturating_add_signed(late), ..*as_note });
                    }
                }
                for n in pat.notes[ch].iter().filter(|n| n.at < round) {
                    let Some(x) = place(rep, n.at) else { continue };
                    to.notes[ch].push(Note { at: at + x - start, len: n.len.min(len - x), ..*n });
                }
            }
            to.notes[ch].sort_by_key(|n| (n.at, n.pitch));
        }
    }

    /// Every clip over `step` cut there.
    fn cut_all(&mut self, step: u32) {
        for i in 0..self.clips.len() {
            self.cut_clip(i, step * STEP);
        }
    }

    /// Opens `len` empty steps at `at`: what plays over it is cut, and all after it moves later, lanes and markers too.
    pub fn insert_time(&mut self, at: u32, len: u32) {
        self.cut_all(at);
        let later = |x: &mut u32| *x += if *x >= at { len } else { 0 };
        self.clips.iter_mut().for_each(|c| later(&mut c.at));
        self.markers.iter_mut().for_each(|m| later(&mut m.at));
        // The song's first tempo and metre stay at its start.
        let bpm = self.bpm_at(at as f32);
        if self.tempo.last().is_some_and(|q| q.0 > at) {
            self.tempo.iter_mut().filter(|q| q.0 > at).for_each(|q| q.0 += len);
            // Held through the gap, so a glide over it is not stretched.
            self.tempo.retain(|q| q.0 != at);
            self.tempo.extend([(at, bpm), (at + len, bpm)]);
        }
        self.tempo.sort_by_key(|q| q.0);
        self.metre.iter_mut().filter(|m| m.0 > 0).for_each(|m| later(&mut m.0));
        if let Some((a, b)) = &mut self.looped {
            later(a);
            *b += if *b > at { len } else { 0 };
        }
    }

    /// Takes the steps from `from` to `to` out of the song: what plays there goes and all after it moves up.
    pub fn delete_time(&mut self, from: u32, to: u32) {
        if to <= from {
            return;
        }
        self.cut_all(from);
        self.cut_all(to);
        let len = to - from;
        self.clips.retain(|c| c.at < from || c.at >= to);
        self.markers.retain(|m| m.at < from || m.at >= to);
        let (bpm, sig) = (self.bpm_at(to as f32), self.sig_at(to));
        let (glides, changes) =
            (self.tempo.iter().any(|q| q.0 >= from), self.metre.iter().any(|m| m.0 >= from && m.0 <= to));
        self.tempo.retain(|q| q.0 < from || q.0 > to);
        self.metre.retain(|m| m.0 < from || m.0 > to);
        let sooner = |x: &mut u32| *x -= if *x >= to { len } else { 0 };
        self.clips.iter_mut().for_each(|c| sooner(&mut c.at));
        self.markers.iter_mut().for_each(|m| sooner(&mut m.at));
        self.tempo.iter_mut().for_each(|q| sooner(&mut q.0));
        self.metre.iter_mut().for_each(|m| sooner(&mut m.0));
        // What follows starts at the tempo and in the metre it had.
        if glides {
            self.tempo.push((from, bpm));
            self.tempo.sort_by_key(|q| q.0);
        }
        if changes && self.sig_at(from) != sig {
            self.metre.push((from, sig));
            self.metre.sort_by_key(|m| m.0);
        }
        let inside = |x: u32| if x >= to { x - len } else { x.min(from) };
        self.looped = self.looped.map(|(a, b)| (inside(a), inside(b))).filter(|(a, b)| b > a);
    }

    /// What is from `from` to `to`, its clips cut at both ends, all from step 0.
    fn section(&mut self, from: u32, to: u32) -> Section {
        self.cut_all(from);
        self.cut_all(to);
        let inside = |x: u32| (from..to).contains(&x);
        let clips = self.clips.iter().filter(|c| inside(c.at)).map(|c| Clip { at: c.at - from, ..c.clone() });
        let marks = self.markers.iter().filter(|m| inside(m.at)).map(|m| Marker { at: m.at - from, ..m.clone() });
        // As it is at the start, at each change and at the end, where a glide to what follows is cut.
        let mut tempo = vec![(0, self.bpm_at(from as f32))];
        tempo.extend(self.tempo.iter().filter(|q| q.0 > from && q.0 < to - 1).map(|q| (q.0 - from, q.1)));
        tempo.push((to - 1 - from, self.bpm_at((to - 1) as f32)));
        tempo.dedup_by_key(|q| q.0);
        let mut metre = vec![(0, self.sig_at(from))];
        metre.extend(self.metre.iter().filter(|m| m.0 > from && m.0 < to).map(|m| (m.0 - from, m.1)));
        Section { len: to - from, clips: clips.collect(), marks: marks.collect(), tempo, metre }
    }

    /// Puts a section in the empty steps at `at` opened for it; what follows goes on as it was.
    fn lay(&mut self, x: Section, at: u32) {
        let end = at + x.len;
        self.clips.extend(x.clips.into_iter().map(|c| Clip { at: c.at + at, ..c }));
        self.markers.extend(x.marks.into_iter().map(|m| Marker { at: m.at + at, ..m }));
        self.markers.sort_by_key(|m| m.at);
        self.markers.dedup_by_key(|m| m.at);
        let (next, near) = (self.bpm_at(end as f32), |a: f32, b: f32| (a - b).abs() < 1e-3);
        if !x.tempo.iter().all(|q| near(q.1, next)) || !near(self.bpm_at(at as f32), next) {
            let before = at.checked_sub(1).map(|t| (t, self.bpm_at(t as f32)));
            self.tempo.retain(|q| q.0 + 1 < at || q.0 > end);
            self.tempo.extend(before.into_iter().chain(x.tempo.iter().map(|q| (q.0 + at, q.1))).chain([(end, next)]));
            self.tempo.sort_by_key(|q| q.0);
        }
        let next = self.sig_at(end);
        if !x.metre.iter().all(|m| m.1 == next) || self.sig_at(at) != next {
            self.metre.retain(|m| m.0 < at || m.0 > end);
            self.metre.extend(x.metre.iter().map(|m| (m.0 + at, m.1)).chain([(end, next)]));
            self.metre.sort_by_key(|m| m.0);
            let mut now = self.sig;
            self.metre.retain(|m| std::mem::replace(&mut now, m.1) != m.1);
        }
    }

    /// The steps from `from` to `to` played again right after themselves, all later moved on.
    pub fn double_time(&mut self, from: u32, to: u32) {
        if to > from {
            let what = self.section(from, to);
            self.insert_time(to, to - from);
            self.lay(what, to);
        }
    }

    /// The steps from `from` to `to` carried to start at `at`, the song closing where they were and opening where
    /// they go; a place inside them leaves them.
    pub fn move_section(&mut self, (from, to): (u32, u32), at: u32) {
        if to <= from || (from..=to).contains(&at) {
            return;
        }
        let what = self.section(from, to);
        self.delete_time(from, to);
        let at = if at > to { at - (to - from) } else { at };
        self.insert_time(at, to - from);
        self.lay(what, at);
    }

    /// The section `step` is in: from the marker at or before it to the next, or the song's ends.
    pub fn section_at(&self, step: u32) -> (u32, u32) {
        let i = self.markers.partition_point(|m| m.at <= step);
        let from = i.checked_sub(1).map_or(0, |k| self.markers[k].at);
        (from, self.markers.get(i).map_or(self.song_steps().max(step + 1), |m| m.at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_studio::param::{STRIP_GAIN, Slot};

    fn ride(points: Vec<Point>) -> Kind {
        Kind::Automation { param: ParamId::new(1, Slot::Strip, STRIP_GAIN), points }
    }

    #[test]
    fn a_section_takes_its_tempo_and_metre_along() {
        let marks = |v: &[u32]| v.iter().map(|&at| Marker { at, name: at.to_string() }).collect::<Vec<_>>();
        let song = Project {
            bpm: 120.0,
            // Slow from 32 to 64 in three, with a glide up inside it from 48.
            tempo: vec![(31, 120.0), (32, 80.0), (48, 80.0), (63, 90.0), (64, 120.0)],
            metre: vec![(32, (3, 4)), (64, (4, 4))],
            markers: marks(&[0, 32, 64, 96]),
            clips: vec![Clip::new(0, 0, 128, Kind::Pattern(0))],
            ..Project::default()
        };
        let feel = |p: &Project, at: u32| (p.bpm_at(at as f32).round(), p.sig_at(at));
        let was: Vec<_> = (0..128).map(|t| feel(&song, t)).collect();
        let check = |p: &Project, order: &[u32], what: &str| {
            for (n, &from) in order.iter().enumerate() {
                for t in 0..32 {
                    let (now, want) = (feel(p, n as u32 * 32 + t), was[(from + t) as usize]);
                    assert_eq!(now, want, "{what}: step {t} of the part from {from}: {:?} {:?}", p.tempo, p.metre);
                }
            }
        };
        let mut p = song.clone();
        p.move_section((32, 64), 96);
        check(&p, &[0, 64, 32, 96], "later");
        p.move_section((64, 96), 32);
        check(&p, &[0, 32, 64, 96], "back again");
        p.move_section((32, 64), 0);
        check(&p, &[32, 0, 64, 96], "to the start");
        let mut p = song.clone();
        p.double_time(32, 64);
        check(&p, &[0, 32, 32, 64, 96], "twice");
        // The song's last change of tempo, on the very start of what is moved or taken out: what follows keeps it.
        let last = Project { tempo: vec![(31, 120.0), (32, 80.0)], metre: Vec::new(), ..song.clone() };
        for (at, slow) in [(0, vec![(0, 32), (64, 128)]), (96, vec![(32, 128)])] {
            let mut p = last.clone();
            p.move_section((32, 64), at);
            for t in 0..128 {
                let want = if slow.iter().any(|r| (r.0..r.1).contains(&t)) { 80.0 } else { 120.0 };
                assert_eq!(p.bpm_at(t as f32).round(), want, "moved to {at}, step {t}: {:?}", p.tempo);
            }
        }
        let mut p = last;
        p.delete_time(32, 64);
        assert_eq!((p.bpm_at(20.0), p.bpm_at(40.0)), (120.0, 80.0), "{:?}", p.tempo);
        let mut p = Project { tempo: Vec::new(), metre: Vec::new(), ..song.clone() };
        p.move_section((32, 64), 96);
        assert!(p.tempo.is_empty() && p.metre.is_empty(), "a steady song gets no points");
    }

    #[test]
    fn a_cut_clip_plays_on_and_its_automation_keeps_its_line() {
        for ease in [Ease::Curve(0.5), Ease::Smooth(0.6), Ease::Steps(4), Ease::Hold, Ease::LINE] {
            let points = vec![Point { ease, ..Point::new(0.1, 0.2) }, Point::new(0.9, 1.0)];
            let c = Clip::new(0, 4, 8, ride(points.clone()));
            let (a, b) = c.halves(3 * STEP + 5).unwrap();
            assert_eq!((a.end_ticks(), b.at_ticks(), b.end_ticks()), (b.at_ticks(), 7 * STEP + 5, 12 * STEP));
            assert_eq!(b.offset_ticks(), 3 * STEP + 5);
            let (Kind::Automation { points: l, .. }, Kind::Automation { points: r, .. }) = (&a.kind, &b.kind) else {
                panic!()
            };
            let cut = (3 * STEP + 5) as f32 / (8 * STEP) as f32;
            for k in 0..50 {
                let t = (k as f32 + 0.5) / 50.0;
                let got = if t < cut { level_at(l, t / cut) } else { level_at(r, (t - cut) / (1.0 - cut)) };
                assert!((got - level_at(&points, t)).abs() < 1e-3, "{ease:?} at {t}: {got}");
            }
        }
        assert!(Clip::new(0, 0, 4, Kind::Cue(0)).halves(4 * STEP).is_none());
    }

    #[test]
    fn a_chopped_clip_is_cut_on_the_songs_grid() {
        let mut p = Project { clips: vec![Clip::new(0, 2, 12, Kind::Pattern(0))], ..Project::default() };
        assert_eq!(p.chop_clip(0, 4), 4);
        assert_eq!(laid(&p), [(2, 4), (4, 8), (8, 12), (12, 14)]);
        assert!(p.clips.iter().all(|c| c.at - 2 == c.offset), "each plays on from its cut");
    }

    #[test]
    fn a_unique_clip_leaves_the_pattern_it_played() {
        let mut p = Project::default();
        p.clips.push(Clip::new(0, 16, 16, Kind::Pattern(0)));
        p.clips.push(Clip::new(0, 32, 16, Kind::Pattern(0)));
        p.make_unique(&[1, 2]);
        assert_eq!(p.patterns.len(), 2, "one copy for both");
        assert_eq!(
            (&p.clips[0].kind, &p.clips[1].kind, &p.clips[2].kind),
            (&Kind::Pattern(0), &Kind::Pattern(1), &Kind::Pattern(1))
        );
    }

    #[test]
    fn merged_clips_play_the_same_from_one_pattern() {
        let mut p = Project::default();
        let b = p.add_pattern();
        p.patterns[b].notes[4].push(Note::new(5, 30, 40, 90));
        p.patterns[b].steps[0][0] = 60;
        // The beat from its third beat on for a bar, and over it another pattern.
        p.clips =
            vec![Clip { offset: 8, ..Clip::new(2, 16, 16, Kind::Pattern(0)) }, Clip::new(3, 20, 16, Kind::Pattern(b))];
        let i = p.merge_clips(&[0, 1]).unwrap();
        assert_eq!((p.clips.len(), p.clips[i].at, p.clips[i].len, p.clips[i].track), (1, 16, 20, 2));
        let Kind::Pattern(m) = p.clips[i].kind else { panic!() };
        let kicks: Vec<usize> = (0..20).filter(|&k| p.patterns[m].steps[0][k] > 0).collect();
        assert_eq!(kicks, [0, 4, 8, 12], "the beat's kicks");
        assert_eq!(
            p.patterns[m].notes[0],
            [Note::new(4 * STEP, STEP, p.channels[0].step_key(), 60)],
            "the other kick beside"
        );
        assert_eq!(p.patterns[m].notes[4], [Note::new(4 * STEP + 5, 30, 40, 90)]);
        let snares: Vec<usize> = (0..20).filter(|&k| p.patterns[m].steps[1][k] > 0).collect();
        assert_eq!(snares, [4, 12]);
    }

    /// The song's clips as (start, end) by start.
    fn laid(p: &Project) -> Vec<(u32, u32)> {
        let mut v: Vec<_> = p.clips.iter().map(|c| (c.at, c.at + c.len)).collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn time_goes_in_and_out_of_the_song_with_its_lanes() {
        let mut p = Project { tempo: vec![(8, 100.0), (40, 132.0)], metre: vec![(32, (3, 4))], ..Project::default() };
        p.clips = vec![Clip::new(0, 0, 32, Kind::Pattern(0)), Clip::new(0, 32, 16, Kind::Pattern(0))];
        p.toggle_marker(32);
        p.looped = Some((0, 32));
        let before = p.clone();
        p.insert_time(16, 8);
        assert_eq!(laid(&p), [(0, 16), (24, 40), (40, 56)]);
        assert_eq!((p.markers[0].at, p.metre[0].0, p.looped), (40, 40, Some((0, 40))));
        assert_eq!(
            (p.bpm_at(12.0), p.bpm_at(20.0), p.bpm_at(36.0)),
            (before.bpm_at(12.0), before.bpm_at(16.0), before.bpm_at(28.0))
        );
        p.delete_time(16, 24);
        assert_eq!(laid(&p), [(0, 16), (16, 32), (32, 48)]);
        assert_eq!((p.markers[0].at, &p.metre, p.looped), (32, &before.metre, before.looped));
        assert!((0..60).all(|s| (p.bpm_at(s as f32) - before.bpm_at(s as f32)).abs() < 1e-3), "{:?}", p.tempo);
        p.delete_time(24, 40);
        assert_eq!((laid(&p), p.sig_at(24)), (vec![(0, 16), (16, 24), (24, 32)], (3, 4)));
    }

    #[test]
    fn a_section_moves_and_doubles_whole() {
        let mut p = Project::default();
        let b = p.add_pattern();
        p.clips = vec![
            Clip::new(0, 0, 16, Kind::Pattern(0)),
            Clip::new(0, 16, 16, Kind::Pattern(b)),
            Clip::new(1, 32, 16, Kind::Cue(0)),
        ];
        for (at, name) in [(0, "A"), (16, "B"), (32, "C")] {
            p.markers.push(Marker { at, name: name.into() });
        }
        assert_eq!(p.section_at(20), (16, 32));
        p.move_section((0, 16), 48);
        let names = |p: &Project| p.markers.iter().map(|m| m.name.clone()).collect::<String>();
        assert_eq!((names(&p), p.clips.last().unwrap().at), ("BCA".into(), 32));
        p.move_section((32, 48), 0);
        assert_eq!(names(&p), "ABC");
        p.double_time(16, 32);
        assert_eq!((names(&p), laid(&p).len(), p.song_steps()), ("ABBC".into(), 4, 64));
    }

    #[test]
    fn muted_and_unsoloed_tracks_do_not_play() {
        let mut p = Project::default();
        let c = Clip::new(2, 0, 16, Kind::Pattern(0));
        assert!(p.plays(&c) && !p.plays(&Clip { mute: true, ..c.clone() }));
        p.track_mut(0).solo = true;
        assert!(!p.plays(&c));
        p.track_mut(2).solo = true;
        assert!(p.plays(&c));
        p.track_mut(2).mute = true;
        assert!(!p.plays(&c));
    }
}
