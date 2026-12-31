//! The Create view's project: a channel rack of instruments, patterns of steps and notes, a playlist of clips
//! over bars, and a mixer of strips. Plain data kept as JSON; `render` plays it on the studio engine.
#![allow(dead_code, unused_imports, reason = "called by the rack, roll, playlist and mixer pages as they land")]

pub mod arrange;
pub mod astray;
pub mod balance;
pub mod borrow;
pub mod browse;
pub mod bundle;
mod crew;
pub mod cue;
pub mod devices;
pub mod ear;
pub mod export;
pub mod figures;
pub mod file;
pub mod gear;
pub mod groups;
pub mod history;
pub mod ideas;
pub mod import;
pub mod join;
pub mod keeper;
pub mod keys;
pub mod kits;
pub mod knobs;
pub mod links;
pub mod listen;
pub mod live;
pub mod look;
pub mod midi;
pub mod outside;
pub mod pads;
mod play;
pub mod plugins;
pub mod presets;
pub mod rack;
pub mod render;
mod ride;
pub mod song;
pub mod sound;
mod starts;
pub mod strips;
pub mod suggest;
pub mod surface;
pub mod sync;
pub mod synths;
pub mod tables;
pub mod takes;
pub mod tie_sets;
pub mod tools;

use djsugar_studio::fx::PluginRef;
use std::path::PathBuf;

pub use djsugar_studio::figure::Arp;
pub use file::{LoadError, file_name, next_version, projects_dir};
pub use groups::Group;
pub use history::History;
pub use knobs::{
    CHANNEL_KNOB, CHANNEL_PAN, CHANNEL_PITCH, CHANNEL_VOLUME, Knob, SONG_PITCH, STRIP_DELAY, TEMPO, of_song,
};
pub use rack::{Channel, DRUMS, Hit, MOST_STEPS, MidiOut, Note, Pattern, Play, Sound, WAVES};
pub use song::{CURVES, Clip, Kind, Point, SIZES, Track, curve, fade_ease, level_at, reframed};
pub use strips::{
    Ear, Follow, INSERTS, Insert, KNOBS, MIXES, Mix, NOWHERE, SLOTS, SendTo, Strip, effect_kind, insert_name,
};

/// Ticks to a beat.
pub const PPQ: u32 = 96;
/// Ticks to a step of the rack: a sixteenth.
pub const STEP: u32 = PPQ / 4;
/// The colours a clip can be given, after its kind's own.
pub const COLOURS: [u32; 9] = [0, 0xff7b7b, 0xffa54b, 0xf8d64c, 0x69e189, 0x48ded3, 0x6ab3fd, 0xb092fe, 0xfe7fc0];

/// The colours a note can be given, after its channel's own. Each is also the MIDI channel, one to sixteen, the note
/// goes out on, to a plugin or a synth that plays several parts: the clips' eight, then the same eight paler.
pub const NOTE_COLOURS: [u32; 17] = {
    let mut all = [0; 17];
    let pale = [0xffc3bf, 0xffd8b0, 0xfcedb0, 0xbdf3c8, 0xaeefea, 0xbddcfe, 0xdacdfe, 0xfec5e3];
    let mut k = 0;
    while k < 8 {
        all[k + 1] = COLOURS[k + 1];
        all[k + 9] = pale[k];
        k += 1;
    }
    all
};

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

/// The scales the piano roll lights, as the steps of each from its root.
pub const SCALES: [(&str, &[u8]); 21] = [
    ("Chromatic", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    ("Major", &[0, 2, 4, 5, 7, 9, 11]),
    ("Minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("Dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("Pentatonic", &[0, 2, 4, 7, 9]),
    ("Blues", &[0, 3, 5, 6, 7, 10]),
    ("Harmonic minor", &[0, 2, 3, 5, 7, 8, 11]),
    ("Melodic minor", &[0, 2, 3, 5, 7, 9, 11]),
    ("Phrygian", &[0, 1, 3, 5, 7, 8, 10]),
    ("Lydian", &[0, 2, 4, 6, 7, 9, 11]),
    ("Mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("Locrian", &[0, 1, 3, 5, 6, 8, 10]),
    ("Minor pentatonic", &[0, 3, 5, 7, 10]),
    ("Whole tone", &[0, 2, 4, 6, 8, 10]),
    ("Diminished", &[0, 2, 3, 5, 6, 8, 9, 11]),
    ("Phrygian dominant", &[0, 1, 4, 5, 7, 8, 10]),
    ("Hungarian minor", &[0, 2, 3, 6, 7, 8, 11]),
    ("Double harmonic", &[0, 1, 4, 5, 7, 8, 11]),
    ("Hirajoshi", &[0, 2, 3, 7, 8]),
    ("In sen", &[0, 1, 5, 7, 10]),
    ("Bebop", &[0, 2, 4, 5, 7, 9, 10, 11]),
];

pub const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Whether `pitch` is in the scale `scale` over `root`.
pub fn in_scale(pitch: u8, root: u8, scale: usize) -> bool {
    SCALES[scale.min(SCALES.len() - 1)].1.contains(&((pitch + 12 - root % 12) % 12))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    /// Words about the song: who it is by and for.
    pub about: String,
    pub bpm: f32,
    /// Semitones every channel that plays a tune is moved by.
    pub pitch: f32,
    /// How late the off steps play, 0 straight to 1; each channel takes its share.
    pub swing: f32,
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
    /// The live launcher's clips, laid out as they were launched: played, but kept by neither file nor undo.
    pub stage: Vec<Clip>,
    /// The playlist's tracks, plain past the last: read by [`Project::track`].
    pub tracks: Vec<Track>,
    pub strips: Vec<Strip>,
    /// The mixer as it stood at other times: kept by [`Project::keep_mix`].
    pub mixes: Vec<Mix>,
    /// Outside effects that slots name by place.
    pub plugins: Vec<PluginRef>,
    /// Recordings of spaces that slots play through, named by place too.
    pub impulses: Vec<PathBuf>,
    pub root: u8,
    pub scale: usize,
    /// Every way through the mixer waits for the effects and plugins that hold sound back; off, keys played live are
    /// heard sooner.
    pub compensate: bool,
    /// The tempo lane: (step, bpm) points ramped between, from `bpm` at the start; and metre changes by step.
    pub tempo: Vec<(u32, f32)>,
    pub metre: Vec<(u32, (u8, u8))>,
    /// Which channels each keyboard's keys play; one with none plays what is open.
    pub zones: Vec<devices::Zone>,
    /// The gear's controls tied to this song's knobs, a line each as MIDI learn keeps them.
    pub ties: Vec<String>,
}

/// Steps to a bar and to a beat of `sig`.
fn sizes(sig: (u8, u8)) -> (i64, i64) {
    let d = i64::from(sig.1.max(1));
    ((i64::from(sig.0) * 16 / d).max(1), (16 / d).max(1))
}

impl Default for Project {
    /// A beat to start from: four drums and a bass, one pattern on the playlist.
    fn default() -> Self {
        let drum = |n: u8| Channel { strip: 1, ..Channel::new(DRUMS[n as usize], Sound::Drum(n)) };
        let bass = Sound::Synth { wave: 1, attack: 4, release: 80, glide: 80 };
        let mut channels = vec![drum(0), drum(1), drum(3), drum(2)];
        channels.push(Channel { volume: 0.7, strip: 2, ..Channel::new("Bass", bass) });
        let mut p = Pattern::new("Pattern 1".into(), channels.len(), 16);
        for i in (0..16).step_by(4) {
            p.steps[0][i] = 100;
        }
        p.steps[1][4] = 100;
        p.steps[1][12] = 100;
        for i in (2..16).step_by(4) {
            p.steps[2][i] = 80;
        }
        let mut new = Project {
            name: "New beat".into(),
            about: String::new(),
            bpm: 124.0,
            pitch: 0.0,
            swing: 0.0,
            sig: (4, 4),
            channels,
            patterns: vec![p],
            clips: vec![Clip::new(0, 0, 16, Kind::Pattern(0))],
            markers: Vec::new(),
            looped: None,
            arrangements: vec![Arrangement { name: "Arrangement 1".into(), ..Arrangement::default() }],
            arrangement: 0,
            stage: Vec::new(),
            tracks: Vec::new(),
            mixes: Vec::new(),
            plugins: Vec::new(),
            impulses: Vec::new(),
            strips: vec![Strip::new("Master"), Strip::new("Drums"), Strip::new("Bass"), Strip::new("FX")],
            root: 0,
            scale: 2,
            compensate: true,
            tempo: Vec::new(),
            metre: Vec::new(),
            zones: Vec::new(),
            ties: Vec::new(),
        };
        new.give_ids();
        new
    }
}

/// The projects a new one starts from, by name.
pub const TEMPLATES: [&str; 9] =
    ["Empty", "Beat", "Trap", "House", "Drum and bass", "Boom bap", "Techno", "Reggaeton", "Whole song"];

/// What each of [`TEMPLATES`] is, in a few words.
pub const ABOUT: [&str; TEMPLATES.len()] = [
    "No steps yet, 124 BPM",
    "Four drums, 124 BPM",
    "Half time with an 808, 140 BPM",
    "Four on the floor, 124 BPM",
    "Broken beat, 174 BPM",
    "Swung drums, 90 BPM",
    "Driving bass off the beat, 134 BPM",
    "Dembow, 95 BPM",
    "Intro to outro, laid out, 118 BPM",
];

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
        0 => p.name = "New project".into(),
        _ => starts::dress(&mut p, n),
    }
    p
}

/// The ids `had`, each that is 0 or taken by one before it given a new one, after the highest while there is room.
fn settled(mut had: Vec<u16>) -> Vec<u16> {
    let mut top = had.iter().copied().max().unwrap_or(0);
    for i in 0..had.len() {
        if had[i] == 0 || had[i] >= render::AUDIO || had[..i].contains(&had[i]) {
            top = top.saturating_add(1);
            if top >= render::AUDIO {
                top = (1..render::AUDIO).find(|n| !had.contains(n)).unwrap_or(render::AUDIO - 1);
            }
            had[i] = top;
        }
    }
    had
}

impl Project {
    /// What the engine knows each channel and each strip by, no two alike, the master 0.
    pub fn engine_ids(&self) -> (Vec<u16>, Vec<u16>) {
        let had = self.strips.iter().skip(1).map(|s| s.id).chain(self.channels.iter().map(|c| c.id)).collect();
        let mut strips = settled(had);
        let channels = strips.split_off(self.strips.len().saturating_sub(1));
        strips.insert(0, 0);
        (channels, strips)
    }

    /// Keeps [`Project::engine_ids`], once a channel or strip is new.
    fn give_ids(&mut self) {
        let (channels, strips) = self.engine_ids();
        self.channels.iter_mut().zip(channels).for_each(|(c, id)| c.id = id);
        self.strips.iter_mut().zip(strips).for_each(|(s, id)| s.id = id);
    }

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

    /// Arrangement `n` again after the last, opened.
    pub fn clone_arrangement(&mut self, n: usize) -> usize {
        self.open_arrangement(n);
        let name = self.arrangements.get(self.arrangement).map_or("", |a| a.name.as_str());
        let copy = Arrangement {
            name: format!("{name} copy"),
            clips: self.clips.clone(),
            markers: self.markers.clone(),
            looped: self.looped,
        };
        self.arrangements.push(copy);
        self.open_arrangement(self.arrangements.len() - 1);
        self.arrangement
    }

    /// Takes arrangement `n` away, another opened when it was; the last one stays.
    pub fn remove_arrangement(&mut self, n: usize) {
        if n >= self.arrangements.len() || self.arrangements.len() == 1 {
            return;
        }
        if n == self.arrangement {
            self.open_arrangement(if n == 0 { 1 } else { n - 1 });
        }
        self.arrangements.remove(n);
        self.arrangement -= usize::from(self.arrangement > n);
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

    /// A note played in from a keyboard: put on the channel's notes of the pattern, a step long.
    pub fn record(&mut self, pattern: usize, channel: usize, pitch: u8, vel: u8, at: u32) {
        if let Some(notes) = self.patterns.get_mut(pattern).and_then(|p| p.notes.get_mut(channel)) {
            notes.push(Note::new(at, STEP, pitch, vel));
        }
    }

    /// Steps the song lasts, at least one bar.
    pub fn song_steps(&self) -> u32 {
        self.clips.iter().map(|c| c.end_ticks().div_ceil(STEP)).max().unwrap_or(0).max(self.bar_steps())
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

    /// The song's step `seconds` from its start, through its tempo changes.
    pub fn step_at(&self, seconds: f64) -> u32 {
        // Longer than any song, in case a machine asks for the end of its tape.
        const MOST: u32 = 1 << 20;
        let (mut at, mut step) = (0.0, 0);
        while step < MOST {
            at += 15.0 / f64::from(self.bpm_at(step as f32).max(1.0));
            if at > seconds + 1e-6 {
                break;
            }
            step += 1;
        }
        step
    }

    pub fn seconds_per_step(&self) -> f64 {
        60.0 / f64::from(self.bpm.max(20.0)) / 4.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrangements_are_cloned_and_removed_with_the_open_one_kept_whole() {
        let mut p = Project::default();
        p.toggle_marker(16);
        assert_eq!(p.clone_arrangement(0), 1);
        assert_eq!((p.clips.len(), p.markers.len(), p.arrangements[1].name.as_str()), (1, 1, "Arrangement 1 copy"));
        p.clips.clear();
        p.remove_arrangement(0);
        assert_eq!((p.arrangement, p.clips.len(), p.arrangements.len()), (0, 0, 1));
        p.remove_arrangement(0);
        assert_eq!(p.arrangements.len(), 1);
        p.clone_arrangement(0);
        p.remove_arrangement(1);
        assert_eq!((p.arrangement, p.arrangements[0].name.as_str()), (0, "Arrangement 1 copy"));
    }

    #[test]
    fn scales_light_their_own_notes() {
        assert!(in_scale(60, 0, 1) && in_scale(64, 0, 1) && !in_scale(61, 0, 1));
        assert!(in_scale(63, 0, 2) && !in_scale(64, 0, 2));
        assert!(in_scale(61, 1, 1), "C# major starts on C#");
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
        assert!(p.cut_clip(c, 32 * STEP));
        p.clips[c].kind = Kind::Audio(p.clips[c].takes[0].clone());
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
