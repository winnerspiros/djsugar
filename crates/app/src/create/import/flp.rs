//! FL Studio projects (.flp): a header, then numbered events, each about the channel, pattern, playlist track or
//! mixer strip opened last. The numbers' ranges say how long an event is, so what is not known is passed over.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use djsugar_studio::automation::Ease;
use djsugar_studio::fx::EffectKind;
use djsugar_studio::instrument::presets::PRESETS;
use djsugar_studio::param::{ParamId, STRIP_GAIN, STRIP_PAN, Slot};

use super::{Finder, Read, colour};
use crate::create::{
    CHANNEL_PAN, CHANNEL_VOLUME, Channel, Clip, Hit, Insert, Kind, Marker, Note, PPQ, Pattern, Point, Project, SLOTS,
    STEP, SendTo, Sound, Strip, Track, sound,
};

/// One event: its number, its value when it is a number, and its bytes when it is longer.
struct Event<'a> {
    id: u8,
    value: u32,
    data: &'a [u8],
}

/// The bytes left, taken from the front.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn number(&mut self, n: usize) -> Option<u32> {
        Some(self.take(n)?.iter().rev().fold(0, |v, &b| v << 8 | u32::from(b)))
    }

    /// A length in groups of seven bits, the last with its top bit clear.
    fn length(&mut self) -> Option<usize> {
        let mut n = 0usize;
        for k in 0..5 {
            let b = self.number(1)? as usize;
            n |= (b & 0x7f) << (7 * k);
            if b < 0x80 {
                return Some(n);
            }
        }
        None
    }

    fn event(&mut self) -> Option<Event<'a>> {
        let id = self.number(1)? as u8;
        let (value, data) = match id {
            // The one number whose length is not its range's.
            172 | 0..=63 => (self.number(1)?, &[][..]),
            64..=127 => (self.number(2)?, &[][..]),
            128..=191 => (self.number(4)?, &[][..]),
            _ => {
                let n = self.length()?;
                (0, self.take(n)?)
            }
        };
        Some(Event { id, value, data })
    }
}

fn u16_at(d: &[u8], at: usize) -> u16 {
    d.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn f64_at(d: &[u8], at: usize) -> f64 {
    d.get(at..at + 8).and_then(|b| b.try_into().ok()).map_or(0.0, f64::from_le_bytes)
}

/// Text as two bytes a letter, or one in files from before version 11.5.
fn text(d: &[u8], wide: bool) -> String {
    let s = if wide {
        let units: Vec<u16> = d.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        String::from_utf16_lossy(&units)
    } else {
        d.iter().map(|&b| char::from(b)).collect()
    };
    s.trim_end_matches('\0').to_owned()
}

/// What a channel is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Is {
    #[default]
    Sampler,
    Generator,
    Layer,
    Audio,
    Automation,
}

#[derive(Debug, Default)]
struct Chan {
    is: Is,
    name: String,
    plugin: String,
    path: String,
    colour: u32,
    off: bool,
    strip: i16,
    volume: f32,
    pan: f32,
    children: Vec<usize>,
    /// The channels' cut groups: what cuts it and what it cuts.
    cut: u32,
    /// The place among the rack's filters of the one it is shown under.
    group: u32,
    /// An automation's points: beats after the last one, level and bend.
    points: Vec<(f64, f64, f32)>,
}

#[derive(Debug, Default)]
struct Pat {
    name: String,
    colour: u32,
    len: u32,
    /// Each note's channel, and the note in our ticks.
    notes: Vec<(usize, Note)>,
}

#[derive(Debug, Default)]
struct Ins {
    name: String,
    colour: u32,
    volume: Option<f32>,
    pan: f32,
    /// By slot, the plugin's name.
    slots: BTreeMap<usize, String>,
    to: Vec<usize>,
    levels: HashMap<usize, f32>,
}

/// An event about a mixer strip in `PARAMS` and automation links: 64 places a strip from one of these.
fn strip_of(place: u16) -> Option<usize> {
    match place {
        0x7000.. => Some(usize::from(place - 0x7000) / 64),
        0x2000..0x7000 => Some(usize::from(place - 0x2000) / 64),
        _ => None,
    }
}

const VOLUME: u16 = 192;
const PAN: u16 = 193;
/// A pattern's clips name it from this number up; below it are channels.
const PATTERNS: u16 = 0x5000;
/// The level a mixer fader and a channel's volume are at unity.
const UNITY: f32 = 12_800.0;

/// A fader's gain at `v`: a power that gives the top of the mixer's travel its 5.6 dB.
fn fader(v: f32) -> f32 {
    (v.max(0.0) / UNITY).powf(2.888)
}

/// Words in a plugin's name, and the effect of ours nearest to it. The first that fits counts, so the longer names
/// of a kind stand before the shorter.
const EFFECTS: [(&str, EffectKind); 48] = {
    use EffectKind as E;
    [
        ("parametric eq", E::ParamEq),
        ("7 band eq", E::ParamEq),
        ("multiband delay", E::Bands),
        ("multiband", E::Multiband),
        ("maximus", E::Multiband),
        ("convolver", E::Space),
        ("reeverb", E::Reverb),
        ("reverb", E::Reverb),
        ("luxeverb", E::Reverb),
        ("delay bank", E::Taps),
        ("delay", E::Delay),
        ("compressor", E::Compressor),
        ("soundgoodizer", E::Loud),
        ("limiter", E::Limiter),
        ("chorus", E::Chorus),
        ("phaser", E::Phaser),
        ("flang", E::Flanger),
        ("soft clipper", E::Clipper),
        ("hardcore", E::Rig),
        ("distructor", E::Heat),
        ("squeeze", E::Crush),
        ("bass boost", E::Bass),
        ("low lifter", E::Bass),
        ("overdrive", E::Distortion),
        ("dist", E::Distortion),
        ("waveshaper", E::Shaper),
        ("gross beat", E::Pump),
        ("scratcher", E::Beat),
        ("pitch shifter", E::PitchShift),
        ("frequency shifter", E::FreqShift),
        ("pitcher", E::Tune),
        ("newtone", E::Tune),
        ("filter", E::Filter),
        ("love philter", E::Filter),
        ("stereo enhancer", E::Width),
        ("stereo shaper", E::Stereo),
        ("spreader", E::Stereo),
        ("transient", E::Transient),
        ("vocoder", E::Vocoder),
        ("vocodex", E::Vocoder),
        ("tuner", E::Tuner),
        ("de-esser", E::DeEss),
        ("gate", E::Gate),
        ("tremolo", E::Tremolo),
        ("rotary", E::Rotary),
        ("ring mod", E::FreqShift),
        ("vinyl", E::Vinyl),
        ("granul", E::Grain),
    ]
};

/// The effect of ours nearest to a plugin by its name; none for one with no match.
fn effect(name: &str) -> Option<EffectKind> {
    let name = name.to_lowercase();
    EFFECTS.iter().find(|(word, _)| name.contains(word)).map(|(_, kind)| kind.clone())
}

/// A sound of ours to stand in for a generator, by what it is called.
fn stand_in(ch: &Chan) -> Sound {
    let name = format!("{} {}", ch.name, ch.plugin).to_lowercase();
    if name.contains("808") {
        return Sound::Bass808;
    }
    // FL's own small instruments, by what they are for.
    let ours = [
        ("fruit kick", "Boom kick"),
        ("boobass", "Finger bass"),
        ("plucked", "Nylon guitar"),
        ("fl keys", "Grand piano"),
    ];
    if let Some((_, preset)) = ours.iter().find(|x| name.contains(x.0))
        && let Some(n) = PRESETS.iter().position(|p| p.name == *preset)
    {
        return Sound::Preset(n as u16);
    }
    let (attack, release) = if name.contains("pad") || name.contains("string") { (200, 500) } else { (4, 120) };
    Sound::Synth { wave: 1, attack, release, glide: 80 }
}

/// Everything the events say, before it is made ours.
#[derive(Debug, Default)]
struct Song {
    title: String,
    author: String,
    comments: String,
    bpm: f32,
    sig: (u32, u32),
    swing: f32,
    /// The rack's filters by name.
    groups: Vec<String>,
    channels: BTreeMap<usize, Chan>,
    patterns: BTreeMap<usize, Pat>,
    arrangements: Vec<Arr>,
    /// Automation channels and the channel or strip's knob each turns.
    links: HashMap<usize, ParamId>,
    inserts: Vec<Ins>,
}

#[derive(Debug, Default)]
struct Arr {
    name: String,
    clips: Vec<Placed>,
    markers: Vec<Mark>,
    tracks: Vec<Track>,
}

#[derive(Debug)]
struct Placed {
    at: u32,
    len: u32,
    item: u16,
    track: usize,
    group: u16,
    muted: bool,
    window: [u8; 4],
}

#[derive(Debug, Default)]
struct Mark {
    at: u32,
    name: String,
    /// A change of time signature.
    sig: Option<(u32, u32)>,
}

pub fn read(bytes: &[u8], path: &Path) -> Result<Read, String> {
    let damaged = || "the project file is damaged".to_owned();
    let mut b = Bytes(bytes);
    if b.take(4) != Some(b"FLhd") {
        return Err("it is not an FL Studio project".into());
    }
    let head = b.number(4).and_then(|n| b.take(n as usize)).ok_or_else(damaged)?;
    let ppq = u32::from(u16_at(head, 4)).max(1);
    if b.take(4) != Some(b"FLdt") {
        return Err(damaged());
    }
    b.number(4);
    let song = listen(&mut b, ppq);
    if song.channels.is_empty() {
        return Err(damaged());
    }
    Ok(ours(song, ppq, path))
}

/// `t` of the file's ticks in ours.
fn tick(t: u32, ppq: u32) -> u32 {
    let t = (u64::from(t) * u64::from(PPQ) + u64::from(ppq) / 2) / u64::from(ppq);
    // A damaged place stays one that can be added to.
    t.min(u64::from(u32::MAX / 16)) as u32
}

/// Goes through the events, each put on what was opened last.
fn listen(b: &mut Bytes, ppq: u32) -> Song {
    let mut song = Song { bpm: 140.0, sig: (4, 4), ..Song::default() };
    let (mut chan, mut pat, mut wide, mut tracks) = (0usize, 0usize, true, 500usize);
    // A plugin's name comes before its channel's or slot's own number.
    let mut plugin = String::new();
    let mut mixing = false;
    while let Some(e) = b.event() {
        let named = |e: &Event| text(e.data, wide);
        match e.id {
            199 => {
                let v: String = e.data.iter().filter(|c| c.is_ascii_graphic()).map(|&c| char::from(c)).collect();
                let mut n = v.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
                let version = (n.next().unwrap_or(0), n.next().unwrap_or(0));
                wide = version >= (11, 5);
                tracks = if version >= (12, 9) { 500 } else { 199 };
            }
            194 => song.title = named(&e),
            207 => song.author = named(&e),
            195 => song.comments = named(&e),
            231 => song.groups.push(named(&e)),
            156 => song.bpm = e.value as f32 / 1000.0,
            66 => song.bpm = e.value as f32,
            11 => song.swing = e.value as f32 / 128.0,
            17 => song.sig.0 = e.value,
            18 => song.sig.1 = e.value,
            64 => {
                chan = e.value as usize;
                song.channels.entry(chan).or_insert_with(|| Chan { volume: 0.78, strip: 0, ..Chan::default() });
                plugin.clear();
            }
            65 => {
                pat = e.value as usize;
                song.patterns.entry(pat).or_default();
            }
            193 => song.patterns.entry(pat).or_default().name = named(&e),
            150 => song.patterns.entry(pat).or_default().colour = e.value,
            164 => song.patterns.entry(pat).or_default().len = e.value,
            224 => {
                let notes = e.data.as_chunks::<24>().0.iter().map(|n| note(n, ppq));
                song.patterns.entry(pat).or_default().notes.extend(notes);
            }
            201 => plugin = named(&e),
            98 if mixing => {
                if let Some(i) = song.inserts.last_mut()
                    && !plugin.is_empty()
                {
                    i.slots.insert(e.value as usize, std::mem::take(&mut plugin));
                }
            }
            227 => link(e.data, &mut song),
            99 => song.arrangements.push(Arr::default()),
            241 => arrangement(&mut song).name = named(&e),
            233 => {
                let clips = placed(e.data, tracks);
                arrangement(&mut song).clips.extend(clips);
            }
            148 => {
                // The top byte says what kind of marker it is; 8 changes the time signature.
                let sig = (e.value >> 24 == 8).then_some((4, 4));
                arrangement(&mut song).markers.push(Mark { at: e.value & 0xff_ffff, sig, ..Mark::default() });
            }
            205 => {
                if let Some(m) = arrangement(&mut song).markers.last_mut() {
                    m.name = named(&e);
                }
            }
            33 | 34 => {
                if let Some(s) = arrangement(&mut song).markers.last_mut().and_then(|m| m.sig.as_mut()) {
                    if e.id == 33 { s.0 = e.value } else { s.1 = e.value }
                }
            }
            238 => {
                let mut t = Track { mute: e.data.get(12) == Some(&0), ..Track::default() };
                // The grey a track has until it is given a colour.
                t.colour = match u32_at(e.data, 4) & 0xff_ffff {
                    0x565148 | 0x2d2c29 => 0,
                    c => colour(c.swap_bytes() >> 8),
                };
                arrangement(&mut song).tracks.push(t);
            }
            239 => {
                if let Some(t) = arrangement(&mut song).tracks.last_mut() {
                    t.name = named(&e);
                }
            }
            236 => {
                mixing = true;
                plugin.clear();
                song.inserts.push(Ins::default());
            }
            225 => mixer(e.data, &mut song.inserts),
            204 | 149 | 235 => {
                let Some(i) = song.inserts.last_mut() else { continue };
                match e.id {
                    204 => i.name = named(&e),
                    149 => i.colour = e.value,
                    _ => i.to = e.data.iter().enumerate().filter(|(_, on)| **on > 0).map(|(k, _)| k).collect(),
                }
            }
            _ if !mixing => {
                if let Some(c) = song.channels.get_mut(&chan) {
                    channel(c, &e, wide, &mut plugin);
                }
            }
            _ => {}
        }
    }
    song
}

fn arrangement(song: &mut Song) -> &mut Arr {
    if song.arrangements.is_empty() {
        song.arrangements.push(Arr::default());
    }
    let n = song.arrangements.len() - 1;
    &mut song.arrangements[n]
}

/// An event about channel `c`.
fn channel(c: &mut Chan, e: &Event, wide: bool, plugin: &mut String) {
    match e.id {
        0 => c.off = e.value == 0,
        21 => {
            c.is = match e.value {
                2 => Is::Generator,
                3 => Is::Layer,
                4 => Is::Audio,
                5 => Is::Automation,
                _ => Is::Sampler,
            };
        }
        203 | 192 => {
            c.name = text(e.data, wide);
            c.plugin = std::mem::take(plugin);
        }
        128 => c.colour = e.value,
        196 => c.path = text(e.data, wide),
        104 => c.strip = e.value as u16 as i16,
        94 => c.children.push(e.value as usize),
        132 => c.cut = e.value,
        145 => c.group = e.value,
        219 => {
            c.pan = (u32_at(e.data, 0) as f32 / 6400.0 - 1.0).clamp(-1.0, 1.0);
            c.volume = u32_at(e.data, 4) as f32 / UNITY;
        }
        234 => {
            let n = u32_at(e.data, 17) as usize;
            let of = |p: &[u8; 24]| (f64_at(p, 0), f64_at(p, 8), f32::from_bits(u32_at(p, 16)));
            c.points = e.data.get(21..).unwrap_or_default().as_chunks::<24>().0.iter().take(n).map(of).collect();
        }
        _ => {}
    }
}

/// A note record: place, flags, channel, length, key, group, then a byte each of fine pitch, release, MIDI channel,
/// pan, velocity and two controls.
fn note(d: &[u8; 24], ppq: u32) -> (usize, Note) {
    let at = tick(u32_at(d, 0), ppq);
    // A step of the rack is a note with no length.
    let len = u32_at(d, 8);
    let n = Note {
        carry: u16_at(d, 4) & 8 != 0,
        fine: (i16::from(d[16]) - 120).clamp(-100, 100) as i8,
        release: d[18].min(127),
        // Its colour is its channel; the first of the sixteen is what a note has when none was picked.
        colour: match d[19] & 0xf {
            0 => 0,
            c => c + 1,
        },
        pan: (i16::from(d[20]) - 64).clamp(-64, 63) as i8,
        modulation: d[22].saturating_sub(128).min(127),
        mod_y: d[23].saturating_sub(128).min(127),
        ..Note::new(at, if len == 0 { 0 } else { tick(len, ppq).max(1) }, d[12].min(127), d[21].min(127))
    };
    (usize::from(u16_at(d, 6)), n)
}

/// Clip records of 32 bytes, or longer in newer files: the size is the one at which each has its number in place.
fn placed(d: &[u8], tracks: usize) -> Vec<Placed> {
    let fits = |n: &usize| d.len().is_multiple_of(*n) && d.chunks_exact(*n).all(|c| u16_at(c, 4) == PATTERNS);
    let Some(size) = [88, 60, 32].into_iter().find(fits) else { return Vec::new() };
    let one = |c: &[u8]| Placed {
        at: u32_at(c, 0),
        item: u16_at(c, 6),
        len: u32_at(c, 8),
        // Counted from the last track up.
        track: (tracks - 1).saturating_sub(usize::from(u16_at(c, 12))),
        group: u16_at(c, 14),
        muted: u16_at(c, 18) & 0x2000 != 0,
        window: [c[24], c[25], c[26], c[27]],
    };
    d.chunks_exact(size).map(one).collect()
}

/// A link from an automation channel to a knob: we keep those of volumes and pans.
fn link(d: &[u8], song: &mut Song) {
    let (from, param, place) = (usize::from(u16_at(d, 2)), u16_at(d, 8), u16_at(d, 10));
    let to = match (strip_of(place), param & 0xff) {
        (Some(n), VOLUME) => Some(ParamId::new(n as u16, Slot::Strip, STRIP_GAIN)),
        (Some(n), PAN) => Some(ParamId::new(n as u16, Slot::Strip, STRIP_PAN)),
        (None, 0) => Some(ParamId::new(place, Slot::Source, CHANNEL_VOLUME)),
        (None, 1) => Some(ParamId::new(place, Slot::Source, CHANNEL_PAN)),
        _ => None,
    };
    if let Some(id) = to {
        song.links.insert(from, id);
    }
}

/// The mixer's knobs, 12 bytes each: the knob, its strip and its value.
fn mixer(d: &[u8], inserts: &mut [Ins]) {
    for r in d.as_chunks::<12>().0 {
        let (param, value) = (u16::from(r[4]), u32_at(r, 8) as i32 as f32);
        let Some(i) = strip_of(u16_at(r, 6)).and_then(|n| inserts.get_mut(n)) else { continue };
        match param {
            VOLUME => i.volume = Some(value),
            PAN => i.pan = (value / 6400.0).clamp(-1.0, 1.0),
            64..VOLUME => {
                i.levels.insert(usize::from(param - 64), value);
            }
            _ => {}
        }
    }
}

/// The song made a project of ours.
fn ours(mut song: Song, ppq: u32, path: &Path) -> Read {
    let (mut find, mut lost) = (Finder::new(path), Vec::new());
    let mut p = Project {
        name: song.title.clone(),
        about: [&song.author, &song.comments]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n"),
        bpm: song.bpm.clamp(20.0, 300.0),
        sig: (song.sig.0.clamp(1, 16) as u8, song.sig.1.clamp(1, 16) as u8),
        swing: song.swing.clamp(0.0, 1.0),
        channels: Vec::new(),
        patterns: Vec::new(),
        clips: Vec::new(),
        ..Project::default()
    };
    let strips = strips(&mut p, &song, &mut lost);
    // The rack's channels; audio and automation have clips only.
    let mut place = HashMap::new();
    let mut replaced = BTreeSet::new();
    for (&id, c) in song.channels.iter().filter(|(_, c)| !matches!(c.is, Is::Audio | Is::Automation)) {
        let sound = match c.is {
            Is::Sampler if !c.path.is_empty() => Sound::Sample(find.find(&c.path), sound::Edit::default()),
            Is::Layer => Sound::Drum(0),
            _ => {
                let what = if c.plugin.trim().is_empty() { "An empty sampler" } else { c.plugin.as_str() };
                replaced.insert(what.to_owned());
                stand_in(c)
            }
        };
        let name = if c.name.trim().is_empty() { format!("Channel {}", id + 1) } else { c.name.clone() };
        let mut ch = Channel::new(&name, sound);
        ch.volume = if c.is == Is::Layer { 0.0 } else { (c.volume.max(0.0).powf(2.4)).min(1.0) };
        (ch.pan, ch.mute) = (c.pan, c.off);
        ch.strip = usize::try_from(c.strip).ok().and_then(|n| strips.get(&n)).copied().unwrap_or(0);
        ch.colour = colour(c.colour.swap_bytes() >> 8);
        // Those every project starts with say no more than what a channel is.
        let group = song.groups.get(c.group as usize).map_or("", |g| g.trim());
        if !["Unsorted", "Audio", "Audio clips", "Automation", "Automation clips", "Generators"].contains(&group) {
            ch.group = group.to_owned();
        }
        // Only a channel that cuts its own group is cut by it here.
        let (cut, by) = (c.cut & 0xffff, c.cut >> 16);
        ch.play.cut = if cut == by { cut.min(99) as u8 } else { 0 };
        place.insert(id, p.channels.len());
        p.channels.push(ch);
    }
    if p.channels.is_empty() {
        p.channels.push(Channel::new("Kick", Sound::Drum(0)));
    }
    for (id, c) in &song.channels {
        if let (Some(&i), true) = (place.get(id), c.is == Is::Layer) {
            p.channels[i].layers = c.children.iter().filter_map(|k| place.get(k)).copied().collect();
        }
    }
    if !replaced.is_empty() {
        let names: Vec<String> = replaced.into_iter().collect();
        lost.push(format!("Played by a synth of ours: {}", names.join(", ")));
    }
    let pats = patterns(&mut p, &song, &place, ppq);
    if song.arrangements.is_empty() {
        song.arrangements.push(Arr::default());
    }
    let mut unknown = BTreeSet::new();
    p.arrangements.clear();
    for (n, a) in song.arrangements.iter().enumerate() {
        let mut out = crate::create::Arrangement { id: n as u32, name: a.name.clone(), ..Default::default() };
        if out.name.is_empty() {
            out.name = format!("Arrangement {}", n + 1);
        }
        for c in &a.clips {
            if let Some(clip) = clip(c, &song, &place, &pats, &strips, &mut find, (ppq, p.bpm), &mut unknown) {
                out.clips.push(clip);
            }
        }
        for m in &a.markers {
            let at = tick(m.at, ppq) / STEP;
            match m.sig {
                Some((a, b)) if n == 0 => p.metre.push((at, (a.clamp(1, 16) as u8, b.clamp(1, 16) as u8))),
                Some(_) => {}
                None => out.markers.push(Marker { at, name: m.name.clone() }),
            }
        }
        out.markers.sort_by_key(|m| m.at);
        p.arrangements.push(out);
    }
    crate::create::number_arrangements(&mut p.arrangements);
    p.metre.sort_by_key(|m| m.0);
    p.metre.dedup_by_key(|m| m.0);
    if !unknown.is_empty() {
        let names: Vec<String> = unknown.into_iter().collect();
        lost.push(format!("Automation of knobs we do not have: {}", names.join(", ")));
    }
    let named = |t: &Track| *t != Track::default();
    p.tracks = std::mem::take(&mut song.arrangements[0].tracks);
    let used = p.tracks.iter().rposition(named).map_or(0, |i| i + 1);
    p.tracks.truncate(used);
    p.arrangement = 0;
    let first = &mut p.arrangements[0];
    (p.clips, p.markers) = (std::mem::take(&mut first.clips), std::mem::take(&mut first.markers));
    find.tell(&mut lost);
    Read { project: p, lost }
}

/// The mixer strips in use, by the place each had; the master is the first.
fn strips(p: &mut Project, song: &Song, lost: &mut Vec<String>) -> HashMap<usize, usize> {
    let mut used: BTreeSet<usize> = [0].into();
    used.extend(song.channels.values().filter_map(|c| usize::try_from(c.strip).ok()));
    for (n, i) in song.inserts.iter().enumerate() {
        if !i.name.is_empty() || !i.slots.is_empty() {
            used.insert(n);
        }
    }
    // What a strip in use plays into is in use too.
    let mut todo: Vec<usize> = used.iter().copied().collect();
    while let Some(n) = todo.pop() {
        for &t in song.inserts.get(n).map_or(&[][..], |i| &i.to) {
            if used.insert(t) {
                todo.push(t);
            }
        }
    }
    let place: HashMap<usize, usize> = used.iter().enumerate().map(|(k, &n)| (n, k)).collect();
    let mut gone = BTreeSet::new();
    p.strips = used
        .iter()
        .map(|&n| {
            let Some(i) = song.inserts.get(n) else { return Strip::new(&format!("Insert {n}")) };
            let name = match (n, i.name.is_empty()) {
                (_, false) => i.name.clone(),
                (0, _) => "Master".into(),
                _ => format!("Insert {n}"),
            };
            let mut s = Strip::new(&name);
            // Over unity, the rest goes on the trim.
            let gain = fader(i.volume.unwrap_or(UNITY));
            (s.volume, s.trim) = (gain.min(1.0), 20.0 * gain.max(1.0).log10());
            (s.pan, s.colour) = (i.pan, if i.colour == 0 { 0 } else { colour(i.colour.swap_bytes() >> 8) });
            for (&k, name) in &i.slots {
                match effect(name).filter(|_| k < SLOTS) {
                    Some(kind) => {
                        let at = EffectKind::ALL.iter().position(|e| *e == kind).unwrap_or(0);
                        s.inserts[k] = Insert::new(at as u8 + 1);
                    }
                    None => _ = gone.insert(name.clone()),
                }
            }
            // The first way out is the output, the others sends; a strip with none is heard nowhere.
            let ways: Vec<usize> = i.to.iter().filter_map(|t| place.get(t)).copied().collect();
            let out = if ways.contains(&0) { Some(0) } else { ways.first().copied() };
            s.output = out.unwrap_or(if n == 0 { 0 } else { crate::create::NOWHERE });
            let level = |t: usize| {
                let from = used.iter().nth(t).and_then(|t| i.levels.get(t)).copied().unwrap_or(UNITY);
                fader(from).min(1.0)
            };
            s.sends = ways
                .iter()
                .filter(|&&t| Some(t) != out)
                .map(|&to| SendTo { to, level: level(to), pre: false })
                .collect();
            s
        })
        .collect();
    if song.inserts.iter().any(|i| !i.slots.is_empty()) {
        lost.push("Effects start at settings of ours".into());
    }
    if !gone.is_empty() {
        lost.push(format!("Effects we have no match for: {}", gone.into_iter().collect::<Vec<_>>().join(", ")));
    }
    place
}

/// The patterns in their order, by the number each had.
fn patterns(p: &mut Project, song: &Song, place: &HashMap<usize, usize>, ppq: u32) -> HashMap<usize, usize> {
    let mut out = HashMap::new();
    for (&id, q) in &song.patterns {
        let last = q.notes.iter().map(|(_, n)| n.at + n.len.max(1)).max().unwrap_or(0);
        let ticks = if q.len > 0 { tick(q.len, ppq) } else { last.div_ceil(PPQ * 4) * PPQ * 4 };
        let name = if q.name.is_empty() { format!("Pattern {id}") } else { q.name.clone() };
        let len = ticks.div_ceil(STEP).clamp(16, crate::create::MOST_STEPS);
        let mut pat = Pattern::new(name, p.channels.len(), len);
        pat.colour = colour(q.colour.swap_bytes() >> 8);
        for (from, n) in &q.notes {
            let Some(&c) = place.get(from) else { continue };
            let k = (n.at / STEP) as usize;
            let step = n.len == 0 && n.pitch == 60 && n.at.is_multiple_of(STEP);
            if step && k < pat.steps[c].len() && pat.steps[c][k] == 0 {
                pat.steps[c][k] = n.vel.max(1);
                let plain = Hit::default();
                let Note { pan, fine, modulation, mod_y, release, .. } = *n;
                let h = Hit { pan, fine, modulation, mod_y, release, ..plain };
                if h != plain {
                    *pat.hit_mut(c, k) = h;
                }
            } else {
                pat.notes[c].push(Note { len: if n.len == 0 { STEP } else { n.len }, ..*n });
            }
        }
        out.insert(id, p.patterns.len());
        p.patterns.push(pat);
    }
    if p.patterns.is_empty() {
        p.patterns.push(Pattern::new("Pattern 1".into(), p.channels.len(), 16));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn clip(
    c: &Placed,
    song: &Song,
    place: &HashMap<usize, usize>,
    pats: &HashMap<usize, usize>,
    strips: &HashMap<usize, usize>,
    find: &mut Finder,
    (ppq, bpm): (u32, f32),
    unknown: &mut BTreeSet<String>,
) -> Option<Clip> {
    let (at, len) = (tick(c.at, ppq), tick(c.len, ppq).max(1));
    let start = i32::from_le_bytes(c.window);
    let (kind, offset) = if c.item >= PATTERNS {
        (Kind::Pattern(*pats.get(&usize::from(c.item - PATTERNS))?), tick(start.max(0) as u32, ppq))
    } else {
        let from = song.channels.get(&usize::from(c.item))?;
        let into = f32::from_le_bytes(c.window).max(0.0);
        match from.is {
            Is::Automation => {
                let Some(param) = song.links.get(&usize::from(c.item)).and_then(|id| ours_of(*id, place, strips))
                else {
                    unknown.insert(from.name.clone());
                    return None;
                };
                let beats = f64::from(len) / f64::from(PPQ);
                (Kind::Automation { param, points: points(&from.points, f64::from(into), beats, param) }, 0)
            }
            // An audio clip's start is in milliseconds.
            _ if !from.path.is_empty() => {
                (Kind::Audio(find.find(&from.path)), (into / 60_000.0 * bpm * PPQ as f32) as u32)
            }
            _ => return None,
        }
    };
    let mut out = Clip::new(c.track, 0, 1, kind);
    out.set_ticks(at, len, offset);
    (out.mute, out.group) = (c.muted, c.group.into());
    Some(out)
}

/// The knob as our project names it.
fn ours_of(id: ParamId, place: &HashMap<usize, usize>, strips: &HashMap<usize, usize>) -> Option<ParamId> {
    let from = if crate::create::knobs::of_channel(id) { place } else { strips };
    from.get(&usize::from(id.strip)).map(|&n| ParamId { strip: n as u16, ..id })
}

/// Points as shares of a clip `beats` long that starts `into` beats after the first of them. The bend kept with a point
/// is that of the line to it.
fn points(all: &[(f64, f64, f32)], into: f64, beats: f64, param: ParamId) -> Vec<Point> {
    let mut at = 0.0;
    let mut out: Vec<Point> = Vec::with_capacity(all.len());
    for &(after, level, bend) in all {
        at += after;
        if let Some(last) = out.last_mut() {
            last.ease = Ease::Curve(bend.clamp(-1.0, 1.0));
        }
        let level = match param.index {
            // A fader's travel goes to a quarter over unity.
            STRIP_GAIN if param.slot == Slot::Strip => fader(level as f32 * UNITY * 1.25).min(1.0),
            _ => level as f32,
        };
        out.push(Point::new(((at - into) / beats) as f32, level.clamp(0.0, 1.0)));
    }
    // Those outside the clip are drawn up to its ends.
    let edge = |f: f32| crate::create::level_at(&out, f);
    let (first, last) = (edge(0.0), edge(1.0));
    let past = |q: &Point| q.at > 1.0;
    if out.iter().any(|q| q.at < 0.0) {
        out.retain(|q| q.at > 0.0);
        out.insert(0, Point::new(0.0, first));
    }
    if out.iter().any(past) {
        out.retain(|q| !past(q));
        out.push(Point::new(1.0, last));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project's file written an event at a time.
    #[derive(Default)]
    struct File(Vec<u8>);

    impl File {
        fn n(mut self, id: u8, v: u32) -> Self {
            self.0.push(id);
            let len = [1, 2, 4][usize::from(id) / 64];
            self.0.extend(&v.to_le_bytes()[..len]);
            self
        }

        fn data(mut self, id: u8, d: &[u8]) -> Self {
            self.0.push(id);
            let mut n = d.len();
            while n >= 0x80 {
                self.0.push(n as u8 | 0x80);
                n >>= 7;
            }
            self.0.push(n as u8);
            self.0.extend(d);
            self
        }

        fn text(self, id: u8, t: &str) -> Self {
            let wide: Vec<u8> = t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            self.data(id, &wide)
        }

        fn end(self) -> Vec<u8> {
            let mut out = b"FLhd\x06\0\0\0\0\0\x02\0\x60\0FLdt".to_vec();
            out.extend((self.0.len() as u32).to_le_bytes());
            out.extend(self.0);
            out
        }
    }

    fn note(at: u32, flags: u16, chan: u16, len: u32, key: u8, vel: u8) -> Vec<u8> {
        let mut d =
            [at.to_le_bytes(), [0; 4], len.to_le_bytes(), [0; 4], [120, 0, 64, 0], [64, vel, 128, 128]].concat();
        d[4..6].copy_from_slice(&flags.to_le_bytes());
        d[6..8].copy_from_slice(&chan.to_le_bytes());
        d[12] = key;
        d
    }

    #[test]
    fn a_notes_colour_comes_along_as_its_channel() {
        let mut d = note(0, 0, 0, 48, 60, 100);
        let mut of = |channel: u8| {
            d[19] = channel;
            super::note(d.as_slice().try_into().unwrap(), 96).1.colour
        };
        // The bit over the sixteen says the note glides, not where it goes.
        assert_eq!([of(0), of(1), of(15), of(16), of(17)], [0, 2, 16, 0, 2]);
    }

    fn clip(at: u32, item: u16, len: u32, track: u16, window: [u8; 4]) -> Vec<u8> {
        let mut d = vec![0u8; 60];
        d[..4].copy_from_slice(&at.to_le_bytes());
        d[4..6].copy_from_slice(&PATTERNS.to_le_bytes());
        d[6..8].copy_from_slice(&item.to_le_bytes());
        d[8..12].copy_from_slice(&len.to_le_bytes());
        d[12..14].copy_from_slice(&(499 - track).to_le_bytes());
        d[24..28].copy_from_slice(&window);
        d
    }

    fn knob(param: u8, strip: u16, value: i32) -> Vec<u8> {
        let mut d = vec![0u8; 12];
        d[4] = param;
        d[6..8].copy_from_slice(&(0x2000 + strip * 64).to_le_bytes());
        d[8..].copy_from_slice(&value.to_le_bytes());
        d
    }

    /// Two channels, a layer, an audio clip and an automation of the drums' strip, 96 ticks a beat.
    fn song() -> Vec<u8> {
        let mut ride = vec![0u8; 17];
        ride.extend(2u32.to_le_bytes());
        for (after, level) in [(0.0f64, 0.0f64), (4.0, 0.8)] {
            ride.extend(after.to_le_bytes());
            ride.extend(level.to_le_bytes());
            ride.extend(0f32.to_le_bytes());
            ride.extend([0; 4]);
        }
        let mut link = vec![0u8; 20];
        link[2] = 4;
        link[8] = VOLUME as u8;
        link[10..12].copy_from_slice(&(0x2000u16 + 64).to_le_bytes());
        let levels = |pan: u32, volume: u32| [pan.to_le_bytes(), volume.to_le_bytes()].concat();
        let notes = [note(0, 0, 0, 0, 60, 100), note(24, 0, 0, 0, 60, 80), note(0, 8, 1, 48, 43, 90)].concat();
        let clips = [
            clip(0, PATTERNS + 1, 384, 0, [0xff; 4]),
            clip(384, PATTERNS + 1, 192, 0, 96i32.to_le_bytes()),
            clip(0, 3, 384, 1, 500f32.to_le_bytes()),
            clip(0, 4, 384, 2, (-1f32).to_le_bytes()),
        ];
        File::default()
            .data(199, b"20.8.4.1000\0")
            .n(156, 128_000)
            .n(11, 64)
            .text(194, "Test song")
            .text(231, "Unsorted")
            .text(231, "Drums")
            .n(65, 1)
            .data(224, &notes)
            .text(193, "Groove")
            .n(64, 0)
            .n(21, 0)
            .text(201, "")
            .text(203, "Kick")
            .n(145, 1)
            .n(104, 1)
            .data(219, &levels(0, 12_800))
            .text(196, "C:\\Samples\\Kick 1.wav")
            .n(64, 1)
            .n(21, 2)
            .text(201, "Sytrus")
            .text(203, "Lead")
            .n(104, 0)
            .n(64, 2)
            .n(21, 3)
            .text(203, "Both")
            .n(94, 0)
            .n(94, 1)
            .n(64, 3)
            .n(21, 4)
            .text(203, "Vocal")
            .text(196, "D:/x/vocal.wav")
            .n(64, 4)
            .n(21, 5)
            .text(203, "Drums ride")
            .data(234, &ride)
            .data(227, &link)
            .n(99, 0)
            .text(241, "Main")
            .data(233, &clips.concat())
            .n(148, 384)
            .text(205, "Drop")
            .n(148, 0x0800_0180)
            .n(33, 3)
            .n(34, 4)
            .data(238, &[[1, 0, 0, 0], 0x0000_00ffu32.to_le_bytes(), [0; 4], [1, 0, 0, 0]].concat())
            .text(239, "Beat")
            .data(236, &[0; 12])
            .data(235, &[0])
            .data(236, &[0; 12])
            .text(204, "Drums")
            .text(201, "Fruity Reeverb 2")
            .n(98, 2)
            .text(201, "Fruity Peak Controller")
            .n(98, 3)
            .data(235, &[1, 0, 1])
            .data(236, &[0; 12])
            .data(235, &[1])
            .data(225, &[knob(192, 1, 16_000), knob(193, 1, -3200), knob(66, 1, 6400)].concat())
            .end()
    }

    #[test]
    fn an_effects_longer_name_counts_before_its_kind() {
        let of = |n: &str| effect(n).map(|k| k.name());
        assert_eq!(of("Fruity Multiband Compressor"), Some("Multiband"));
        assert_eq!(of("Multiband Delay"), Some("Bands"));
        assert_eq!(of("Fruity Delay Bank"), Some("Taps"));
        assert_eq!(of("Pitch Shifter"), Some("Pitch"));
        assert_eq!(of("Distructor"), Some("Heat"));
        assert_eq!(of("Fruity Peak Controller"), None);
        for (i, (word, _)) in EFFECTS.iter().enumerate() {
            let hidden = EFFECTS[..i].iter().find(|(w, _)| word.contains(w));
            assert_eq!(hidden, None, "{word} is never reached");
        }
    }

    #[test]
    fn a_project_keeps_its_notes_clips_mixer_and_automation() {
        let dir = std::env::temp_dir().join(format!("create-flp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("audio")).unwrap();
        std::fs::write(dir.join("audio/kick 1.WAV"), b"x").unwrap();
        let file = dir.join("song.flp");
        std::fs::write(&file, song()).unwrap();
        let Read { project: p, lost } = crate::create::import::open(&file).unwrap();
        assert_eq!((p.name.as_str(), p.bpm, p.swing), ("Test song", 128.0, 0.5));
        let names: Vec<&str> = p.channels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Kick", "Lead", "Both"]);
        let Sound::Sample(kick, _) = &p.channels[0].sound else { panic!() };
        assert_eq!(kick, &dir.join("audio/kick 1.WAV"), "found by its name, whatever its letters' case");
        assert_eq!((p.channels[0].pan, p.channels[0].volume, p.channels[0].strip), (-1.0, 1.0, 1));
        assert_eq!(p.channels[2].layers, [0, 1]);
        assert_eq!((p.channels[0].group.as_str(), p.channels[1].group.as_str()), ("Drums", ""));
        let pat = &p.patterns[0];
        assert_eq!((pat.name.as_str(), &pat.steps[0][..3], pat.len), ("Groove", &[100, 80, 0][..], 16));
        assert_eq!(pat.notes[1], [Note { carry: true, ..Note::new(0, 48, 43, 90) }]);
        let at: Vec<(usize, u32, u32, u32)> = p.clips.iter().map(|c| (c.track, c.at, c.len, c.offset)).collect();
        assert_eq!(
            at,
            [(0, 0, 16, 0), (0, 16, 8, 4), (1, 0, 16, 4), (2, 0, 16, 0)],
            "half a second in is a beat and a bit"
        );
        let Kind::Automation { param, points } = &p.clips[3].kind else { panic!() };
        assert_eq!(*param, ParamId::new(1, Slot::Strip, STRIP_GAIN));
        assert!(points[0].level == 0.0 && (points[1].at, points[1].level) == (1.0, 1.0), "0.8 of the travel is unity");
        assert_eq!((p.markers[0].name.as_str(), p.markers[0].at, &p.metre), ("Drop", 16, &vec![(16, (3, 4))]));
        assert_eq!((p.tracks[0].name.as_str(), p.tracks[0].colour), ("Beat", 1));
        let s = &p.strips[1];
        assert_eq!((s.name.as_str(), s.volume, s.pan, s.output), ("Drums", 1.0, -0.5, 0));
        assert!((s.trim - 5.6).abs() < 0.05, "over unity goes on the trim: {}", s.trim);
        assert_eq!(crate::create::effect_kind(s.inserts[2].kind), Some(&EffectKind::Reverb));
        assert_eq!((s.sends.len(), s.sends[0].to), (1, 2));
        let told = lost.join("; ");
        for what in ["Sytrus", "Peak Controller", "1 sounds were not found"] {
            assert!(told.contains(what), "{told}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_file_is_refused_or_read_as_far_as_it_goes() {
        let whole = song();
        for n in 0..whole.len() {
            let _ = read(&whole[..n], Path::new("x.flp"));
        }
        let mut x = 12_345u32;
        for _ in 0..3000 {
            let mut bad = whole.clone();
            for _ in 0..4 {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let at = 22 + (x >> 8) as usize % (bad.len() - 22);
                bad[at] = x as u8;
            }
            if let Ok(mut r) = read(&bad, Path::new("x.flp")) {
                r.project.mend();
                let _ = r.project.song_steps();
            }
        }
        assert!(read(b"RIFF", Path::new("x.flp")).is_err());
    }

    #[test]
    #[ignore = "reads the project named in IMPORT"]
    fn a_real_project_is_read() {
        let Ok(file) = std::env::var("IMPORT") else { return };
        let Read { project: p, lost } = crate::create::import::open(Path::new(&file)).unwrap();
        println!("{} at {} BPM, {:?}", p.name, p.bpm, p.sig);
        for c in &p.channels {
            println!("channel {} {:?} vol {} to {}", c.name, c.sound, c.volume, c.strip);
        }
        for q in &p.patterns {
            let notes: usize = q.notes.iter().map(Vec::len).sum();
            println!("pattern {} {} steps, {notes} notes", q.name, q.len);
        }
        for s in &p.strips {
            let fx: Vec<&str> =
                s.inserts.iter().filter(|i| i.kind > 0).map(|i| crate::create::insert_name(i.kind)).collect();
            println!(
                "strip {} vol {:.2} trim {:.1} pan {:.2} out {} sends {:?} {fx:?}",
                s.name, s.volume, s.trim, s.pan, s.output, s.sends
            );
        }
        for c in p.clips.iter().take(12) {
            println!("clip {} at {} len {} from {} {:?}", c.track, c.at, c.len, c.offset, c.kind);
        }
        println!(
            "{} clips, markers {:?}, tracks {:?}",
            p.clips.len(),
            p.markers,
            p.tracks.iter().map(|t| &t.name).collect::<Vec<_>>()
        );
        println!("lost: {lost:?}");
    }
}
