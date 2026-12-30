//! Mixes: mashups and ready mixes as projects. A timeline in bars against one master tempo that may change along
//! it, holding lanes of song, effect and sample clips. Headless: the Prepare view draws it, `render` plays it.

pub mod build;
pub mod bundle;
pub mod check;
pub mod export;
pub mod fx;
pub mod import;
pub mod live;
pub mod mash;
pub mod render;

use djsugar_engine::AVAILABLE_EFFECTS;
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
    /// The other deck controls it moves over clip bars: fader, kills, stems, pitch.
    pub autos: Vec<Auto>,
    /// What the DJ does to the record over clip bars: jumps, loops, rolls, scratches, spins and brakes.
    pub actions: Vec<Action>,
}

/// A deck control a song clip moves, beside its EQ and filter lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// The channel fader, 0 to 1.
    Volume,
    /// Band 0 (low), 1 (mid) or 2 (high) killed above 0.5.
    Kill(u8),
    /// The level of stem 0 to 3 (drums, bass, other, vocals), 0 to 2.
    Stem(u8),
    /// Semitones on top of the clip's shift.
    Pitch,
}

pub const CONTROLS: [Control; 9] = [
    Control::Volume,
    Control::Kill(0),
    Control::Kill(1),
    Control::Kill(2),
    Control::Stem(0),
    Control::Stem(1),
    Control::Stem(2),
    Control::Stem(3),
    Control::Pitch,
];

impl Control {
    pub fn name(self) -> String {
        match self {
            Control::Volume => "volume".into(),
            Control::Kill(b) => format!("kill{b}"),
            Control::Stem(n) => format!("stem{n}"),
            Control::Pitch => "pitch".into(),
        }
    }

    fn from_name(s: &str) -> Option<Self> {
        CONTROLS.into_iter().find(|c| c.name() == s)
    }

    /// The value with no points: a full fader, no kill, a full stem, no pitch.
    pub fn rest(self) -> f32 {
        match self {
            Control::Volume | Control::Stem(_) => 1.0,
            Control::Kill(_) | Control::Pitch => 0.0,
        }
    }

    pub fn range(self) -> (f32, f32) {
        match self {
            Control::Volume | Control::Kill(_) => (0.0, 1.0),
            Control::Stem(_) => (0.0, 2.0),
            Control::Pitch => (-12.0, 12.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Auto {
    pub control: Control,
    pub points: Vec<Point>,
}

/// What a hand does to the record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Play {
    /// To this second of the file, as a hot cue (its pad, when it is one) or a beat jump does.
    Jump { to: f64, cue: Option<u8> },
    /// A loop of `beats` held `bars`, then on from inside it.
    Loop { beats: f32, bars: f64 },
    /// A slip roll of `beats` held `bars`, then on where the song would have been.
    Roll { beats: f32, bars: f64 },
    /// Back and forth once a beat for `bars`, then on where the song would have been.
    Scratch { bars: f64 },
    /// Spun back to a stop over `bars`; silent after, until a jump.
    Backspin { bars: f64 },
    /// The motor off: slowed to a stop over `bars`; silent after, until a jump.
    Brake { bars: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Action {
    /// In clip bars.
    pub bar: f64,
    pub play: Play,
}

impl SongClip {
    /// The value of `control` at clip bar `bar`.
    pub fn auto(&self, control: Control, bar: f64) -> f32 {
        self.autos
            .iter()
            .find(|a| a.control == control)
            .map_or(control.rest(), |a| value_at(&a.points, bar, control.rest()))
    }

    /// The points of `control`, made empty when it has none yet.
    pub fn auto_mut(&mut self, control: Control) -> &mut Vec<Point> {
        let k = match self.autos.iter().position(|a| a.control == control) {
            Some(k) => k,
            None => {
                self.autos.push(Auto { control, points: Vec::new() });
                self.autos.len() - 1
            }
        };
        &mut self.autos[k].points
    }

    /// Puts an action at the beat nearest clip bar `bar`, in time order.
    pub fn act(&mut self, bar: f64, play: Play) {
        let bar = snap(bar.max(0.0));
        let k = self.actions.partition_point(|a| a.bar <= bar);
        self.actions.insert(k, Action { bar, play });
    }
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
            autos: Vec::new(),
            actions: Vec::new(),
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
    /// One of the decks' own effect units' effects, by its place in the engine's list; the amount is its meta knob.
    Unit(u8),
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
            Effect::Unit(n) => AVAILABLE_EFFECTS.get(usize::from(n)).copied().unwrap_or("effect"),
        }
    }

    /// Every effect the decks have, as a mix's effect.
    pub fn units() -> impl Iterator<Item = Effect> {
        (0..AVAILABLE_EFFECTS.len() as u8).map(Effect::Unit)
    }

    fn key(self) -> String {
        match self {
            Effect::Unit(_) => format!("unit:{}", self.name()),
            _ => self.name().into(),
        }
    }

    fn from_key(s: &str) -> Option<Self> {
        if let Some(n) = s.strip_prefix("unit:") {
            return AVAILABLE_EFFECTS.iter().position(|e| *e == n).map(|k| Effect::Unit(k as u8));
        }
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
    /// A unit effect's knobs (`parameter1` on), 0 to 1 over clip bars; empty leaves a knob at its default.
    pub params: Vec<Vec<Point>>,
    /// How much of the low, mid and high it takes, 0 to 1 over clip bars; empty takes the whole band.
    pub bands: [Vec<Point>; 3],
}

impl EffectClip {
    pub fn new(effect: Effect, at: f64, bars: f64) -> Self {
        EffectClip {
            effect,
            at,
            bars,
            amount: Vec::new(),
            beats: 1.0,
            feedback: 0.5,
            params: Vec::new(),
            bands: [Vec::new(), Vec::new(), Vec::new()],
        }
    }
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
        EffectClip { amount, beats, feedback, ..EffectClip::new(effect, at, bars) }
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
    /// -1 (side A) to 1 (side B) over mix bars; empty for the middle.
    pub crossfader: Vec<Point>,
    /// The crossfader side of each lane, by lane; a lane past the end is on neither.
    pub sides: Vec<Side>,
    /// Lights and video cued along the mix.
    pub hooks: Vec<Hook>,
}

/// Where a lane sits on the crossfader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Thru,
    A,
    B,
}

impl Side {
    /// Its gain with the crossfader at `x` (-1 to 1), at equal power.
    pub fn gain(self, x: f32) -> f32 {
        let x = x.clamp(-1.0, 1.0);
        match self {
            Side::Thru => 1.0,
            Side::A => ((x + 1.0) * std::f32::consts::FRAC_PI_4).cos(),
            Side::B => ((x + 1.0) * std::f32::consts::FRAC_PI_4).sin(),
        }
    }
}

/// What a hook cues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Lights,
    Video,
}

/// A scene, clip or look by its name, cued at a bar for the lights or the video to take.
#[derive(Clone, Debug, PartialEq)]
pub struct Hook {
    pub bar: f64,
    pub cue: Cue,
    pub name: String,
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
            crossfader: Vec::new(),
            sides: Vec::new(),
            hooks: Vec::new(),
        }
    }

    pub fn side(&self, lane: usize) -> Side {
        self.sides.get(lane).copied().unwrap_or_default()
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
            if lane < m[mix].sides.len() {
                m[mix].sides.remove(lane);
            }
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

    pub fn set_crossfader(&mut self, mix: usize, line: Vec<Point>) {
        self.change(|m| m[mix].crossfader = line);
    }

    pub fn set_side(&mut self, mix: usize, lane: usize, side: Side) {
        self.change(|m| {
            let sides = &mut m[mix].sides;
            if sides.len() <= lane {
                sides.resize(lane + 1, Side::Thru);
            }
            sides[lane] = side;
        });
    }

    pub fn add_hook(&mut self, mix: usize, bar: f64, cue: Cue, name: &str) {
        self.change(|m| {
            m[mix].hooks.push(Hook { bar: snap(bar.max(0.0)), cue, name: name.into() });
            m[mix].hooks.sort_by(|a, b| a.bar.total_cmp(&b.bar));
        });
    }

    pub fn remove_hook(&mut self, mix: usize, i: usize) {
        self.change(|m| {
            m[mix].hooks.remove(i);
        });
    }

    pub fn edit_master(&mut self, mix: usize, i: usize, f: impl FnOnce(&mut EffectClip)) {
        self.change(|m| f(&mut m[mix].master[i]));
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

/// 2 added deck controls, record actions, unit effects with knobs and band sends, the crossfader and hooks; a
/// version 1 file reads as it is, each of those empty.
pub const VERSION: u32 = 2;

/// The version a mixes file says it is, from its first line.
pub fn version(text: &str) -> Option<u32> {
    text.lines().next()?.strip_prefix("djsugar-mixes ")?.trim().parse().ok()
}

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
    let params = e.params.iter().map(|p| line(p)).collect::<Vec<_>>().join(";");
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{params}\t{}\t{}\t{}",
        e.effect.key(),
        e.at,
        e.bars,
        line(&e.amount),
        e.beats,
        e.feedback,
        line(&e.bands[0]),
        line(&e.bands[1]),
        line(&e.bands[2])
    )
}

fn play_fields(p: Play) -> String {
    match p {
        Play::Jump { to, cue } => format!("jump\t{to}\t{}", cue.map_or(-1, i32::from)),
        Play::Loop { beats, bars } => format!("loop\t{beats}\t{bars}"),
        Play::Roll { beats, bars } => format!("roll\t{beats}\t{bars}"),
        Play::Scratch { bars } => format!("scratch\t{bars}"),
        Play::Backspin { bars } => format!("backspin\t{bars}"),
        Play::Brake { bars } => format!("brake\t{bars}"),
    }
}

fn read_play(f: &[&str]) -> Option<Play> {
    let n = |k: usize| f.get(k).and_then(|x| x.parse::<f64>().ok());
    Some(match *f.first()? {
        "jump" => Play::Jump { to: n(1)?, cue: u8::try_from(n(2)? as i64).ok() },
        "loop" => Play::Loop { beats: n(1)? as f32, bars: n(2)? },
        "roll" => Play::Roll { beats: n(1)? as f32, bars: n(2)? },
        "scratch" => Play::Scratch { bars: n(1)? },
        "backspin" => Play::Backspin { bars: n(1)? },
        "brake" => Play::Brake { bars: n(1)? },
        _ => return None,
    })
}

fn side_letter(s: Side) -> char {
    match s {
        Side::Thru => 't',
        Side::A => 'a',
        Side::B => 'b',
    }
}

fn read_effect(f: &[&str]) -> Option<EffectClip> {
    let lines = |k: usize| f.get(k).map_or(Vec::new(), |x| read_line(x));
    Some(EffectClip {
        effect: Effect::from_key(f.first()?)?,
        at: f.get(1)?.parse().ok()?,
        bars: f.get(2)?.parse().ok()?,
        amount: read_line(f.get(3)?),
        beats: f.get(4)?.parse().ok()?,
        feedback: f.get(5)?.parse().ok()?,
        params: f.get(6).filter(|x| !x.is_empty()).map_or(Vec::new(), |x| x.split(';').map(read_line).collect()),
        bands: [lines(7), lines(8), lines(9)],
    })
}

/// The mixes as text: a version line, then a line per mix, lane, clip, effect and marker.
pub fn write(mixes: &[Mix]) -> String {
    let mut s = format!("djsugar-mixes {VERSION}\n");
    for m in mixes {
        s += &format!(
            "mix\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            clean(&m.name),
            m.notes.replace('\n', "\\n"),
            m.rate,
            line(&m.tempo),
            m.seed,
            line(&m.crossfader),
            m.sides.iter().map(|&x| side_letter(x)).collect::<String>()
        );
        for h in &m.hooks {
            let cue = if h.cue == Cue::Lights { "lights" } else { "video" };
            s += &format!("hook\t{}\t{cue}\t{}\n", h.bar, clean(&h.name));
        }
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
                        ) + &c
                            .autos
                            .iter()
                            .map(|a| format!("auto\t{}\t{}\n", a.control.name(), line(&a.points)))
                            .chain(c.actions.iter().map(|a| format!("act\t{}\t{}\n", a.bar, play_fields(a.play))))
                            .collect::<String>()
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
        autos: Vec::new(),
        actions: Vec::new(),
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
            m.crossfader = rest.get(5).map_or(Vec::new(), |x| read_line(x));
            m.sides = rest.get(6).map_or(Vec::new(), |x| {
                x.chars()
                    .map(|c| [Side::A, Side::B].into_iter().find(|&s| side_letter(s) == c).unwrap_or_default())
                    .collect()
            });
            out.push(m);
            continue;
        }
        let Some(m) = out.last_mut() else { continue };
        match kind {
            "master" => m.master.extend(read_effect(rest)),
            "hook" if rest.len() >= 3 => m.hooks.push(Hook {
                bar: rest[0].parse().unwrap_or(0.0),
                cue: if rest[1] == "video" { Cue::Video } else { Cue::Lights },
                name: rest[2].into(),
            }),
            "auto" | "act" => {
                let Some(Clip::Song(c)) = m.lanes.last_mut().and_then(|l| l.clips.last_mut()) else { continue };
                if kind == "auto" {
                    if let Some(control) = rest.first().and_then(|n| Control::from_name(n)) {
                        c.autos.push(Auto { control, points: rest.get(1).map_or(Vec::new(), |x| read_line(x)) });
                    }
                } else if let (Some(bar), Some(play)) =
                    (rest.first().and_then(|b| b.parse().ok()), read_play(&rest[1.min(rest.len())..]))
                {
                    c.actions.push(Action { bar, play });
                }
            }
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
    e.params.truncate(djsugar_engine::MAX_PARAMETERS);
    for p in e.params.iter_mut().chain(&mut e.bands) {
        bound_line(p, 0.0, 1.0);
    }
}

fn bound_play(p: &mut Play) {
    let bars = |b: &mut f64| *b = num(*b, 0.0, 256.0, 1.0);
    let beats = |b: &mut f32| *b = num(f64::from(*b), 1.0 / 32.0, 64.0, 1.0) as f32;
    match p {
        Play::Jump { to, .. } => *to = num(*to, 0.0, 86_400.0, 0.0),
        Play::Loop { beats: b, bars: n } | Play::Roll { beats: b, bars: n } => {
            beats(b);
            bars(n);
        }
        Play::Scratch { bars: n } | Play::Backspin { bars: n } | Play::Brake { bars: n } => bars(n),
    }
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
    bound_line(&mut m.crossfader, -1.0, 1.0);
    m.sides.truncate(256);
    m.hooks.truncate(4_096);
    for h in &mut m.hooks {
        h.bar = num(h.bar, 0.0, MOST_BARS, 0.0);
    }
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
                    c.autos.truncate(CONTROLS.len());
                    for a in &mut c.autos {
                        let (lo, hi) = a.control.range();
                        bound_line(&mut a.points, lo, hi);
                    }
                    c.actions.truncate(4_096);
                    for a in &mut c.actions {
                        a.bar = num(a.bar, 0.0, MOST_BARS, 0.0);
                        bound_play(&mut a.play);
                    }
                    c.actions.sort_by(|a, b| a.bar.total_cmp(&b.bar));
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

/// The extension of one mix kept as a file of its own.
pub const PROJECT: &str = "sugarmix";

/// Writes one mix as a project file of its own, whole before it shows.
pub fn save_project(mix: &Mix, path: &std::path::Path) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, write(std::slice::from_ref(mix))).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The mix in a project file, and a word when it was made by a newer app and opened only as far as this one can.
pub fn open_project(path: &std::path::Path) -> Result<(Mix, Option<String>), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let v = version(&text).ok_or_else(|| format!("{} is not a mix", path.display()))?;
    let mix = read(&text).into_iter().next().ok_or_else(|| format!("{} holds no mix", path.display()))?;
    let note = (v > VERSION).then(|| format!("made by a newer version ({v}); what this one does not know is left out"));
    Ok((mix, note))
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
