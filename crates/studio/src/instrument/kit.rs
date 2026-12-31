//! A set of pads: each on its key from C1 up, playing layers of samples or the built-in drums, with a level, pitch,
//! envelope and tone of its own. A loop cut into slices is a set of pads too, one a slice.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::region::{Envelope, Motion, Pass, Region, Tone};
use super::sampler::FIRST_SLICE_KEY;
use crate::dsp::Noise;

/// Pads shown at once, and the most a kit has.
pub const BANK: usize = 16;
pub const PADS: usize = 64;
/// The most layers a pad has.
pub const LAYERS: usize = 8;

/// Where a layer's sound comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    /// One of the built-in drums, by its place in [`super::DRUM_PARTS`].
    Drum(u8),
    /// One of the designed drums, by its preset's name.
    Made(String),
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub source: Source,
    /// The part of it played, as shares of its length.
    #[serde(default = "whole")]
    pub part: (f32, f32),
    /// The softest touch it answers to (1 to 127), up to where the next layer starts, when touches choose.
    #[serde(default = "softest")]
    pub from: u8,
    /// Decibels, semitones, and -1 to 1, over its pad's.
    #[serde(default)]
    pub gain: f32,
    #[serde(default)]
    pub semis: f32,
    #[serde(default)]
    pub pan: f32,
    /// Backwards against its pad.
    #[serde(default)]
    pub reverse: bool,
}

fn whole() -> (f32, f32) {
    (0.0, 1.0)
}

fn softest() -> u8 {
    1
}

impl Layer {
    pub fn new(source: Source) -> Self {
        Self { source, part: whole(), from: 1, gain: 0.0, semis: 0.0, pan: 0.0, reverse: false }
    }
}

/// Which of its layers a pad plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    /// The one for how hard it is hit.
    #[default]
    Touch,
    All,
    Turns,
    Random,
}

impl Order {
    pub const ALL: [Order; 4] = [Order::Touch, Order::All, Order::Turns, Order::Random];

    pub fn name(self) -> &'static str {
        match self {
            Order::Touch => "by touch",
            Order::All => "all",
            Order::Turns => "in turn",
            Order::Random => "at random",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pad {
    pub name: String,
    /// The key it plays on; none is its own place's, from C1 up.
    pub key: Option<u8>,
    /// Its colour, a place in the palette; 0 is none of its own.
    pub colour: u8,
    /// The mixer strip it goes to, by its place in the project; none is its channel's.
    pub strip: Option<usize>,
    pub layers: Vec<Layer>,
    pub order: Order,
    /// Decibels, -1 to 1, and semitones.
    pub gain: f32,
    pub pan: f32,
    pub semis: f32,
    /// Milliseconds; a decay of 0 rings to the end, any other falls to `sustain` (0 to 1).
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    /// Below 0 dulls it, above 0 thins it.
    pub tone: f32,
    /// A filter set by hand, in place of the tone.
    pub filter: Option<Tone>,
    /// What moves its pitch, filter and level as it plays.
    pub motion: Motion,
    /// How much a soft touch turns it down, 0 to 1.
    pub touch: f32,
    /// How fast it goes by at the same pitch, 1 as it is.
    pub speed: f32,
    pub reverse: bool,
    /// Plays only while it is held, instead of to its end.
    pub held: bool,
    /// Pads of the same group cut each other off; 0 is none.
    pub choke: u8,
    /// Another group it cuts, without being cut by it.
    pub cuts: u8,
    pub mute: bool,
    pub solo: bool,
}

impl Default for Pad {
    fn default() -> Self {
        Self {
            name: String::new(),
            key: None,
            colour: 0,
            strip: None,
            layers: Vec::new(),
            order: Order::Touch,
            gain: 0.0,
            pan: 0.0,
            semis: 0.0,
            attack: 0.0,
            hold: 0.0,
            decay: 0.0,
            sustain: 0.0,
            release: 60.0,
            tone: 0.0,
            filter: None,
            motion: Motion::default(),
            touch: 1.0,
            speed: 1.0,
            reverse: false,
            held: false,
            choke: 0,
            cuts: 0,
            mute: false,
            solo: false,
        }
    }
}

impl Pad {
    pub fn of(name: &str, source: Source) -> Self {
        Self { name: name.to_owned(), layers: vec![Layer::new(source)], ..Self::default() }
    }

    /// Another layer put over the rest, the touches shared evenly among them all; false when it holds no more.
    pub fn add(&mut self, source: Source) -> bool {
        if self.layers.len() >= LAYERS {
            return false;
        }
        self.layers.push(Layer::new(source));
        self.share_touches();
        true
    }

    pub fn remove(&mut self, layer: usize) {
        if layer < self.layers.len() {
            self.layers.remove(layer);
            self.share_touches();
        }
    }

    fn share_touches(&mut self) {
        let n = self.layers.len();
        for (i, l) in self.layers.iter_mut().enumerate() {
            l.from = (1 + i * 127 / n) as u8;
        }
    }

    /// Sets the softest touch of `layer`, kept between its neighbours'.
    pub fn touch_from(&mut self, layer: usize, from: u8) {
        if layer == 0 || layer >= self.layers.len() {
            return;
        }
        let least = self.layers[layer - 1].from + 1;
        let most = self.layers.get(layer + 1).map_or(127, |l| l.from - 1);
        self.layers[layer].from = from.clamp(least, most.max(least));
    }

    /// Its filter: the one set by hand, else the tone's, from open down to a rumble or up to a hiss.
    pub fn heard_tone(&self) -> Option<Tone> {
        if self.filter.is_some() || self.tone.abs() < 0.01 {
            return self.filter;
        }
        let far = (8.0 * self.tone.clamp(-1.0, 1.0)).exp2();
        let (pass, cutoff) = if self.tone < 0.0 { (Pass::Low, 20_000.0 * far) } else { (Pass::High, 20.0 * far) };
        Some(Tone { pass, cutoff, resonance: 0.2 })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kit {
    pub pads: Vec<Pad>,
    /// The loop whose slices the pads are, if it is one, in the order they come.
    pub cut: Option<PathBuf>,
    /// The tempo that loop was played at, and whether the slices are stretched to the song's.
    pub bpm: Option<f32>,
    pub fit: bool,
}

/// A slice where the loop had it, in beats at its own tempo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Played {
    pub beat: f64,
    pub beats: f64,
    pub key: u8,
}

/// The order a loop's slices are played in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    AsPlayed,
    /// The last slice first.
    Backwards,
    Shuffled,
    /// What is on the beat stays; some of the rest trade places.
    MixedUp,
    /// Some slices struck twice or three times in their time.
    Stuttered,
}

impl Turn {
    pub const ALL: [Turn; 5] = [Turn::AsPlayed, Turn::Backwards, Turn::Shuffled, Turn::MixedUp, Turn::Stuttered];

    pub fn name(self) -> &'static str {
        match self {
            Turn::AsPlayed => "As the loop plays",
            Turn::Backwards => "Last slice first",
            Turn::Shuffled => "Shuffled",
            Turn::MixedUp => "Mixed up, beats kept",
            Turn::Stuttered => "Stuttered",
        }
    }

    /// `slices` in this order, the loop's rhythm kept; another `seed` deals them out another way.
    pub fn of(self, mut slices: Vec<Played>, seed: u32) -> Vec<Played> {
        let mut noise = Noise::seeded(seed);
        let mut draw = |n: usize| ((noise.white() * 0.5 + 0.5) * n as f32) as usize % n.max(1);
        let trade = |s: &mut [Played], a: usize, b: usize| (s[a].key, s[b].key) = (s[b].key, s[a].key);
        let n = slices.len();
        match self {
            Turn::AsPlayed => {}
            Turn::Backwards => (0..n / 2).for_each(|i| trade(&mut slices, i, n - 1 - i)),
            Turn::Shuffled => (1..n).rev().for_each(|i| trade(&mut slices, i, draw(i + 1))),
            Turn::MixedUp => {
                let off: Vec<usize> =
                    (0..n).filter(|&i| (slices[i].beat - slices[i].beat.round()).abs() > 0.1).collect();
                // With every slice on a beat, the first of each bar stays.
                let off = if off.len() > 1 { off } else { (0..n).filter(|i| i % 4 != 0).collect() };
                for &i in &off {
                    if draw(3) > 0 {
                        trade(&mut slices, i, off[draw(off.len())]);
                    }
                }
            }
            Turn::Stuttered => {
                let times: Vec<u32> =
                    (0..n).map(|i| if i > 0 && draw(3) == 0 { 2 + draw(2) as u32 } else { 1 }).collect();
                let split = |(s, of): (Played, u32)| {
                    let beats = s.beats / f64::from(of);
                    (0..of).map(move |k| Played { beat: s.beat + beats * f64::from(k), beats, ..s })
                };
                slices = slices.into_iter().zip(times).flat_map(split).collect();
            }
        }
        slices
    }
}

impl Kit {
    /// The key pad `i` plays on, and the pad a key plays.
    pub fn key(i: usize) -> u8 {
        FIRST_SLICE_KEY + i.min(PADS - 1) as u8
    }

    pub fn pad_of(key: u8) -> Option<usize> {
        key.checked_sub(FIRST_SLICE_KEY).map(usize::from).filter(|i| *i < PADS)
    }

    /// The key pad `i` of this kit plays on: one of its own, or its place's.
    pub fn key_of(&self, i: usize) -> u8 {
        self.pads.get(i).and_then(|p| p.key).unwrap_or_else(|| Self::key(i))
    }

    /// The strips its pads go to past the channel's own, each once: its outputs, in order.
    pub fn strips(&self) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        for s in self.pads.iter().filter(|p| !p.layers.is_empty()).filter_map(|p| p.strip) {
            if !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// The built-in drums, on the keys drum patterns have them on.
    pub fn drums() -> Self {
        let mut kit = Self::default();
        for (n, (part, key)) in super::DRUM_PARTS.iter().zip(super::DRUM_KEYS).enumerate() {
            if let Some(i) = Self::pad_of(key) {
                *kit.pad_mut(i) = Pad::of(part, Source::Drum(n as u8));
            }
        }
        // An open hat stops as the closed one is hit.
        for i in [42, 46].into_iter().filter_map(Self::pad_of) {
            kit.pad_mut(i).choke = 1;
        }
        kit.pad_mut(BANK - 1);
        kit
    }

    /// Pad `i`, made with those before it if the kit has not got so far.
    pub fn pad_mut(&mut self, i: usize) -> &mut Pad {
        let i = i.min(PADS - 1);
        if self.pads.len() <= i {
            self.pads.resize(i + 1, Pad::default());
        }
        &mut self.pads[i]
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        self.pad_mut(a.max(b));
        self.pads.swap(a.min(PADS - 1), b.min(PADS - 1));
    }

    /// The first pad with nothing on it.
    pub fn free(&self) -> Option<usize> {
        let i = self.pads.iter().position(|p| p.layers.is_empty()).unwrap_or(self.pads.len());
        (i < PADS).then_some(i)
    }

    /// The loop in `file` cut into `parts` (shares of its length), one a pad; `bpm` is its tempo when known.
    pub fn slices(file: &Path, parts: &[(f32, f32)], bpm: Option<f32>) -> Self {
        let pads = parts.iter().take(PADS).enumerate().map(|(i, &part)| Pad {
            layers: vec![Layer { part, ..Layer::new(Source::File(file.to_owned())) }],
            name: (i + 1).to_string(),
            release: 10.0,
            ..Pad::default()
        });
        Self { pads: pads.collect(), cut: Some(file.to_owned()), bpm, fit: bpm.is_some() }
    }

    /// Whether pad `i` is a slice of the loop, and its part of it.
    pub fn slice(&self, i: usize) -> Option<(f32, f32)> {
        self.cut.as_ref()?;
        self.pads.get(i)?.layers.first().map(|l| l.part)
    }

    /// The part of its file the loop is.
    pub fn span(&self) -> Option<(f32, f32)> {
        // The pads at its ends may have been emptied.
        let mut parts = (0..self.pads.len()).filter_map(|i| self.slice(i));
        let first = parts.next()?;
        Some((first.0, parts.next_back().unwrap_or(first).1))
    }

    /// Cuts the same loop anew into `parts`; a slice that starts where one did keeps that one's settings.
    pub fn recut(&mut self, parts: &[(f32, f32)]) {
        let Some(file) = self.cut.clone() else { return };
        let new = Self::slices(&file, parts, self.bpm);
        let old = std::mem::replace(&mut self.pads, new.pads);
        for p in &mut self.pads {
            let part = p.layers[0].part;
            let same = |o: &&Pad| o.layers.first().is_some_and(|l| (l.part.0 - part.0).abs() < 1e-4);
            if let Some(o) = old.iter().find(same) {
                *p = o.clone();
                p.layers[0].part = part;
            }
        }
        self.number();
    }

    fn number(&mut self) {
        for (i, p) in self.pads.iter_mut().enumerate() {
            if p.name.parse::<usize>().is_ok() {
                p.name = (i + 1).to_string();
            }
        }
    }

    /// Cuts the slice under share `at` in two there; the pad that starts there, unless the kit is full or a cut is
    /// there already.
    pub fn cut_at(&mut self, at: f32) -> Option<usize> {
        let close = 1e-4;
        let i = (0..self.pads.len()).find(|&i| self.slice(i).is_some_and(|p| at > p.0 + close && at < p.1 - close))?;
        if self.pads.len() >= PADS {
            return None;
        }
        let mut after = self.pads[i].clone();
        self.pads[i].layers[0].part.1 = at;
        after.layers[0].part.0 = at;
        after.key = None;
        self.pads.insert(i + 1, after);
        self.number();
        Some(i + 1)
    }

    /// Takes away the cut slice `i` starts at: it goes to the slice before.
    pub fn join(&mut self, i: usize) -> bool {
        let Some(part) = self.slice(i).filter(|_| i > 0) else { return false };
        let Some(before) = self.pads[i - 1].layers.first_mut() else { return false };
        before.part.1 = part.1;
        self.pads.remove(i);
        self.number();
        true
    }

    /// Moves the cut slice `i` starts at, kept between its neighbours.
    pub fn move_cut(&mut self, i: usize, at: f32) {
        let Some(part) = self.slice(i) else { return };
        let least = 1e-3;
        let low = if i > 0 { self.slice(i - 1).map_or(0.0, |p| p.0 + least) } else { 0.0 };
        let at = at.clamp(low, (part.1 - least).max(low));
        self.pads[i].layers[0].part.0 = at;
        if let Some(before) = i.checked_sub(1).and_then(|k| self.pads[k].layers.first_mut()) {
            before.part.1 = at;
        }
    }

    /// Moves the end of the last slice, kept after its start.
    pub fn move_end(&mut self, at: f32) {
        let last = self.pads.iter_mut().rev().find_map(|p| p.layers.first_mut());
        if let Some(l) = last.filter(|_| self.cut.is_some()) {
            l.part.1 = at.min(1.0).max((l.part.0 + 1e-3).min(1.0));
        }
    }

    /// The slices as the loop played them, its file being `seconds` long, at its own tempo or else at `bpm`.
    pub fn played(&self, seconds: f64, bpm: f64) -> Vec<Played> {
        let beats = seconds * self.bpm.map_or(bpm, f64::from) / 60.0;
        let start = self.span().map_or(0.0, |s| s.0);
        (0..self.pads.len())
            .filter_map(|i| {
                let (a, b) = self.slice(i)?;
                let at = |share: f32| f64::from(share - start) * beats;
                Some(Played { beat: at(a), beats: at(b) - at(a), key: self.key_of(i) })
            })
            .collect()
    }

    /// Every place that names a file, to be read or changed.
    pub fn files(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        let layers = self.pads.iter_mut().flat_map(|p| &mut p.layers);
        let files = layers.filter_map(|l| if let Source::File(f) = &mut l.source { Some(f) } else { None });
        self.cut.iter_mut().chain(files)
    }

    /// The pads as a sampler's regions, `find` giving a source's place in the bank and its length in frames.
    pub fn regions(&self, mut find: impl FnMut(&Source) -> Option<(u32, usize)>) -> Vec<Region> {
        let solo = self.pads.iter().any(|p| p.solo);
        let strips = self.strips();
        let mut out = Vec::new();
        for (i, p) in self.pads.iter().enumerate().filter(|(_, p)| !p.mute && (p.solo || !solo)) {
            let n = p.layers.len();
            for (k, l) in p.layers.iter().enumerate() {
                let Some((sample, len)) = find(&l.source) else { continue };
                let frame = |share: f32| (f64::from(share.clamp(0.0, 1.0)) * len as f64).round() as usize;
                let next = p.layers.get(k + 1).map_or(127, |l| l.from.saturating_sub(1));
                let mut r = Region {
                    from: frame(l.part.0),
                    to: Some(frame(l.part.1)),
                    tune: p.semis + l.semis,
                    gain_db: p.gain + l.gain,
                    pan: (p.pan + l.pan).clamp(-1.0, 1.0),
                    reverse: p.reverse != l.reverse,
                    one_shot: !p.held,
                    choke: p.choke,
                    cuts: p.cuts,
                    envelope: Some(Envelope {
                        attack: p.attack,
                        hold: p.hold,
                        decay: p.decay.max(1.0),
                        sustain: if p.decay > 0.0 { p.sustain } else { 1.0 },
                        release: p.release,
                        ..Envelope::default()
                    }),
                    tone: p.heard_tone(),
                    motion: Some(p.motion).filter(Motion::moves),
                    touch: p.touch,
                    bpm: self.bpm.filter(|_| self.fit),
                    speed: p.speed,
                    output: p.strip.and_then(|s| strips.iter().position(|x| *x == s)).map_or(0, |n| n as u8 + 1),
                    ..Region::on_key(sample, self.key_of(i))
                };
                match p.order {
                    Order::Touch => r.velocities = (l.from, next),
                    Order::All => {}
                    Order::Turns => r.turn = Some((k as u8, n as u8)),
                    Order::Random => r.chance = (k as f32 / n as f32, (k + 1) as f32 / n as f32),
                }
                out.push(r);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: &str) -> Source {
        Source::File(n.into())
    }

    #[test]
    fn the_built_in_drums_are_on_their_keys() {
        let k = Kit::drums();
        assert_eq!(k.pads.len(), BANK);
        let r = k.regions(|s| match s {
            Source::Drum(n) => Some((u32::from(*n), 100)),
            _ => None,
        });
        let keys: Vec<u8> = r.iter().map(|r| r.keys.0).collect();
        let mut want = super::super::DRUM_KEYS.to_vec();
        want.sort_unstable();
        assert_eq!(keys, want);
        assert!(r.iter().all(|r| r.one_shot && r.to == Some(100)));
        assert_eq!(r.iter().filter(|r| r.choke == 1).count(), 2);
        assert_eq!(k.free(), Some(4));
    }

    #[test]
    fn layers_share_the_touches_or_take_turns() {
        let mut k = Kit::default();
        let p = k.pad_mut(2);
        for f in ["a", "b", "c"] {
            assert!(p.add(file(f)));
        }
        p.touch_from(2, 100);
        p.touch_from(1, 90);
        p.touch_from(2, 50);
        let all = |k: &Kit| k.regions(|_| Some((1, 10)));
        assert_eq!(all(&k).iter().map(|r| r.velocities).collect::<Vec<_>>(), [(1, 89), (90, 90), (91, 127)]);
        assert_eq!(all(&k)[0].keys, (38, 38));
        k.pads[2].order = Order::Turns;
        assert_eq!(all(&k)[2].turn, Some((2, 3)));
        k.pads[2].order = Order::Random;
        assert_eq!((all(&k)[0].chance.0, all(&k)[2].chance.1), (0.0, 1.0));
        k.pads[2].remove(0);
        assert_eq!(k.pads[2].layers.iter().map(|l| l.from).collect::<Vec<_>>(), [1, 64]);
        for _ in 0..LAYERS {
            k.pads[2].add(file("d"));
        }
        assert_eq!(k.pads[2].layers.len(), LAYERS);
    }

    #[test]
    fn muted_pads_and_those_not_soloed_are_silent() {
        let mut k = Kit::drums();
        k.pads[0].mute = true;
        let count = |k: &Kit| k.regions(|_| Some((1, 10))).len();
        assert_eq!(count(&k), 7);
        k.pads[2].solo = true;
        assert_eq!(count(&k), 1);
    }

    #[test]
    fn cuts_are_added_moved_and_taken_away() {
        let mut k = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.5), (0.5, 1.0)], Some(120.0));
        assert_eq!(k.cut_at(0.25), Some(1));
        assert_eq!(k.cut_at(0.25), None, "one is there");
        let parts = |k: &Kit| (0..k.pads.len()).filter_map(|i| k.slice(i)).collect::<Vec<_>>();
        assert_eq!(parts(&k), [(0.0, 0.25), (0.25, 0.5), (0.5, 1.0)]);
        assert_eq!(k.pads[2].name, "3");
        k.move_cut(1, 0.3);
        k.move_cut(2, 0.0);
        assert_eq!(parts(&k)[0], (0.0, 0.3));
        assert!(parts(&k)[1].1 > 0.3 && parts(&k)[1].1 == parts(&k)[2].0, "a cut stays after the one before");
        assert!(k.join(1) && !k.join(0));
        let mut own = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.5), (0.5, 1.0)], None);
        own.pads[0].key = Some(90);
        assert_eq!((own.cut_at(0.25), own.key_of(0), own.key_of(1)), (Some(1), 90, 37), "a key is one pad's");
        // The end goes no further than the file's, however close to it the last slice starts.
        let mut near = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.9995), (0.9995, 1.0)], None);
        near.move_end(0.2);
        assert_eq!(near.slice(1), Some((0.9995, 1.0)));
        // With its first and last pads emptied, the loop is what is left between them.
        let mut some = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.25), (0.25, 0.5), (0.5, 1.0)], None);
        (some.pads[0], some.pads[2]) = (Pad::default(), Pad::default());
        assert_eq!(some.span(), Some((0.25, 0.5)));
        assert_eq!((k.pads.len(), parts(&k)[0].0, parts(&k)[1].1), (2, 0.0, 1.0));
        // Two seconds at 120 are four beats.
        let k = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.25), (0.25, 1.0)], Some(120.0));
        let p = k.played(2.0, 90.0);
        assert_eq!((p[1].beat, p[1].beats, p[1].key), (1.0, 3.0, 37));
        assert_eq!(k.regions(|_| Some((1, 1000)))[1].bpm, Some(120.0));
        assert_eq!(Kit { bpm: None, ..k.clone() }.played(2.0, 90.0)[1].beat, 0.75);
        let mut k = k;
        k.pads[1].semis = 5.0;
        k.recut(&[(0.125, 0.25), (0.25, 0.5), (0.5, 0.75)]);
        assert_eq!(k.pads.iter().map(|p| p.semis).collect::<Vec<_>>(), [0.0, 5.0, 0.0], "kept where it starts");
        assert_eq!((k.span(), k.played(2.0, 90.0)[1].beat), (Some((0.125, 0.75)), 0.5));
    }

    #[test]
    fn slices_are_dealt_out_in_other_orders_in_the_loops_rhythm() {
        let s: Vec<Played> =
            (0..16).map(|i| Played { beat: f64::from(i) * 0.5, beats: 0.5, key: 36 + i as u8 }).collect();
        let keys = |t: Turn, seed| t.of(s.clone(), seed).iter().map(|p| p.key).collect::<Vec<_>>();
        assert_eq!(keys(Turn::AsPlayed, 1), (36..52).collect::<Vec<_>>());
        assert_eq!(keys(Turn::Backwards, 1), (36..52).rev().collect::<Vec<_>>());
        for t in [Turn::Shuffled, Turn::MixedUp] {
            let (a, b) = (keys(t, 1), keys(t, 2));
            assert!(a != b && a != keys(Turn::AsPlayed, 1), "{t:?}: {a:?}, {b:?}");
            let mut all = a.clone();
            all.sort_unstable();
            assert_eq!(all, keys(Turn::AsPlayed, 1), "each is played once");
            assert_eq!(a, keys(t, 1), "the same seed deals them the same way");
        }
        assert!(keys(Turn::MixedUp, 5).iter().step_by(2).eq((36..52).step_by(2).collect::<Vec<_>>().iter()));
        let st = Turn::Stuttered.of(s.clone(), 3);
        assert!(st.len() > 16);
        assert!((st.iter().map(|p| p.beats).sum::<f64>() - 8.0).abs() < 1e-9 && st[0] == s[0]);
        for t in Turn::ALL {
            assert!(t.of(Vec::new(), 9).is_empty() && !t.name().is_empty());
        }
    }

    #[test]
    fn a_pad_has_a_key_a_strip_and_a_shape_of_its_own() {
        let mut k = Kit::drums();
        k.pads[2].key = Some(60);
        (k.pads[0].strip, k.pads[2].strip, k.pads[3].strip) = (Some(3), Some(1), Some(3));
        let p = k.pad_mut(6);
        (p.hold, p.decay, p.sustain, p.speed, p.touch, p.cuts) = (5.0, 40.0, 0.5, 0.5, 0.25, 2);
        p.tone = -0.5;
        p.filter = Some(Tone { pass: Pass::Band, cutoff: 900.0, resonance: 0.6 });
        p.motion.pitch = 24.0;
        assert_eq!((k.key_of(2), k.key_of(3), k.key_of(40)), (60, 39, 76));
        assert_eq!(k.strips(), [3, 1]);
        let r = k.regions(|s| if let Source::Drum(n) = s { Some((u32::from(*n), 10)) } else { None });
        assert_eq!(r.iter().map(|r| r.output).collect::<Vec<_>>(), [1, 0, 2, 1, 0, 0, 0, 0]);
        assert_eq!(r[2].keys, (60, 60));
        let own = &r[4];
        let e = own.envelope.unwrap();
        assert_eq!((e.hold, e.decay, e.sustain), (5.0, 40.0, 0.5));
        assert_eq!((own.speed, own.touch, own.cuts, own.tone.unwrap().cutoff), (0.5, 0.25, 2, 900.0));
        assert_eq!((own.motion.unwrap().pitch, r[5].motion), (24.0, None), "a still pad leaves the knobs' to them");
    }

    #[test]
    fn a_kit_survives_json() {
        let mut k = Kit::drums();
        k.pad_mut(20).add(file("/x/clap.wav"));
        k.pads[20].tone = -0.5;
        k.swap(0, 20);
        let text = serde_json::to_string(&k).unwrap();
        assert_eq!(serde_json::from_str::<Kit>(&text).unwrap(), k);
        assert_eq!(serde_json::from_str::<Kit>("{}").unwrap(), Kit::default());
        let r = k.regions(|_| Some((1, 10)));
        let tone = r[0].tone.expect("it is dulled");
        assert!(tone.pass == Pass::Low && (tone.cutoff - 1250.0).abs() < 0.1);
    }
}
