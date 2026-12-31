//! The Create view's project: a channel rack of instruments, patterns of steps and notes, a playlist of clips
//! over bars, and a mixer of strips. Plain data kept as JSON; `render` plays it on the studio engine.

pub mod arrange;
pub mod browse;
pub mod bundle;
pub mod export;
pub mod gear;
pub mod ideas;
pub mod join;
pub mod keys;
pub mod links;
pub mod listen;
pub mod live;
pub mod look;
pub mod midi;
pub mod presets;
pub mod render;
pub mod sound;
pub mod surface;
pub mod sync;
pub mod synths;
pub mod tools;

/// A channel's instrument knobs start at this place among its own (volume, pan and pitch before them).
pub const CHANNEL_KNOB: u8 = 8;

use djsugar_studio::param::{ParamId, STRIP_GAIN, STRIP_PAN, STRIP_SEND, Slot};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Ticks to a beat.
pub const PPQ: u32 = 96;
/// Ticks to a step of the rack: a sixteenth.
pub const STEP: u32 = PPQ / 4;
/// Undo keeps this many steps back.
const UNDO: usize = 64;

/// What sounds on a channel.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// One of the built-in drums, by its place in [`DRUMS`].
    Drum(u8),
    /// A synth of one shape (sine, saw, square, triangle), with its attack, release and glide (for slid notes) in milliseconds.
    Synth { wave: u8, attack: u16, release: u16, glide: u16 },
    /// The 808: one voice, a slid note gliding to its pitch.
    Bass808,
    /// A sound file, played at its own pitch on C5 (note 60), as edited (or cut into slices from C1 up).
    Sample(PathBuf, sound::Edit),
    /// One of the studio's ready-made sounds, by its place in its preset list.
    Preset(u16),
}

pub const DRUMS: [&str; 6] = ["Kick", "Snare", "Clap", "Hat", "Open hat", "Tom"];

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub sound: Sound,
    /// 0 to 1.
    pub volume: f32,
    /// -1 to 1.
    pub pan: f32,
    pub mute: bool,
    /// Heard alone, with any other soloed.
    pub solo: bool,
    /// The mixer strip it plays into; 0 is the master.
    pub strip: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub at: u32,
    pub len: u32,
    pub pitch: u8,
    pub vel: u8,
    /// Glides from the note before instead of starting anew.
    pub slide: bool,
    /// Kept but not played.
    pub mute: bool,
    /// How likely each pass plays it, in percent.
    pub chance: u8,
    /// Its own pan (-64 left to 63 right), fine pitch in cents and modulation (0 to 127).
    pub pan: i8,
    pub fine: i8,
    pub modulation: u8,
}

impl Note {
    /// A plain note: played every pass, centred, in tune.
    pub fn new(at: u32, len: u32, pitch: u8, vel: u8) -> Self {
        Note { at, len, pitch, vel, slide: false, mute: false, chance: 100, pan: 0, fine: 0, modulation: 0 }
    }
}

/// A pattern: per channel, its steps (velocity, 0 off) and its notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub name: String,
    pub steps: Vec<Vec<u8>>,
    pub notes: Vec<Vec<Note>>,
    /// Its length in steps.
    pub len: u32,
}

impl Pattern {
    fn new(name: String, channels: usize, len: u32) -> Self {
        Pattern { name, steps: vec![vec![0; len as usize]; channels], notes: vec![Vec::new(); channels], len }
    }

    /// The ticks it lasts: its steps, or further when a note runs past them.
    pub fn ticks(&self) -> u32 {
        let notes = self.notes.iter().flatten().map(|n| n.at + n.len).max().unwrap_or(0);
        (self.len * STEP).max(notes.div_ceil(PPQ * 4) * PPQ * 4)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Pattern(usize),
    /// A sound file from its start.
    Audio(PathBuf),
    /// A strip's volume over the clip, as (share of the clip, level) points.
    Automation {
        strip: usize,
        points: Vec<(f32, f32)>,
    },
    /// A special effect device fired over the clip, if armed for auto cues.
    Cue(usize),
}

/// A clip on the playlist, placed in steps.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub track: usize,
    pub at: u32,
    pub len: u32,
    pub kind: Kind,
    /// Steps into its pattern or sound it starts from, so a cut clip plays on from the cut.
    pub offset: u32,
    /// Of [`COLOURS`]; 0 takes its kind's own.
    pub colour: u8,
    /// Playing in the launcher now; not kept in the file.
    pub launched: bool,
    /// Audio only: fade in and out in steps, on a curve of [`CURVES`], played backwards, fitted to the tempo.
    pub fades: (u32, u32),
    pub curve: u8,
    pub reverse: bool,
    pub fit: bool,
    /// Audio only: every take recorded here, the one playing among them; a cut piece can play another.
    pub takes: Vec<PathBuf>,
}

impl Clip {
    pub fn new(track: usize, at: u32, len: u32, kind: Kind) -> Self {
        Clip {
            track,
            at,
            len,
            kind,
            offset: 0,
            colour: 0,
            launched: false,
            fades: (0, 0),
            curve: 0,
            reverse: false,
            fit: false,
            takes: Vec::new(),
        }
    }

    /// The take after the one playing, round to the first; true when there was another.
    pub fn next_take(&mut self) -> bool {
        let Kind::Audio(path) = &mut self.kind else { return false };
        let Some(i) = self.takes.iter().position(|t| t == path) else { return false };
        if self.takes.len() < 2 {
            return false;
        }
        *path = self.takes[(i + 1) % self.takes.len()].clone();
        true
    }

    /// Which take plays, from 1, and how many there are.
    pub fn take_of(&self) -> Option<(usize, usize)> {
        let Kind::Audio(path) = &self.kind else { return None };
        let i = self.takes.iter().position(|t| t == path)?;
        Some((i + 1, self.takes.len()))
    }

    /// Whether the clip plays its sound as it is, with no fade, reverse or fit.
    pub fn plain_audio(&self) -> bool {
        self.fades == (0, 0) && !self.reverse && !self.fit
    }

    /// The clip from `by` steps in on: it plays on from there, automation keeping the points after it.
    pub fn cut_front(&self, by: u32) -> Clip {
        let by = by.min(self.len.saturating_sub(1));
        let mut c = Clip { at: self.at + by, len: self.len - by, offset: self.offset + by, ..self.clone() };
        c.fades = (0, self.fades.1.min(c.len));
        if let Kind::Automation { points, .. } = &mut c.kind {
            let f = by as f32 / self.len.max(1) as f32;
            let level = level_at(points, f);
            points.retain(|q| q.0 > f);
            for q in points.iter_mut() {
                q.0 = (q.0 - f) / (1.0 - f);
            }
            points.insert(0, (0.0, level));
        }
        c
    }
}

/// The level of automation `points` at share `f` of the clip, drawn straight between them.
pub fn level_at(points: &[(f32, f32)], f: f32) -> f32 {
    let i = points.partition_point(|q| q.0 <= f);
    match (i.checked_sub(1).and_then(|k| points.get(k)), points.get(i)) {
        (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * (f - a.0) / (b.0 - a.0),
        (Some(a), _) => a.1,
        (None, Some(b)) => b.1,
        (None, None) => 0.5,
    }
}

/// The shapes a fade follows, and the gain each gives at share `t` of the way in.
pub const CURVES: [&str; 4] = ["LIN", "EXP", "LOG", "S"];

pub fn curve(kind: u8, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        1 => t * t,
        2 => t.sqrt(),
        3 => t * t * (3.0 - 2.0 * t),
        _ => t,
    }
}

/// The colours a clip can be given, after its kind's own.
pub const COLOURS: [u32; 9] = [0, 0xff6b6b, 0xffb35c, 0xf5e663, 0x9be38f, 0x5fd4c8, 0x7fb8ff, 0xb48cff, 0xff8fd0];

/// A named place on the playlist's ruler, in steps.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub at: u32,
    pub name: String,
}

/// One of the project's arrangements: its clips, markers and loop region, kept while another is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrangement {
    pub name: String,
    pub clips: Vec<Clip>,
    pub markers: Vec<Marker>,
    pub looped: Option<(u32, u32)>,
}

pub const INSERTS: [&str; 15] = [
    "Off", "Drive", "Filter", "Delay", "Reverb", "Chorus", "Comp", "Phaser", "Flanger", "Gate", "Limit", "Clip",
    "Width", "Punch", "EQ",
];

/// The most knobs an insert has.
pub const KNOBS: usize = 11;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insert {
    pub kind: u8,
    /// Each of the effect's knobs, 0 to 1 over its range.
    pub knobs: [f32; KNOBS],
}

impl Insert {
    /// Effect `kind` (of [`INSERTS`]) with its knobs where the effect starts them.
    pub fn new(kind: u8) -> Self {
        let mut knobs = [0.5; KNOBS];
        for (k, d) in knobs.iter_mut().zip(render::insert_descs(kind)) {
            *k = (d.default - d.min) / (d.max - d.min);
        }
        Insert { kind, knobs }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub name: String,
    pub volume: f32,
    pub pan: f32,
    pub mute: bool,
    /// Heard alone, with what plays into it.
    pub solo: bool,
    pub inserts: [Insert; 3],
    /// A send to another strip, by its place, and its level.
    pub send: Option<(usize, f32)>,
}

impl Strip {
    fn new(name: &str) -> Self {
        Strip {
            name: name.into(),
            volume: 0.8,
            pan: 0.0,
            mute: false,
            solo: false,
            inserts: [Insert::new(0); 3],
            send: None,
        }
    }
}

/// The scales the piano roll lights, as the steps of each from its root.
pub const SCALES: [(&str, &[u8]); 6] = [
    ("Chromatic", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    ("Major", &[0, 2, 4, 5, 7, 9, 11]),
    ("Minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("Dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("Pentatonic", &[0, 2, 4, 7, 9]),
    ("Blues", &[0, 3, 5, 6, 7, 10]),
];

/// The chords a tap stamps, as semitones over the note tapped.
pub const CHORDS: [(&str, &[u8]); 7] = [
    ("Note", &[0]),
    ("Major", &[0, 4, 7]),
    ("Minor", &[0, 3, 7]),
    ("7th", &[0, 4, 7, 10]),
    ("Maj7", &[0, 4, 7, 11]),
    ("Min7", &[0, 3, 7, 10]),
    ("Sus4", &[0, 5, 7]),
];

pub const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Whether `pitch` is in the scale `scale` over `root`.
pub fn in_scale(pitch: u8, root: u8, scale: usize) -> bool {
    SCALES[scale.min(SCALES.len() - 1)].1.contains(&((pitch + 12 - root % 12) % 12))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    pub bpm: f32,
    /// Beats to a bar, and the note a beat is.
    pub sig: (u8, u8),
    pub channels: Vec<Channel>,
    pub patterns: Vec<Pattern>,
    /// The open arrangement's clips, markers and loop region (start and end steps).
    pub clips: Vec<Clip>,
    pub markers: Vec<Marker>,
    pub looped: Option<(u32, u32)>,
    /// Every arrangement by name; the open one's slot holds nothing while it is out in the fields above.
    pub arrangements: Vec<Arrangement>,
    pub arrangement: usize,
    pub strips: Vec<Strip>,
    pub root: u8,
    pub scale: usize,
    /// The tempo lane: (step, bpm) points ramped between, from `bpm` at the start; and metre changes by step.
    pub tempo: Vec<(u32, f32)>,
    pub metre: Vec<(u32, (u8, u8))>,
}

/// Steps to a bar and to a beat of `sig`.
fn sizes(sig: (u8, u8)) -> (i64, i64) {
    let d = i64::from(sig.1.max(1));
    ((i64::from(sig.0) * 16 / d).max(1), (16 / d).max(1))
}

impl Default for Project {
    /// A beat to start from: four drums and a bass, one pattern on the playlist.
    fn default() -> Self {
        let drum = |n: u8, strip| Channel {
            name: DRUMS[n as usize].into(),
            sound: Sound::Drum(n),
            volume: 0.8,
            pan: 0.0,
            mute: false,
            solo: false,
            strip,
        };
        let channels = vec![
            drum(0, 1),
            drum(1, 1),
            drum(3, 1),
            drum(2, 1),
            Channel {
                name: "Bass".into(),
                sound: Sound::Synth { wave: 1, attack: 4, release: 80, glide: 80 },
                volume: 0.7,
                pan: 0.0,
                mute: false,
                solo: false,
                strip: 2,
            },
        ];
        let mut p = Pattern::new("Pattern 1".into(), channels.len(), 16);
        for i in (0..16).step_by(4) {
            p.steps[0][i] = 100;
        }
        p.steps[1][4] = 100;
        p.steps[1][12] = 100;
        for i in (2..16).step_by(4) {
            p.steps[2][i] = 80;
        }
        Project {
            name: "New beat".into(),
            bpm: 124.0,
            sig: (4, 4),
            channels,
            patterns: vec![p],
            clips: vec![Clip::new(0, 0, 16, Kind::Pattern(0))],
            markers: Vec::new(),
            looped: None,
            arrangements: vec![Arrangement { name: "Arrangement 1".into(), ..Arrangement::default() }],
            arrangement: 0,
            strips: vec![Strip::new("Master"), Strip::new("Drums"), Strip::new("Bass"), Strip::new("FX")],
            root: 0,
            scale: 2,
            tempo: Vec::new(),
            metre: Vec::new(),
        }
    }
}

/// The projects a new one starts from, by name.
pub const TEMPLATES: [&str; 4] = ["Empty", "Beat", "Trap", "House"];

/// A new project from template `n` of [`TEMPLATES`]: the beat's kick, snare, hat, clap and bass set apart.
pub fn template(n: usize) -> Project {
    let mut p = Project::default();
    if n == 1 {
        return p;
    }
    let pat = &mut p.patterns[0];
    pat.steps.iter_mut().for_each(|s| s.fill(0));
    match n {
        2 => {
            // Half time: the kick and 808 together, the snare on three, the hats rolling.
            (p.bpm, p.name) = (140.0, "New trap beat".into());
            for (i, v) in [(0, 110), (7, 90), (10, 100)] {
                pat.steps[0][i] = v;
            }
            pat.steps[1][8] = 110;
            for (i, v) in pat.steps[2].iter_mut().enumerate() {
                *v = if i % 4 == 0 { 90 } else { 60 };
            }
            for (at, pitch) in [(0, 36), (7, 36), (10, 39)] {
                pat.notes[4].push(Note::new(at * STEP, STEP * 3, pitch, 110));
            }
            p.channels[4] = Channel { name: "808".into(), sound: Sound::Bass808, ..p.channels[4].clone() };
        }
        3 => {
            // Four on the floor, the clap on two and four, the hats off the beat.
            (p.bpm, p.name) = (124.0, "New house track".into());
            for i in (0..16).step_by(4) {
                pat.steps[0][i] = 110;
                pat.steps[2][i + 2] = 90;
            }
            pat.steps[3][4] = 100;
            pat.steps[3][12] = 100;
        }
        _ => p.name = "New project".into(),
    }
    p
}

impl Project {
    /// Opens arrangement `n`, putting the open one away.
    pub fn open_arrangement(&mut self, n: usize) {
        if n >= self.arrangements.len() || n == self.arrangement {
            return;
        }
        let away = &mut self.arrangements[self.arrangement];
        away.clips = std::mem::take(&mut self.clips);
        away.markers = std::mem::take(&mut self.markers);
        away.looped = self.looped.take();
        self.arrangement = n;
        let open = &mut self.arrangements[n];
        self.clips = std::mem::take(&mut open.clips);
        self.markers = std::mem::take(&mut open.markers);
        self.looped = open.looped.take();
    }

    /// A new empty arrangement, opened.
    pub fn add_arrangement(&mut self) -> usize {
        let n = self.arrangements.len();
        self.arrangements.push(Arrangement { name: format!("Arrangement {}", n + 1), ..Arrangement::default() });
        self.open_arrangement(n);
        n
    }

    /// A marker put at `at`, named by its order; one already there is taken away instead.
    pub fn toggle_marker(&mut self, at: u32) {
        if let Some(i) = self.markers.iter().position(|m| m.at == at) {
            self.markers.remove(i);
            return;
        }
        let i = self.markers.partition_point(|m| m.at < at);
        self.markers.insert(i, Marker { at, name: String::new() });
        for (k, m) in self.markers.iter_mut().enumerate() {
            if m.name.is_empty() || m.name.starts_with("Marker ") {
                m.name = format!("Marker {}", k + 1);
            }
        }
    }

    /// Steps to a bar.
    pub fn bar_steps(&self) -> u32 {
        u32::from(self.sig.0) * 16 / u32::from(self.sig.1.max(1))
    }

    pub fn add_channel(&mut self, name: &str, sound: Sound) -> usize {
        self.channels.push(Channel {
            name: name.into(),
            sound,
            volume: 0.8,
            pan: 0.0,
            mute: false,
            solo: false,
            strip: 0,
        });
        for p in &mut self.patterns {
            p.steps.push(vec![0; p.len as usize]);
            p.notes.push(Vec::new());
        }
        self.channels.len() - 1
    }

    pub fn remove_channel(&mut self, c: usize) {
        if c < self.channels.len() && self.channels.len() > 1 {
            self.channels.remove(c);
            for p in &mut self.patterns {
                p.steps.remove(c);
                p.notes.remove(c);
            }
        }
    }

    pub fn add_pattern(&mut self) -> usize {
        let n = self.patterns.len();
        self.patterns.push(Pattern::new(format!("Pattern {}", n + 1), self.channels.len(), 16));
        n
    }

    pub fn clone_pattern(&mut self, i: usize) -> usize {
        let mut p = self.patterns[i].clone();
        p.name = format!("{} copy", p.name);
        self.patterns.push(p);
        self.patterns.len() - 1
    }

    /// A knob set from a learned control, 0 to 1 over its travel. Ids name places in this project: the strip's
    /// fader, pan, send and insert knobs, and a channel's volume as its source.
    pub fn set_learned(&mut self, id: ParamId, unit: f32) {
        let (n, u) = (usize::from(id.strip), unit.clamp(0.0, 1.0));
        if id.slot == Slot::Source {
            if let Some(c) = self.channels.get_mut(n) {
                c.volume = u;
            }
            return;
        }
        let Some(s) = self.strips.get_mut(n) else { return };
        match id.slot {
            Slot::Strip if id.index == STRIP_GAIN => s.volume = u,
            Slot::Strip if id.index == STRIP_PAN => s.pan = u * 2.0 - 1.0,
            Slot::Strip if id.index == STRIP_SEND => {
                if let Some(send) = &mut s.send {
                    send.1 = u;
                }
            }
            Slot::Insert(k) => {
                if let Some(knob) =
                    s.inserts.get_mut(usize::from(k)).and_then(|i| i.knobs.get_mut(usize::from(id.index)))
                {
                    *knob = u;
                }
            }
            _ => {}
        }
    }

    /// The value a learned knob shows, 0 to 1, as [`Project::set_learned`] takes it.
    pub fn learned(&self, id: ParamId) -> Option<f32> {
        let n = usize::from(id.strip);
        if id.slot == Slot::Source {
            return self.channels.get(n).map(|c| c.volume);
        }
        let s = self.strips.get(n)?;
        match id.slot {
            Slot::Strip if id.index == STRIP_GAIN => Some(s.volume),
            Slot::Strip if id.index == STRIP_PAN => Some((s.pan + 1.0) / 2.0),
            Slot::Strip if id.index == STRIP_SEND => s.send.as_ref().map(|x| x.1),
            Slot::Insert(k) => s.inserts.get(usize::from(k))?.knobs.get(usize::from(id.index)).copied(),
            _ => None,
        }
    }

    /// A note played in from a keyboard: put on the channel's notes of the pattern, a step long.
    pub fn record(&mut self, pattern: usize, channel: usize, pitch: u8, vel: u8, at: u32) {
        if let Some(notes) = self.patterns.get_mut(pattern).and_then(|p| p.notes.get_mut(channel)) {
            notes.push(Note::new(at, STEP, pitch, vel));
        }
    }

    /// Steps the song lasts, at least one bar.
    pub fn song_steps(&self) -> u32 {
        self.clips.iter().map(|c| c.at + c.len).max().unwrap_or(0).max(self.bar_steps())
    }

    /// The tempo at `step`, ramped straight between the lane's points.
    pub fn bpm_at(&self, step: f32) -> f32 {
        let i = self.tempo.partition_point(|q| q.0 as f32 <= step);
        let (a, b) = (i.checked_sub(1).map_or((0, self.bpm), |k| self.tempo[k]), self.tempo.get(i));
        match b {
            Some(&(bs, bb)) if bs > a.0 => a.1 + (bb - a.1) * (step - a.0 as f32) / (bs - a.0) as f32,
            _ => a.1,
        }
    }

    /// The metre at `step`.
    pub fn sig_at(&self, step: u32) -> (u8, u8) {
        self.metre.iter().rev().find(|m| m.0 <= step).map_or(self.sig, |m| m.1)
    }

    /// The beats from `from` to `to` steps, each with whether a bar starts on it, following the metre lane;
    /// before the song the first metre counts back from its start.
    pub fn beats(&self, from: i64, to: i64) -> Vec<(i64, bool)> {
        let (bar0, _) = sizes(self.sig_at(0));
        let mut at = if from < 0 { from.div_euclid(bar0) * bar0 } else { 0 };
        let mut out = Vec::new();
        while at < to {
            let (bar, beat) = sizes(self.sig_at(at.max(0) as u32));
            let next = self.metre.iter().map(|m| i64::from(m.0)).find(|&m| m > at).unwrap_or(i64::MAX);
            let end = (at + bar).min(next);
            out.extend((at..end).step_by(beat as usize).filter(|b| (from..to).contains(b)).map(|b| (b, b == at)));
            at = end;
        }
        out
    }

    /// The bar start at or before `step`.
    pub fn bar_start(&self, step: u32) -> u32 {
        let bars = self.beats(0, i64::from(step) + 1);
        bars.iter().rev().find(|b| b.1).map_or(0, |b| b.0 as u32)
    }

    /// The metre at the bar of `step` stepped to the next of `sigs`, the last taking the change away.
    pub fn step_metre(&mut self, step: u32, sigs: &[(u8, u8)]) {
        let at = self.bar_start(step);
        let now = self.sig_at(at);
        let i = self.metre.partition_point(|m| m.0 < at);
        let here = self.metre.get(i).is_some_and(|m| m.0 == at);
        let next = sigs.iter().position(|&g| g == now).map_or(0, |k| k + 1);
        match (here, sigs.get(next)) {
            (true, Some(&g)) => self.metre[i].1 = g,
            (true, None) => {
                self.metre.remove(i);
            }
            (false, _) => self.metre.insert(i, (at, sigs[next % sigs.len()])),
        }
    }

    /// A take recorded to the playlist: the next of clip `on`'s takes, or a new clip at `at` on a free track.
    /// Gives the clip.
    pub fn add_take(&mut self, on: Option<usize>, path: PathBuf, at: u32, len: u32) -> usize {
        if let Some(c) = on.and_then(|i| self.clips.get_mut(i))
            && let Kind::Audio(was) = &mut c.kind
        {
            if c.takes.is_empty() {
                c.takes.push(was.clone());
            }
            c.takes.push(path.clone());
            *was = path;
            return on.unwrap_or_default();
        }
        let track = self.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
        let mut c = Clip::new(track, at, len.max(1), Kind::Audio(path.clone()));
        c.takes.push(path);
        self.clips.push(c);
        self.clips.len() - 1
    }

    pub fn seconds_per_step(&self) -> f64 {
        60.0 / f64::from(self.bpm.max(20.0)) / 4.0
    }

    pub fn to_json(&self) -> Value {
        let sound = |s: &Sound| match s {
            Sound::Drum(n) => json!({"drum": n}),
            Sound::Synth { wave, attack, release, glide } => {
                json!({"wave": wave, "attack": attack, "release": release, "glide": glide})
            }
            Sound::Bass808 => json!({"808": true}),
            Sound::Sample(p, e) if e.is_plain() => json!({"sample": p.to_string_lossy()}),
            Sound::Sample(p, e) => json!({"sample": p.to_string_lossy(), "edit": e.to_json()}),
            Sound::Preset(n) => json!({"preset": djsugar_studio::instrument::presets::PRESETS[usize::from(*n)].name}),
        };
        let note =
            |n: &Note| json!([n.at, n.len, n.pitch, n.vel, n.slide, n.mute, n.chance, n.pan, n.fine, n.modulation]);
        let clip = |c: &Clip| {
            let kind = match &c.kind {
                Kind::Pattern(i) => json!({"pattern": i}),
                Kind::Audio(p) => json!({"audio": p.to_string_lossy()}),
                Kind::Automation { strip, points } => json!({"strip": strip, "points": points}),
                Kind::Cue(d) => json!({"cue": d}),
            };
            let takes: Vec<_> = c.takes.iter().map(|t| t.to_string_lossy().into_owned()).collect();
            json!({
                "track": c.track, "at": c.at, "len": c.len, "kind": kind, "offset": c.offset, "colour": c.colour,
                "fades": [c.fades.0, c.fades.1, c.curve], "reverse": c.reverse, "fit": c.fit, "takes": takes,
            })
        };
        let arrangement = |name: &str, clips: &[Clip], markers: &[Marker], looped: Option<(u32, u32)>| {
            json!({
                "name": name, "clips": clips.iter().map(clip).collect::<Vec<_>>(),
                "markers": markers.iter().map(|m| json!([m.at, m.name])).collect::<Vec<_>>(),
                "loop": looped.map(|(a, b)| json!([a, b])),
            })
        };
        let arrangements: Vec<Value> = self
            .arrangements
            .iter()
            .enumerate()
            .map(|(i, a)| match i == self.arrangement {
                true => arrangement(&a.name, &self.clips, &self.markers, self.looped),
                false => arrangement(&a.name, &a.clips, &a.markers, a.looped),
            })
            .collect();
        json!({
            "name": self.name, "bpm": self.bpm, "sig": [self.sig.0, self.sig.1], "root": self.root, "scale": self.scale,
            "channels": self.channels.iter().map(|c| json!({
                "name": c.name, "sound": sound(&c.sound), "volume": c.volume, "pan": c.pan, "mute": c.mute,
                "solo": c.solo, "strip": c.strip,
            })).collect::<Vec<_>>(),
            "patterns": self.patterns.iter().map(|p| json!({
                "name": p.name, "len": p.len, "steps": p.steps,
                "notes": p.notes.iter().map(|ns| ns.iter().map(note).collect::<Vec<_>>()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "arrangements": arrangements, "open": self.arrangement,
            "tempo": self.tempo, "metre": self.metre.iter().map(|m| [m.0, u32::from(m.1.0), u32::from(m.1.1)]).collect::<Vec<_>>(),
            "strips": self.strips.iter().map(|s| json!({
                "name": s.name, "volume": s.volume, "pan": s.pan, "mute": s.mute, "solo": s.solo,
                "inserts": s.inserts.iter().map(|i| {
                    std::iter::once(f32::from(i.kind)).chain(i.knobs).collect::<Vec<_>>()
                }).collect::<Vec<_>>(),
                "send": s.send.map(|(to, l)| json!([to, l])),
            })).collect::<Vec<_>>(),
        })
    }
    pub fn from_json(v: &Value) -> Option<Project> {
        let f = |v: &Value, k: &str, d: f64| v.get(k).and_then(Value::as_f64).unwrap_or(d);
        let u = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        let channels: Vec<Channel> = list(v, "channels")
            .iter()
            .map(|c| {
                let so = c.get("sound").cloned().unwrap_or_default();
                let sound = if let Some(p) = so.get("sample").and_then(Value::as_str) {
                    Sound::Sample(p.into(), so.get("edit").map(sound::Edit::from_json).unwrap_or_default())
                } else if let Some(name) = so.get("preset").and_then(Value::as_str) {
                    let all = &djsugar_studio::instrument::presets::PRESETS;
                    Sound::Preset(all.iter().position(|p| p.name == name).unwrap_or(0) as u16)
                } else if so.get("wave").is_some() {
                    Sound::Synth {
                        wave: u(&so, "wave") as u8,
                        attack: u(&so, "attack") as u16,
                        release: u(&so, "release") as u16,
                        glide: so.get("glide").and_then(Value::as_u64).unwrap_or(80) as u16,
                    }
                } else if so.get("808").is_some() {
                    Sound::Bass808
                } else {
                    Sound::Drum(u(&so, "drum").min(DRUMS.len() as u64 - 1) as u8)
                };
                Channel {
                    name: s(c, "name"),
                    sound,
                    volume: f(c, "volume", 0.8) as f32,
                    pan: f(c, "pan", 0.0) as f32,
                    mute: c.get("mute").and_then(Value::as_bool).unwrap_or(false),
                    solo: c.get("solo").and_then(Value::as_bool).unwrap_or(false),
                    strip: u(c, "strip") as usize,
                }
            })
            .collect();
        if channels.is_empty() {
            return None;
        }
        let n = channels.len();
        let patterns: Vec<Pattern> = list(v, "patterns")
            .iter()
            .map(|p| {
                let len = (u(p, "len") as u32).clamp(1, 256);
                let mut steps: Vec<Vec<u8>> = list(p, "steps")
                    .iter()
                    .map(|r| {
                        let mut r: Vec<u8> =
                            r.as_array().into_iter().flatten().map(|x| x.as_u64().unwrap_or(0) as u8).collect();
                        r.resize(len as usize, 0);
                        r
                    })
                    .collect();
                steps.resize(n, vec![0; len as usize]);
                let mut notes: Vec<Vec<Note>> = list(p, "notes")
                    .iter()
                    .map(|ns| {
                        ns.as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|x| {
                                let a = x.as_array()?;
                                let g = |i: usize| a.get(i).and_then(Value::as_u64).unwrap_or(0);
                                let on = |i: usize| a.get(i).and_then(Value::as_bool).unwrap_or(false);
                                let signed =
                                    |i: usize| a.get(i).and_then(Value::as_i64).unwrap_or(0).clamp(-64, 63) as i8;
                                Some(Note {
                                    slide: on(4),
                                    mute: on(5),
                                    chance: a.get(6).and_then(Value::as_u64).unwrap_or(100).clamp(1, 100) as u8,
                                    pan: signed(7),
                                    fine: a.get(8).and_then(Value::as_i64).unwrap_or(0).clamp(-100, 100) as i8,
                                    modulation: g(9).min(127) as u8,
                                    ..Note::new(
                                        g(0) as u32,
                                        (g(1) as u32).max(1),
                                        g(2).min(127) as u8,
                                        g(3).min(127) as u8,
                                    )
                                })
                            })
                            .collect()
                    })
                    .collect();
                notes.resize(n, Vec::new());
                Pattern { name: s(p, "name"), steps, notes, len }
            })
            .collect();
        if patterns.is_empty() {
            return None;
        }
        let mut strips: Vec<Strip> = list(v, "strips")
            .iter()
            .map(|x| {
                let mut st = Strip::new(&s(x, "name"));
                st.volume = f(x, "volume", 0.8) as f32;
                st.pan = f(x, "pan", 0.0) as f32;
                st.mute = x.get("mute").and_then(Value::as_bool).unwrap_or(false);
                st.solo = x.get("solo").and_then(Value::as_bool).unwrap_or(false);
                for (slot, i) in st.inserts.iter_mut().zip(list(x, "inserts")) {
                    let k =
                        i.get(0).and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, INSERTS.len() as f64 - 1.0) as u8;
                    *slot = Insert::new(k);
                    let got = i.as_array().into_iter().flatten().skip(1).filter_map(Value::as_f64);
                    for (knob, v) in slot.knobs.iter_mut().zip(got) {
                        *knob = (v as f32).clamp(0.0, 1.0);
                    }
                }
                st.send = x
                    .get("send")
                    .and_then(Value::as_array)
                    .and_then(|a| Some((a.first()?.as_u64()? as usize, a.get(1)?.as_f64()? as f32)));
                st
            })
            .collect();
        if strips.is_empty() {
            strips.push(Strip::new("Master"));
        }
        let ns = strips.len();
        for st in &mut strips {
            st.send = st.send.filter(|s| s.0 < ns);
        }
        let mut channels = channels;
        for c in &mut channels {
            c.strip = c.strip.min(ns - 1);
        }
        let np = patterns.len();
        let read_clips = |list: &[Value]| -> Vec<Clip> {
            list.iter()
                .filter_map(|c| {
                    let k = c.get("kind")?;
                    let kind = if let Some(i) = k.get("pattern").and_then(Value::as_u64) {
                        Kind::Pattern((i as usize).min(np - 1))
                    } else if let Some(p) = k.get("audio").and_then(Value::as_str) {
                        Kind::Audio(p.into())
                    } else if let Some(d) = k.get("cue").and_then(Value::as_u64) {
                        Kind::Cue(d as usize)
                    } else {
                        let points = k
                            .get("points")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|q| Some((q.get(0)?.as_f64()? as f32, q.get(1)?.as_f64()? as f32)))
                            .collect();
                        Kind::Automation { strip: (u(k, "strip") as usize).min(ns - 1), points }
                    };
                    let mut clip =
                        Clip::new(u(c, "track") as usize, u(c, "at") as u32, (u(c, "len") as u32).max(1), kind);
                    clip.offset = u(c, "offset") as u32;
                    clip.colour = (u(c, "colour") as usize).min(COLOURS.len() - 1) as u8;
                    let fades = c.get("fades").and_then(Value::as_array);
                    let fade = |i: usize| fades.and_then(|a| a.get(i)).and_then(Value::as_u64).unwrap_or(0) as u32;
                    clip.fades = (fade(0).min(clip.len), fade(1).min(clip.len));
                    clip.curve = fade(2).min(CURVES.len() as u32 - 1) as u8;
                    clip.reverse = c.get("reverse").and_then(Value::as_bool).unwrap_or(false);
                    clip.fit = c.get("fit").and_then(Value::as_bool).unwrap_or(false);
                    let takes = c.get("takes").and_then(Value::as_array).into_iter().flatten();
                    clip.takes = takes.filter_map(Value::as_str).map(PathBuf::from).collect();
                    Some(clip)
                })
                .collect()
        };
        let span = |x: &Value| {
            let a = x.as_array()?;
            let (from, to) = (a.first()?.as_u64()? as u32, a.get(1)?.as_u64()? as u32);
            (to > from).then_some((from, to))
        };
        // Older files keep one arrangement's clips at the top.
        let mut arrangements: Vec<Arrangement> = list(v, "arrangements")
            .iter()
            .map(|a| Arrangement {
                name: s(a, "name"),
                clips: read_clips(&list(a, "clips")),
                markers: list(a, "markers")
                    .iter()
                    .filter_map(|m| {
                        Some(Marker { at: m.get(0)?.as_u64()? as u32, name: m.get(1)?.as_str()?.to_owned() })
                    })
                    .collect(),
                looped: a.get("loop").and_then(span),
            })
            .collect();
        if arrangements.is_empty() {
            let clips = read_clips(&list(v, "clips"));
            arrangements.push(Arrangement { name: "Arrangement 1".into(), clips, ..Arrangement::default() });
        }
        let open = (u(v, "open") as usize).min(arrangements.len() - 1);
        let first = &mut arrangements[open];
        let (clips, markers, looped) =
            (std::mem::take(&mut first.clips), std::mem::take(&mut first.markers), first.looped.take());
        let sig = v.get("sig").and_then(Value::as_array);
        let sg = |i: usize, d: u64| sig.and_then(|a| a.get(i)).and_then(Value::as_u64).unwrap_or(d).clamp(1, 16) as u8;
        let mut tempo: Vec<(u32, f32)> = list(v, "tempo")
            .iter()
            .filter_map(|q| Some((q.get(0)?.as_u64()? as u32, q.get(1)?.as_f64()?.clamp(20.0, 300.0) as f32)))
            .collect();
        tempo.sort_by_key(|q| q.0);
        tempo.dedup_by_key(|q| q.0);
        let mut metre: Vec<(u32, (u8, u8))> = list(v, "metre")
            .iter()
            .filter_map(|m| {
                let g = |i: usize| m.get(i)?.as_u64().map(|x| x.clamp(1, 16) as u8);
                Some((m.get(0)?.as_u64()? as u32, (g(1)?, g(2)?)))
            })
            .collect();
        metre.sort_by_key(|m| m.0);
        metre.dedup_by_key(|m| m.0);
        Some(Project {
            name: s(v, "name"),
            bpm: f(v, "bpm", 124.0).clamp(20.0, 300.0) as f32,
            sig: (sg(0, 4), sg(1, 4)),
            channels,
            patterns,
            clips,
            markers,
            looped,
            arrangements,
            arrangement: open,
            strips,
            root: (u(v, "root") % 12) as u8,
            scale: (u(v, "scale") as usize).min(SCALES.len() - 1),
            tempo,
            metre,
        })
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(&self.to_json())?)
    }

    pub fn load(path: &Path) -> Option<Project> {
        Project::from_json(&serde_json::from_slice(&std::fs::read(path).ok()?).ok()?)
    }
}

/// Where projects are kept.
pub fn projects_dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create"))
}

/// The project and the steps back and forward from it.
#[derive(Debug, Default)]
pub struct History {
    back: Vec<Project>,
    ahead: Vec<Project>,
}

impl History {
    /// Keeps `before` as the step back from an edit about to be made.
    pub fn keep(&mut self, before: &Project) {
        if self.back.last() != Some(before) {
            self.back.push(before.clone());
            if self.back.len() > UNDO {
                self.back.remove(0);
            }
        }
        self.ahead.clear();
    }

    pub fn undo(&mut self, now: &mut Project) -> bool {
        let Some(p) = self.back.pop() else { return false };
        self.ahead.push(std::mem::replace(now, p));
        true
    }

    pub fn redo(&mut self, now: &mut Project) -> bool {
        let Some(p) = self.ahead.pop() else { return false };
        self.back.push(std::mem::replace(now, p));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_learned_control_turns_the_knob_it_names() {
        let mut p = Project::default();
        p.set_learned(ParamId::new(0, Slot::Strip, STRIP_PAN), 1.0);
        p.set_learned(ParamId::new(0, Slot::Insert(1), 2), 0.25);
        p.set_learned(ParamId::new(1, Slot::Source, 0), 0.0);
        p.set_learned(ParamId::new(999, Slot::Strip, STRIP_GAIN), 0.0);
        assert_eq!(p.strips[0].pan, 1.0);
        assert_eq!(p.strips[0].inserts[1].knobs[2], 0.25);
        assert_eq!(p.channels[1].volume, 0.0);
        let pan = ParamId::new(0, Slot::Strip, STRIP_PAN);
        p.set_learned(pan, 0.25);
        assert_eq!(p.learned(pan), Some(0.25), "what a knob turned is what it shows");
    }

    #[test]
    fn a_project_comes_back_as_it_was_kept() {
        let mut p = Project::default();
        p.record(0, 4, 36, 90, STEP * 3);
        p.patterns[0].notes[4][0].slide = true;
        let cut = sound::Edit { fade_out: 40, slicing: sound::Slicing::Hits, fit_key: true, ..sound::Edit::default() };
        p.add_channel("Kit", Sound::Sample("/music/a.wav".into(), cut));
        p.add_channel("Pad", Sound::Preset(17));
        p.clips.push(Clip { offset: 3, colour: 2, ..Clip::new(1, 16, 16, Kind::Audio("/music/b.flac".into())) });
        let ride = Kind::Automation { strip: 1, points: vec![(0.0, 0.2), (1.0, 0.9)] };
        p.clips.push(Clip::new(2, 0, 32, ride));
        p.patterns[0].notes[4][0] =
            Note { mute: true, chance: 40, pan: -20, fine: 30, modulation: 90, ..p.patterns[0].notes[4][0] };
        p.toggle_marker(32);
        p.looped = Some((16, 48));
        p.channels[1].solo = true;
        p.strips[2].solo = true;
        p.add_arrangement();
        p.clips.push(Clip::new(0, 8, 16, Kind::Pattern(0)));
        p.open_arrangement(0);
        p.strips[1].inserts[0] = Insert::new(3);
        p.strips[1].inserts[0].knobs[2] = 0.25;
        p.channels[0].sound = Sound::Bass808;
        p.strips[1].send = Some((3, 0.5));
        p.sig = (3, 4);
        p.tempo = vec![(16, 128.0), (64, 140.0)];
        p.metre = vec![(32, (7, 8))];
        let take = Clip { fades: (2, 4), curve: 3, reverse: true, fit: true, ..p.clips[1].clone() };
        p.clips.push(Clip { takes: vec!["/music/b.flac".into(), "/t/2.opus".into()], ..take });
        let back = Project::from_json(&serde_json::from_str(&p.to_json().to_string()).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn undo_and_redo_walk_the_edits() {
        let (mut p, mut h) = (Project::default(), History::default());
        h.keep(&p);
        p.bpm = 140.0;
        h.keep(&p);
        p.add_pattern();
        assert!(h.undo(&mut p) && p.patterns.len() == 1 && p.bpm == 140.0);
        assert!(h.undo(&mut p) && p.bpm == 124.0);
        assert!(!h.undo(&mut p));
        assert!(h.redo(&mut p) && p.bpm == 140.0);
    }

    #[test]
    fn scales_light_their_own_notes() {
        assert!(in_scale(60, 0, 1) && in_scale(64, 0, 1) && !in_scale(61, 0, 1));
        assert!(in_scale(63, 0, 2) && !in_scale(64, 0, 2));
        assert!(in_scale(61, 1, 1), "C# major starts on C#");
    }

    #[test]
    fn an_older_file_loads_with_no_lanes_fades_or_takes() {
        let mut v = Project::default().to_json();
        v.as_object_mut().unwrap().retain(|k, _| k != "tempo" && k != "metre");
        let back = Project::from_json(&v).unwrap();
        assert_eq!((back.tempo.len(), back.metre.len()), (0, 0));
        assert!(back.clips.iter().all(|c| c.fades == (0, 0) && c.takes.is_empty() && !c.reverse));
    }

    #[test]
    fn the_tempo_lane_ramps_and_the_metre_lane_moves_the_bars() {
        let mut p = Project { tempo: vec![(16, 140.0), (32, 100.0)], ..Project::default() };
        assert_eq!((p.bpm_at(0.0), p.bpm_at(8.0), p.bpm_at(16.0), p.bpm_at(24.0)), (124.0, 132.0, 140.0, 120.0));
        assert_eq!(p.bpm_at(99.0), 100.0, "held after the last point");
        p.step_metre(20, &[(4, 4), (3, 4)]);
        assert_eq!(p.metre, [(16, (3, 4))], "put on the bar it falls in");
        let bars: Vec<i64> = p.beats(0, 40).iter().filter(|b| b.1).map(|b| b.0).collect();
        assert_eq!(bars, [0, 16, 28]);
        assert_eq!(p.beats(-8, 0).len(), 2, "the count-in keeps the first metre's beats");
        p.step_metre(16, &[(4, 4), (3, 4)]);
        assert!(p.metre.is_empty(), "past the last, the change goes");
    }

    #[test]
    fn takes_stack_on_a_clip_and_each_cut_piece_plays_its_own() {
        let mut p = Project::default();
        let c = p.add_take(None, "/t/1.opus".into(), 16, 32);
        assert_eq!((p.clips[c].track, p.clips[c].at), (1, 16), "a new clip on a free track");
        assert_eq!(p.add_take(Some(c), "/t/2.opus".into(), 0, 0), c);
        assert_eq!(p.clips[c].take_of(), Some((2, 2)), "the new take plays");
        let tail = p.clips[c].cut_front(16);
        p.clips[c].len = 16;
        p.clips.push(tail);
        assert!(p.clips[c].next_take());
        assert_eq!(p.clips[c].kind, Kind::Audio("/t/1.opus".into()));
        assert_eq!(p.clips.last().unwrap().kind, Kind::Audio("/t/2.opus".into()), "comped: each piece its take");
    }

    #[test]
    fn fade_curves_run_from_silence_to_full() {
        for k in 0..CURVES.len() as u8 {
            assert_eq!((curve(k, 0.0), curve(k, 1.0)), (0.0, 1.0));
        }
        assert!(curve(1, 0.5) < curve(0, 0.5) && curve(2, 0.5) > curve(0, 0.5));
    }

    #[test]
    fn bars_follow_the_time_signature() {
        let mut p = Project::default();
        assert_eq!(p.bar_steps(), 16);
        p.sig = (3, 4);
        assert_eq!(p.bar_steps(), 12);
        p.sig = (7, 8);
        assert_eq!(p.bar_steps(), 14);
    }
}
