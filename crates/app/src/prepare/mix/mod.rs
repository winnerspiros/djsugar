//! Mixes: mashups and ready mixes as projects. A timeline in bars against one master tempo that may change along
//! it, holding lanes of song, effect and sample clips. Headless: the Prepare view draws it, `render` plays it.

pub mod build;
pub mod check;
pub mod export;
pub mod fx;
pub mod render;

use djsugar_engine::key::Key;

/// The parts of a song a separation keeps, as bits of [`SongClip::stems`].
pub const DRUMS: u8 = 1;
pub const BASS: u8 = 2;
pub const OTHER: u8 = 4;
pub const VOCALS: u8 = 8;
/// The whole song as it is, no stems needed.
pub const ALL: u8 = 15;
/// Everything but the voice: the music under another song's voice.
pub const MUSIC: u8 = DRUMS | BASS | OTHER;

/// How a line goes from one point to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Holds until the next point.
    Step,
    Line,
    /// Slow at first, then fast: the way a filter or a riser is swept by ear.
    Curve,
}

impl Shape {
    fn letter(self) -> char {
        match self {
            Shape::Step => 's',
            Shape::Line => 'l',
            Shape::Curve => 'c',
        }
    }

    fn from_letter(c: char) -> Self {
        match c {
            's' => Shape::Step,
            'c' => Shape::Curve,
            _ => Shape::Line,
        }
    }
}

/// A value at a bar; the shape says how it goes on to the next point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub bar: f64,
    pub value: f32,
    pub shape: Shape,
}

/// Puts a point on a line at the beat nearest `bar` (a point already there takes the new value); its index.
pub fn put_point(points: &mut Vec<Point>, bar: f64, value: f32) -> usize {
    let bar = snap(bar.max(0.0));
    if let Some(k) = points.iter().position(|p| (p.bar - bar).abs() < 1e-9) {
        points[k].value = value;
        return k;
    }
    let k = points.partition_point(|p| p.bar < bar);
    points.insert(k, Point { bar, value, shape: Shape::Line });
    k
}

/// Moves a line's point `k` to the beat nearest `bar` and to `value`, keeping its shape; its new index.
pub fn move_point(points: &mut Vec<Point>, k: usize, bar: f64, value: f32) -> Option<usize> {
    if k >= points.len() {
        return None;
    }
    let shape = points.remove(k).shape;
    let n = put_point(points, bar, value);
    points[n].shape = shape;
    Some(n)
}

/// The value of a line of points at `bar`: `none` without points, the first value before them, the last after.
pub fn value_at(points: &[Point], bar: f64, none: f32) -> f32 {
    let Some(first) = points.first() else { return none };
    if bar <= first.bar {
        return first.value;
    }
    let i = points.partition_point(|p| p.bar <= bar);
    let a = points[i - 1];
    let Some(b) = points.get(i) else { return a.value };
    let t = ((bar - a.bar) / (b.bar - a.bar).max(1e-9)) as f32;
    match a.shape {
        Shape::Step => a.value,
        Shape::Line => a.value + (b.value - a.value) * t,
        Shape::Curve => a.value + (b.value - a.value) * t * t,
    }
}

/// How a fade's gain moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeShape {
    Line,
    /// Equal power: two songs crossing keep the level steady.
    Equal,
    /// Fast at first: an ending that gets out of the way.
    Fast,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    /// In bars of the mix; 0 for none.
    pub bars: f64,
    pub shape: FadeShape,
}

impl Fade {
    pub const NONE: Fade = Fade { bars: 0.0, shape: FadeShape::Equal };

    /// The gain `x` (0 to 1) of the way into a fade in.
    pub fn gain(self, x: f64) -> f32 {
        let x = x.clamp(0.0, 1.0) as f32;
        match self.shape {
            FadeShape::Line => x,
            FadeShape::Equal => (x * std::f32::consts::FRAC_PI_2).sin(),
            FadeShape::Fast => 1.0 - (1.0 - x) * (1.0 - x),
        }
    }
}

/// Which stretch of its song a clip plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Span {
    /// From bar to bar of its map (the end not included).
    Bars(u32, u32),
    /// Free seconds, for a song without a grid.
    Seconds(f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SongClip {
    pub path: String,
    pub artist: String,
    pub title: String,
    pub span: Span,
    /// The mix bar it starts at; fractions are nudges off the grid.
    pub at: f64,
    /// Bits of [`ALL`]: which parts sound.
    pub stems: u8,
    pub gain_db: f32,
    pub fade_in: Fade,
    pub fade_out: Fade,
    /// Played at the mix's tempo; else at its own speed.
    pub matched: bool,
    /// Keeps its pitch when its tempo is matched.
    pub key_lock: bool,
    pub shift: i8,
    /// Low, mid and high in dB over clip bars (0 at the clip's start); empty for flat.
    pub eq: [Vec<Point>; 3],
    /// -1 (low pass shut) to 1 (high pass shut), 0 open; over clip bars.
    pub filter: Vec<Point>,
    /// How many times the span plays; 1 for once.
    pub loops: u32,
    pub reverse: bool,
}

impl SongClip {
    pub fn new(path: &str, artist: &str, title: &str, span: Span, at: f64) -> Self {
        SongClip {
            path: path.into(),
            artist: artist.into(),
            title: title.into(),
            span,
            at,
            stems: ALL,
            gain_db: 0.0,
            fade_in: Fade::NONE,
            fade_out: Fade::NONE,
            matched: true,
            key_lock: true,
            shift: 0,
            eq: [Vec::new(), Vec::new(), Vec::new()],
            filter: Vec::new(),
            loops: 1,
            reverse: false,
        }
    }
}

/// The effects a clip can lay over a lane or the master, each with an amount line (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// A beat-timed echo; the amount is how much is sent into it.
    Echo,
    /// The input cut while its echo rings on: the way out of a song.
    EchoOut,
    /// The amount is the sweep: below 0.5 a low pass closes, above a high pass.
    Filter,
    /// Rising noise for a build.
    Noise,
    /// The first slice repeated, shorter as the amount grows.
    Roll,
    /// A record slowing to a stop.
    Brake,
    /// Silence on the off beats as the amount grows: a cut on the beat.
    Gate,
}

pub const EFFECTS: [Effect; 7] =
    [Effect::Echo, Effect::EchoOut, Effect::Filter, Effect::Noise, Effect::Roll, Effect::Brake, Effect::Gate];

impl Effect {
    pub fn name(self) -> &'static str {
        match self {
            Effect::Echo => "echo",
            Effect::EchoOut => "echo out",
            Effect::Filter => "filter",
            Effect::Noise => "noise",
            Effect::Roll => "roll",
            Effect::Brake => "brake",
            Effect::Gate => "gate",
        }
    }

    fn from_name(s: &str) -> Option<Self> {
        EFFECTS.into_iter().find(|e| e.name() == s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffectClip {
    pub effect: Effect,
    pub at: f64,
    pub bars: f64,
    /// Over clip bars, 0 to 1.
    pub amount: Vec<Point>,
    /// The beat length an echo, roll or gate works in: 1 is a beat, 0.5 half of one.
    pub beats: f32,
    /// How long an echo rings on, 0 to 0.95.
    pub feedback: f32,
}

/// The usual DJ moves as ready effect clips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    EchoOut,
    FilterSweep,
    Riser,
    Roll,
    Brake,
    Cut,
}

impl Move {
    /// The move as an effect clip from `at`, `bars` long.
    pub fn clip(self, at: f64, bars: f64) -> EffectClip {
        let p = |bar: f64, value: f32, shape: Shape| Point { bar, value, shape };
        let (effect, amount, beats, feedback) = match self {
            Move::EchoOut => (Effect::EchoOut, vec![p(0.0, 1.0, Shape::Step)], 0.75, 0.6),
            Move::FilterSweep => {
                (Effect::Filter, vec![p(0.0, 0.5, Shape::Curve), p(bars, 0.95, Shape::Step)], 1.0, 0.0)
            }
            Move::Riser => (Effect::Noise, vec![p(0.0, 0.0, Shape::Curve), p(bars, 0.8, Shape::Step)], 1.0, 0.0),
            Move::Roll => (Effect::Roll, vec![p(0.0, 0.0, Shape::Step), p(bars * 0.5, 0.5, Shape::Step)], 1.0, 0.0),
            Move::Brake => (Effect::Brake, vec![p(0.0, 1.0, Shape::Step)], 1.0, 0.0),
            Move::Cut => (Effect::Gate, vec![p(0.0, 1.0, Shape::Step)], 0.5, 0.0),
        };
        EffectClip { effect, at, bars, amount, beats, feedback }
    }
}

/// Where a sample comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// Sound `sound` of the engine's kit `kit`.
    Kit(usize, usize),
    File(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SampleClip {
    pub sound: Sound,
    pub at: f64,
    pub gain_db: f32,
    pub pitch: f32,
    /// Beats between hits; 0 plays once.
    pub every: f32,
    pub times: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Song(SongClip),
    Effect(EffectClip),
    Sample(SampleClip),
}

impl Clip {
    pub fn at(&self) -> f64 {
        match self {
            Clip::Song(c) => c.at,
            Clip::Effect(c) => c.at,
            Clip::Sample(c) => c.at,
        }
    }

    fn at_mut(&mut self) -> &mut f64 {
        match self {
            Clip::Song(c) => &mut c.at,
            Clip::Effect(c) => &mut c.at,
            Clip::Sample(c) => &mut c.at,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lane {
    pub name: String,
    pub gain_db: f32,
    pub mute: bool,
    pub clips: Vec<Clip>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub bar: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    pub name: String,
    pub notes: String,
    /// Frames a second it renders at.
    pub rate: u32,
    /// The master tempo over mix bars.
    pub tempo: Vec<Point>,
    pub lanes: Vec<Lane>,
    /// Effects over the whole mix.
    pub master: Vec<EffectClip>,
    pub markers: Vec<Marker>,
    /// The builders' choices follow it.
    pub seed: u64,
}

impl Mix {
    pub fn new(name: &str, bpm: f32) -> Self {
        Mix {
            name: name.into(),
            notes: String::new(),
            rate: 44_100,
            tempo: vec![Point { bar: 0.0, value: bpm, shape: Shape::Step }],
            lanes: Vec::new(),
            master: Vec::new(),
            markers: Vec::new(),
            seed: 1,
        }
    }

    pub fn bpm_at(&self, bar: f64) -> f64 {
        f64::from(value_at(&self.tempo, bar, 120.0)).max(20.0)
    }

    /// Seconds from the mix's start to `bar`, the tempo line integrated exactly (steps, lines; curves in steps).
    pub fn seconds(&self, bar: f64) -> f64 {
        let mut t = 0.0;
        let mut b = 0.0;
        let mut i = 0;
        while b < bar {
            let next = self.tempo.iter().map(|p| p.bar).find(|&x| x > b).unwrap_or(f64::INFINITY).min(bar);
            let point = self.tempo.iter().rposition(|p| p.bar <= b);
            let shape = point.map_or(Shape::Step, |k| self.tempo[k].shape);
            let (u, v) = (self.bpm_at(b), self.bpm_at(next - 1e-12));
            t += match shape {
                Shape::Line if (u - v).abs() > 1e-9 && next.is_finite() => 240.0 * (next - b) / (v - u) * (v / u).ln(),
                Shape::Curve => {
                    let steps = 64;
                    let w = (next - b) / f64::from(steps);
                    (0..steps).map(|k| 240.0 * w / self.bpm_at(b + w * (f64::from(k) + 0.5))).sum()
                }
                _ => 240.0 * (next - b) / u,
            };
            b = next;
            i += 1;
            if i > 100_000 {
                break;
            }
        }
        t
    }

    /// The frame `bar` starts at, rounded the same way everywhere so clips that meet on a bar meet on a frame.
    pub fn frame(&self, bar: f64) -> i64 {
        (self.seconds(bar) * f64::from(self.rate)).round() as i64
    }

    /// The bar at `seconds`, by halving.
    pub fn bar_at(&self, seconds: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, 1.0);
        while self.seconds(hi) < seconds && hi < 1e6 {
            hi *= 2.0;
        }
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if self.seconds(mid) < seconds {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }

    /// Where the last clip ends, in bars.
    pub fn bars(&self, length: &dyn Fn(&SongClip) -> f64) -> f64 {
        let lanes = self.lanes.iter().flat_map(|l| &l.clips).map(|c| match c {
            Clip::Song(s) => s.at + length(s),
            Clip::Effect(e) => e.at + e.bars,
            Clip::Sample(s) => s.at + f64::from(s.every) * f64::from(s.times.max(1)) / 4.0 + 1.0,
        });
        lanes.chain(self.master.iter().map(|e| e.at + e.bars)).fold(0.0, f64::max)
    }
}

/// The key a song's clip sounds in after its shift.
pub fn shifted(key: Option<Key>, shift: i8) -> Option<Key> {
    key.map(|k| k.transpose(i32::from(shift)))
}

/// Where an edit lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At {
    pub mix: usize,
    pub lane: usize,
    pub clip: usize,
}

/// All mixes, with undo and redo as sets have.
#[derive(Clone, Debug, Default)]
pub struct Mixes {
    pub mixes: Vec<Mix>,
    undo: Vec<Vec<Mix>>,
    redo: Vec<Vec<Mix>>,
}

const UNDO_STEPS: usize = 64;

/// Snaps a bar to the nearest beat (a quarter bar).
pub fn snap(bar: f64) -> f64 {
    (bar * 4.0).round() / 4.0
}

impl Mixes {
    fn change<R>(&mut self, f: impl FnOnce(&mut Vec<Mix>) -> R) -> R {
        self.undo.push(self.mixes.clone());
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
        f(&mut self.mixes)
    }

    pub fn undo(&mut self) -> bool {
        let Some(m) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.mixes, m));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(m) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.mixes, m));
        true
    }

    /// Adds a made mix (a builder's), as one step.
    pub fn add(&mut self, mix: Mix) -> usize {
        self.change(|m| {
            m.push(mix);
            m.len() - 1
        })
    }

    pub fn new_mix(&mut self, name: &str, bpm: f32) -> usize {
        self.add(Mix::new(name, bpm))
    }

    pub fn delete(&mut self, mix: usize) {
        self.change(|m| {
            m.remove(mix);
        });
    }

    pub fn duplicate(&mut self, mix: usize) -> usize {
        self.change(|m| {
            let mut c = m[mix].clone();
            c.name.push_str(" (copy)");
            m.push(c);
            m.len() - 1
        })
    }

    pub fn rename(&mut self, mix: usize, name: &str) {
        self.change(|m| m[mix].name = name.into());
    }

    /// Changes anything of a mix as one undoable step: notes, rate, seed.
    pub fn edit(&mut self, mix: usize, f: impl FnOnce(&mut Mix)) {
        self.change(|m| f(&mut m[mix]));
    }

    pub fn set_tempo(&mut self, mix: usize, tempo: Vec<Point>) {
        self.change(|m| m[mix].tempo = tempo);
    }

    pub fn add_lane(&mut self, mix: usize, name: &str) -> usize {
        self.change(|m| {
            m[mix].lanes.push(Lane { name: name.into(), ..Lane::default() });
            m[mix].lanes.len() - 1
        })
    }

    pub fn remove_lane(&mut self, mix: usize, lane: usize) {
        self.change(|m| {
            m[mix].lanes.remove(lane);
        });
    }

    pub fn set_lane(&mut self, mix: usize, lane: usize, gain_db: f32, mute: bool) {
        self.change(|m| {
            let l = &mut m[mix].lanes[lane];
            (l.gain_db, l.mute) = (gain_db, mute);
        });
    }

    pub fn add_clip(&mut self, mix: usize, lane: usize, clip: Clip) -> At {
        self.change(|m| {
            let clips = &mut m[mix].lanes[lane].clips;
            clips.push(clip);
            At { mix, lane, clip: clips.len() - 1 }
        })
    }

    pub fn remove_clip(&mut self, at: At) {
        self.change(|m| {
            m[at.mix].lanes[at.lane].clips.remove(at.clip);
        });
    }

    /// Moves a clip to `bar` of `lane`, snapped to the beat unless `free`.
    pub fn move_clip(&mut self, at: At, lane: usize, bar: f64, free: bool) -> At {
        self.change(|m| {
            let mut c = m[at.mix].lanes[at.lane].clips.remove(at.clip);
            *c.at_mut() = if free { bar.max(0.0) } else { snap(bar.max(0.0)) };
            let clips = &mut m[at.mix].lanes[lane].clips;
            clips.push(c);
            At { mix: at.mix, lane, clip: clips.len() - 1 }
        })
    }

    /// Nudges a clip off the grid by `bars` (a sixteenth of a beat is 1/64).
    pub fn nudge(&mut self, at: At, bars: f64) {
        self.change(|m| {
            let a = m[at.mix].lanes[at.lane].clips[at.clip].at_mut();
            *a = (*a + bars).max(0.0);
        });
    }

    /// Changes anything of a song clip as one step; false when the clip is not a song.
    pub fn edit_song(&mut self, at: At, f: impl FnOnce(&mut SongClip)) -> bool {
        if !matches!(self.mixes[at.mix].lanes[at.lane].clips[at.clip], Clip::Song(_)) {
            return false;
        }
        self.change(|m| {
            if let Clip::Song(s) = &mut m[at.mix].lanes[at.lane].clips[at.clip] {
                f(s);
            }
        });
        true
    }

    pub fn edit_effect(&mut self, at: At, f: impl FnOnce(&mut EffectClip)) -> bool {
        if !matches!(self.mixes[at.mix].lanes[at.lane].clips[at.clip], Clip::Effect(_)) {
            return false;
        }
        self.change(|m| {
            if let Clip::Effect(e) = &mut m[at.mix].lanes[at.lane].clips[at.clip] {
                f(e);
            }
        });
        true
    }

    pub fn edit_sample(&mut self, at: At, f: impl FnOnce(&mut SampleClip)) -> bool {
        if !matches!(self.mixes[at.mix].lanes[at.lane].clips[at.clip], Clip::Sample(_)) {
            return false;
        }
        self.change(|m| {
            if let Clip::Sample(s) = &mut m[at.mix].lanes[at.lane].clips[at.clip] {
                f(s);
            }
        });
        true
    }

    /// Splits a song clip at mix `bar` into two that play on as one.
    pub fn split(&mut self, at: At, bar: f64) -> bool {
        let Clip::Song(s) = &self.mixes[at.mix].lanes[at.lane].clips[at.clip] else { return false };
        let Span::Bars(from, to) = s.span else { return false };
        let cut = (bar - s.at).round();
        if s.loops != 1 || s.reverse || !s.matched || cut <= 0.0 || from + cut as u32 >= to {
            return false;
        }
        let mid = from + cut as u32;
        self.change(|m| {
            let clips = &mut m[at.mix].lanes[at.lane].clips;
            let Clip::Song(a) = &mut clips[at.clip] else { return };
            let mut b = a.clone();
            a.span = Span::Bars(from, mid);
            a.fade_out = Fade::NONE;
            b.span = Span::Bars(mid, to);
            b.at = a.at + cut;
            b.fade_in = Fade::NONE;
            clips.insert(at.clip + 1, Clip::Song(b));
        });
        true
    }

    pub fn add_master(&mut self, mix: usize, e: EffectClip) -> usize {
        self.change(|m| {
            m[mix].master.push(e);
            m[mix].master.len() - 1
        })
    }

    pub fn remove_master(&mut self, mix: usize, i: usize) {
        self.change(|m| {
            m[mix].master.remove(i);
        });
    }

    pub fn add_marker(&mut self, mix: usize, bar: f64, text: &str) {
        self.change(|m| {
            m[mix].markers.push(Marker { bar, text: text.into() });
            m[mix].markers.sort_by(|a, b| a.bar.total_cmp(&b.bar));
        });
    }

    pub fn remove_marker(&mut self, mix: usize, i: usize) {
        self.change(|m| {
            m[mix].markers.remove(i);
        });
    }

    /// Points each song clip whose file is gone at the library's file of the same artist and title.
    pub fn relink(&mut self, pool: &[super::set::Pick]) -> usize {
        let mut found = Vec::new();
        for (mi, m) in self.mixes.iter().enumerate() {
            for (li, l) in m.lanes.iter().enumerate() {
                for (ci, c) in l.clips.iter().enumerate() {
                    let Clip::Song(s) = c else { continue };
                    if std::path::Path::new(&s.path).is_file() {
                        continue;
                    }
                    let song = super::set::Song::new(&s.path, &s.artist, &s.title);
                    if let Some(p) = super::set::find(&song, pool).filter(|&p| pool[p].song.path != s.path) {
                        found.push((mi, li, ci, pool[p].song.path.clone()));
                    }
                }
            }
        }
        if found.is_empty() {
            return 0;
        }
        let n = found.len();
        self.change(|m| {
            for (mi, li, ci, path) in found {
                if let Clip::Song(s) = &mut m[mi].lanes[li].clips[ci] {
                    s.path = path;
                }
            }
        });
        n
    }
}

// ---------------------------------------------------------------- kept as text

const VERSION: u32 = 1;

fn line(points: &[Point]) -> String {
    points.iter().map(|p| format!("{}:{}:{}", p.bar, p.value, p.shape.letter())).collect::<Vec<_>>().join(",")
}

fn read_line(s: &str) -> Vec<Point> {
    s.split(',')
        .filter_map(|p| {
            let mut f = p.split(':');
            let bar = f.next()?.parse().ok()?;
            let value = f.next()?.parse().ok()?;
            let shape = Shape::from_letter(f.next()?.chars().next()?);
            Some(Point { bar, value, shape })
        })
        .collect()
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

fn fade(f: Fade) -> String {
    let s = match f.shape {
        FadeShape::Line => 'l',
        FadeShape::Equal => 'e',
        FadeShape::Fast => 'f',
    };
    format!("{}:{s}", f.bars)
}

fn read_fade(s: &str) -> Fade {
    let (bars, shape) = s.split_once(':').unwrap_or((s, "e"));
    let shape = match shape {
        "l" => FadeShape::Line,
        "f" => FadeShape::Fast,
        _ => FadeShape::Equal,
    };
    Fade { bars: bars.parse().unwrap_or(0.0), shape }
}

fn effect_fields(e: &EffectClip) -> String {
    format!("{}\t{}\t{}\t{}\t{}\t{}", e.effect.name(), e.at, e.bars, line(&e.amount), e.beats, e.feedback)
}

fn read_effect(f: &[&str]) -> Option<EffectClip> {
    Some(EffectClip {
        effect: Effect::from_name(f.first()?)?,
        at: f.get(1)?.parse().ok()?,
        bars: f.get(2)?.parse().ok()?,
        amount: read_line(f.get(3)?),
        beats: f.get(4)?.parse().ok()?,
        feedback: f.get(5)?.parse().ok()?,
    })
}

/// The mixes as text: a version line, then a line per mix, lane, clip, effect and marker.
pub fn write(mixes: &[Mix]) -> String {
    let mut s = format!("djsugar-mixes {VERSION}\n");
    for m in mixes {
        s += &format!(
            "mix\t{}\t{}\t{}\t{}\t{}\n",
            clean(&m.name),
            m.notes.replace('\n', "\\n"),
            m.rate,
            line(&m.tempo),
            m.seed
        );
        for e in &m.master {
            s += &format!("master\t{}\n", effect_fields(e));
        }
        for k in &m.markers {
            s += &format!("marker\t{}\t{}\n", k.bar, clean(&k.text));
        }
        for l in &m.lanes {
            s += &format!("lane\t{}\t{}\t{}\n", clean(&l.name), l.gain_db, u8::from(l.mute));
            for c in &l.clips {
                s += &match c {
                    Clip::Song(c) => {
                        let span = match c.span {
                            Span::Bars(a, b) => format!("b{a}-{b}"),
                            Span::Seconds(a, b) => format!("s{a}-{b}"),
                        };
                        let flags = format!("{}{}{}", u8::from(c.matched), u8::from(c.key_lock), u8::from(c.reverse));
                        format!(
                            "song\t{}\t{}\t{}\t{span}\t{}\t{}\t{}\t{}\t{}\t{flags}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                            clean(&c.path),
                            clean(&c.artist),
                            clean(&c.title),
                            c.at,
                            c.stems,
                            c.gain_db,
                            fade(c.fade_in),
                            fade(c.fade_out),
                            c.shift,
                            c.loops,
                            line(&c.eq[0]),
                            line(&c.eq[1]),
                            line(&c.eq[2]),
                            line(&c.filter)
                        )
                    }
                    Clip::Effect(e) => format!("fx\t{}\n", effect_fields(e)),
                    Clip::Sample(p) => {
                        let sound = match &p.sound {
                            Sound::Kit(k, n) => format!("kit:{k}:{n}"),
                            Sound::File(f) => format!("file:{}", clean(f)),
                        };
                        format!("sample\t{sound}\t{}\t{}\t{}\t{}\t{}\n", p.at, p.gain_db, p.pitch, p.every, p.times)
                    }
                };
            }
        }
    }
    s
}

fn read_song(f: &[&str]) -> Option<SongClip> {
    let span = f.get(3)?;
    let (a, b) = span[1..].split_once('-')?;
    let span = if span.starts_with('b') {
        Span::Bars(a.parse().ok()?, b.parse().ok()?)
    } else {
        Span::Seconds(a.parse().ok()?, b.parse().ok()?)
    };
    let flags: Vec<bool> = f.get(9)?.chars().map(|c| c == '1').collect();
    Some(SongClip {
        path: f[0].into(),
        artist: f.get(1)?.to_string(),
        title: f.get(2)?.to_string(),
        span,
        at: f.get(4)?.parse().ok()?,
        stems: f.get(5)?.parse().ok()?,
        gain_db: f.get(6)?.parse().ok()?,
        fade_in: read_fade(f.get(7)?),
        fade_out: read_fade(f.get(8)?),
        matched: *flags.first()?,
        key_lock: *flags.get(1)?,
        reverse: *flags.get(2)?,
        shift: f.get(10)?.parse().ok()?,
        loops: f.get(11)?.parse().ok()?,
        eq: [read_line(f.get(12)?), read_line(f.get(13)?), read_line(f.get(14)?)],
        filter: read_line(f.get(15)?),
    })
}

/// Mixes from [`write()`]'s text; lines it does not know are skipped, so a newer file opens as far as it can.
pub fn read(text: &str) -> Vec<Mix> {
    let mut out: Vec<Mix> = Vec::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let (kind, rest) = (f[0], &f[1..]);
        if kind == "mix" && rest.len() >= 5 {
            let mut m = Mix::new(rest[0], 120.0);
            m.notes = rest[1].replace("\\n", "\n");
            m.rate = rest[2].parse().ok().filter(|r| (8_000..=384_000).contains(r)).unwrap_or(44_100);
            m.tempo = read_line(rest[3]);
            m.seed = rest[4].parse().unwrap_or(1);
            out.push(m);
            continue;
        }
        let Some(m) = out.last_mut() else { continue };
        match kind {
            "master" => m.master.extend(read_effect(rest)),
            "marker" if rest.len() >= 2 => {
                m.markers.push(Marker { bar: rest[0].parse().unwrap_or(0.0), text: rest[1].into() })
            }
            "lane" if rest.len() >= 3 => m.lanes.push(Lane {
                name: rest[0].into(),
                gain_db: rest[1].parse().unwrap_or(0.0),
                mute: rest[2] == "1",
                clips: Vec::new(),
            }),
            _ => {
                let Some(lane) = m.lanes.last_mut() else { continue };
                let clip = match kind {
                    "song" => read_song(rest).map(Clip::Song),
                    "fx" => read_effect(rest).map(Clip::Effect),
                    "sample" if rest.len() >= 6 => {
                        let sound = match rest[0].split(':').collect::<Vec<_>>()[..] {
                            ["kit", k, n] => Sound::Kit(k.parse().unwrap_or(0), n.parse().unwrap_or(0)),
                            _ => Sound::File(rest[0].strip_prefix("file:").unwrap_or(rest[0]).into()),
                        };
                        Some(Clip::Sample(SampleClip {
                            sound,
                            at: rest[1].parse().unwrap_or(0.0),
                            gain_db: rest[2].parse().unwrap_or(0.0),
                            pitch: rest[3].parse().unwrap_or(0.0),
                            every: rest[4].parse().unwrap_or(0.0),
                            times: rest[5].parse().unwrap_or(1),
                        }))
                    }
                    _ => None,
                };
                lane.clips.extend(clip);
            }
        }
    }
    out.truncate(MOST_MIXES);
    out.iter_mut().for_each(bound);
    out
}

const MOST_MIXES: usize = 1_000;
const MOST_BARS: f64 = 100_000.0;

/// A number from the file, finite and within `lo..=hi`; `or` when it is not a number at all.
fn num(v: f64, lo: f64, hi: f64, or: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { or }
}

fn bound_line(points: &mut Vec<Point>, lo: f32, hi: f32) {
    points.truncate(4_096);
    for p in points.iter_mut() {
        p.bar = num(p.bar, 0.0, MOST_BARS, 0.0);
        p.value = num(f64::from(p.value), f64::from(lo), f64::from(hi), f64::from(lo)) as f32;
    }
    points.sort_by(|a, b| a.bar.total_cmp(&b.bar));
}

fn bound_effect(e: &mut EffectClip) {
    e.at = num(e.at, 0.0, MOST_BARS, 0.0);
    e.bars = num(e.bars, 0.25, MOST_BARS, 1.0);
    e.beats = num(f64::from(e.beats), 1.0 / 64.0, 64.0, 1.0) as f32;
    e.feedback = num(f64::from(e.feedback), 0.0, 1.0, 0.0) as f32;
    bound_line(&mut e.amount, -1.0, 1.0);
}

/// Bounds what a damaged or hand-edited file gave, so no length, count or division taken from it can be
/// zero, negative, endless or not a number.
fn bound(m: &mut Mix) {
    bound_line(&mut m.tempo, 20.0, 999.0);
    if m.tempo.is_empty() {
        m.tempo = Mix::new("", 120.0).tempo;
    }
    m.master.truncate(1_024);
    m.master.iter_mut().for_each(bound_effect);
    m.markers.truncate(4_096);
    for k in &mut m.markers {
        k.bar = num(k.bar, 0.0, MOST_BARS, 0.0);
    }
    m.lanes.truncate(256);
    for l in &mut m.lanes {
        l.gain_db = num(f64::from(l.gain_db), -96.0, 24.0, 0.0) as f32;
        l.clips.truncate(8_192);
        for c in &mut l.clips {
            match c {
                Clip::Song(c) => {
                    c.span = match c.span {
                        Span::Bars(a, b) => {
                            let a = a.min(MOST_BARS as u32);
                            Span::Bars(a, b.clamp(a + 1, MOST_BARS as u32 + 1))
                        }
                        Span::Seconds(a, b) => {
                            let a = num(a, 0.0, 86_400.0, 0.0);
                            Span::Seconds(a, num(b, a + 1.0, a + 86_400.0, a + 1.0))
                        }
                    };
                    c.at = num(c.at, 0.0, MOST_BARS, 0.0);
                    c.gain_db = num(f64::from(c.gain_db), -96.0, 24.0, 0.0) as f32;
                    for f in [&mut c.fade_in, &mut c.fade_out] {
                        f.bars = num(f.bars, 0.0, 256.0, 0.0);
                    }
                    c.loops = c.loops.clamp(1, 256);
                    for e in &mut c.eq {
                        bound_line(e, -96.0, 24.0);
                    }
                    bound_line(&mut c.filter, -1.0, 1.0);
                }
                Clip::Effect(e) => bound_effect(e),
                Clip::Sample(p) => {
                    p.at = num(p.at, 0.0, MOST_BARS, 0.0);
                    p.gain_db = num(f64::from(p.gain_db), -96.0, 24.0, 0.0) as f32;
                    p.pitch = num(f64::from(p.pitch), -48.0, 48.0, 0.0) as f32;
                    p.every = num(f64::from(p.every), 0.0, 1_024.0, 0.0) as f32;
                    p.times = p.times.clamp(1, 256);
                }
            }
        }
    }
}

fn kept_path() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("mixes.txt"))
}

/// The kept mixes, beside the sets.
pub fn load() -> Mixes {
    let mixes = kept_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| read(&t)).unwrap_or_default();
    Mixes { mixes, ..Mixes::default() }
}

pub fn save(mixes: &Mixes) {
    let Some(p) = kept_path() else { return };
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, write(&mixes.mixes)).is_ok() {
        let _ = std::fs::rename(tmp, p);
    }
}

#[cfg(test)]
pub(crate) mod tests;
