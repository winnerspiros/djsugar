//! What is done with a sound once it is designed: a kick put in the song's key, and any instrument's note kept as
//! audio on a channel of its own, to be cut, turned round and stretched like any other sample.

use std::path::{Path, PathBuf};

use djsugar_studio::fx::Transport;
use djsugar_studio::instrument::sampler::knob;
use djsugar_studio::instrument::{InstrumentSpec, Kind, boom, drum};
use djsugar_studio::{Bank, Sample};
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::pads::{Slot, answer, aside};
use super::sound::{Sp, own_dir, stamp, write_audio};
use super::{Cr, Create, SOUND, chip, say};
use crate::create::sound::Edit;
use crate::create::{Channel, PPQ, Sound, look};
use crate::state::{State, Target};

const RATE: f32 = 48_000.0;
/// Seconds a note's key is held where no longer one is written, the most it is, and the most it may ring after.
const HELD: f32 = 4.0;
const LONGEST: f32 = 20.0;
const RING: f32 = 6.0;
/// Under this it is over: seventy decibels down.
const OVER: f32 = 3e-4;

/// A note being kept as audio: the channel it is of, the new one's pitch, gate and sampler's knobs, and its file
/// once written.
#[derive(Debug)]
pub(super) struct Keeping {
    id: u16,
    name: String,
    pitch: f32,
    gate: u8,
    knobs: Vec<(usize, f32)>,
    file: Slot<Result<PathBuf, String>>,
}

/// A drum put in key: its channel's id and sound, where that left its pitch, and where it was.
#[derive(Debug)]
pub(super) struct Keyed {
    id: u16,
    sound: Sound,
    to: f32,
    was: f32,
}

/// `key` as `spec` plays it in a song of `bpm`, held for `held` seconds, from its start to where it is over.
fn note(spec: &InstrumentSpec, key: u8, held: f32, bpm: f32) -> Sample {
    let mut inst = spec.build(&Bank::default(), RATE);
    let (mut l, mut r) = (Vec::new(), Vec::new());
    inst.note_on(key, 1.0);
    let mut down = true;
    while !inst.idle() && l.len() < ((held + RING) * RATE) as usize {
        if down && l.len() >= (held * RATE) as usize {
            inst.note_off(key);
            down = false;
        }
        let from = l.len();
        let beat = from as f64 / f64::from(RATE) * f64::from(bpm) / 60.0;
        inst.transport(Transport { bpm: f64::from(bpm), beat, playing: true });
        l.resize(from + 256, 0.0);
        r.resize(from + 256, 0.0);
        inst.render(&mut l[from..], &mut r[from..]);
    }
    let end = l.iter().zip(&r).rposition(|(l, r)| l.abs().max(r.abs()) > OVER).map_or(1, |k| k + 1);
    l.truncate(end);
    r.truncate(end);
    // What still rings at the end is faded, not cut.
    let fade = 480.min(end);
    for k in 0..fade {
        let g = k as f32 / fade as f32;
        l[end - 1 - k] *= g;
        r[end - 1 - k] *= g;
    }
    Sample::stereo(RATE, l, r)
}

/// The nearest pitch to `now` that sounds the note `root` (0 for C, and between two notes for a channel that is
/// tuned so), within the knob's `least` and `most`.
fn nearest(now: f32, root: f32, (least, most): (f32, f32)) -> f32 {
    // By octaves from the root, so that it lands on it to the last bit.
    let near = root + ((now - root) / 12.0).round() * 12.0;
    match near {
        n if n < least => n + 12.0,
        n if n > most => n - 12.0,
        n => n,
    }
}

/// Semitones `pitch` moves a sound that follows the keys by `track`: the whole ones are other keys, the rest is a
/// bend.
fn moved(pitch: f32, track: f32) -> f32 {
    pitch.round() * track + pitch - pitch.round()
}

/// The open drum's pitch knob: its place, what it stands at, its range, and the root as it is on that knob.
struct Pitched {
    knob: usize,
    now: f32,
    range: (f32, f32),
    root: f32,
}

impl Pitched {
    fn in_key(&self) -> bool {
        (nearest(self.now, self.root, self.range) - self.now).abs() < 0.005
    }
}

impl Create {
    /// How far off the song's own pitch the notes of `channel` are moved, by its pitch and the song's, when its
    /// sound follows the keys by `track`.
    fn moved(&self, channel: &Channel, track: f32) -> f32 {
        moved(channel.pitch + self.project.pitch, track) - self.project.pitch
    }

    /// The pitch of the open channel's drum: only a drum's, which steps play at one
    /// key. A bass line is in key by its notes.
    fn drum_pitch(&self) -> Option<Pitched> {
        let channel = self.project.channels.get(self.channel)?;
        let spec = channel.spec()?;
        let (k, track) = match spec.kind {
            Kind::Drum if spec.value(drum::BODY) > 0.0 => (drum::PITCH, drum::TRACK),
            Kind::Boom if spec.value(boom::KEY_UP) < 0.5 => (boom::PITCH, boom::TRACK),
            _ => return None,
        };
        let d = spec.descs()[k];
        let over = self.moved(channel, spec.value(track));
        let root = (f32::from(self.project.root % 12) - over).rem_euclid(12.0);
        Some(Pitched { knob: k, now: spec.value(k), range: (d.min, d.max), root })
    }

    /// Puts the open drum on the song's root note, or back where it was made when it is on it.
    pub(super) fn drum_in_key(&mut self) {
        let Some(drum) = self.drum_pitch() else { return };
        let channel = &self.project.channels[self.channel];
        let to = if drum.in_key() {
            // Remembered still once it is back, so that an undo can be followed by going back again. One that was
            // in key all along stays.
            let own = |k: &&Keyed| k.id == channel.id && k.sound == channel.sound && k.to == drum.now;
            self.panel.keyed.iter().find(own).map_or(drum.now, |k| k.was)
        } else {
            let to = nearest(drum.now, drum.root, drum.range);
            self.panel.keyed.retain(|k| k.id != channel.id);
            self.panel.keyed.push(Keyed { id: channel.id, sound: channel.sound.clone(), to, was: drum.now });
            to
        };
        // In key as it was made, there is nothing to change and nothing to undo.
        if to != drum.now {
            self.edit();
            self.project.channels[self.channel].turn(drum.knob, to);
        }
        self.audition();
    }

    /// Whether the open channel's note can be kept as audio: it is made here, not read from a file.
    fn makes_its_sound(&self) -> bool {
        self.project.channels[self.channel].spec().is_some_and(|s| {
            !matches!(s.kind, Kind::Sampler { .. } | Kind::Zones { .. } | Kind::Drums) && s.kind.samples().is_empty()
        }) && !matches!(self.project.channels[self.channel].sound, Sound::Table(_))
    }

    pub(super) fn keep_note(&mut self, s: &mut State) {
        match own_dir("sounds") {
            Some(dir) => self.keep_note_in(dir),
            None => say(s, "No room to keep it".to_owned()),
        }
    }

    /// The key the open channel's sound is kept at, and whether it is as a step plays it: at the step's key where
    /// it has steps; else in the middle of the notes written for it, so that they are least stretched; else where it
    /// is best heard. With steps and a line both, it is as long as the line needs,
    /// and the gate ends its steps.
    fn kept_key(&self) -> (u8, bool) {
        let c = self.channel;
        let steps = self.project.patterns.iter().any(|p| p.steps.get(c).is_some_and(|s| s.iter().any(|v| *v > 0)));
        let notes = self.project.patterns.iter().filter_map(|p| p.notes.get(c)).flatten();
        let mut keys: Vec<u8> = notes.map(|n| n.pitch).collect();
        keys.sort_unstable();
        match keys.get(keys.len() / 2) {
            _ if steps => (self.project.channels[c].step_key(), keys.is_empty()),
            Some(middle) => (*middle, false),
            None => (self.audition_key(), false),
        }
    }

    fn keep_note_in(&mut self, dir: PathBuf) {
        let channel = &self.project.channels[self.channel];
        let Some(mut spec) = channel.spec().filter(|_| self.panel.keeping.is_none()) else { return };
        let (id, name) = (channel.id, channel.name.clone());
        let (mut key, stepped) = self.kept_key();
        let track = match spec.kind {
            Kind::Drum => spec.value(drum::TRACK),
            Kind::Boom => spec.value(boom::TRACK),
            _ => 1.0,
        };
        let pitch = self.moved(channel, track);
        // One that rings on is let go at once, to end as it does after a step; a step's is held for the step.
        let (c, rings) = (self.channel, spec.rings_on());
        // The plain synth glides, and so plays one note at a time, only where a note slides.
        let slides = || self.project.patterns.iter().any(|p| p.notes.get(c).is_some_and(|n| n.iter().any(|n| n.slide)));
        let one = spec.single() && (!matches!(channel.sound, Sound::Synth { .. }) || slides());
        let held = match (rings, stepped) {
            (true, _) => 0.0,
            (_, true) => 15.0 / self.project.bpm.max(1.0),
            _ => {
                let notes = self.project.patterns.iter().filter_map(|p| p.notes.get(c)).flatten();
                let ticks = notes.map(|n| n.len).max().unwrap_or(0) as f32;
                (ticks / PPQ as f32 * 60.0 / self.project.bpm.max(1.0)).clamp(HELD, LONGEST)
            }
        };
        let velocity = spec.descs().iter().position(|d| d.name == "Velocity");
        let velocity = velocity.map_or(1.0, |i| spec.value(i).clamp(0.0, 1.0));
        let release = spec.release().unwrap_or(30.0);
        // At a key that plays as it stands, as high as a step on the channel sounds: the notes under it are then
        // where they were.
        let mut tune = 0.0;
        if spec.kind == Kind::Boom {
            let whole = (channel.pitch + self.project.pitch).round() as i8;
            let sounds = key.saturating_add_signed(whole);
            key = boom::unfolded(|i| spec.value(i), sounds).saturating_add_signed(-whole);
            // There it is made to sound what the channel does, less what the new channel's pitch will add.
            let heard = boom::sounds(|i| spec.value(i), f32::from(key) + f32::from(whole));
            let far = f32::from(whole) + f32::from(key) - f32::from(boom::HOME);
            spec.params = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
            // What the knob has no room for, the new channel is tuned by.
            let asked = heard - far * track;
            spec.params[boom::PITCH] = asked.clamp(boom::PARAMS[boom::PITCH].min, boom::PARAMS[boom::PITCH].max);
            tune = asked - spec.params[boom::PITCH];
            spec.params[boom::UNDER] = 127.0;
        }
        let mut knobs = vec![
            (knob::ROOT, f32::from(key)),
            (knob::ONE_SHOT, f32::from(rings)),
            (knob::VELOCITY_VOLUME, velocity),
            (knob::RELEASE, release),
            (knob::TUNE, tune),
        ];
        if one {
            knobs.push((knob::VOICES, 1.0));
            knobs.extend(spec.glides().map(|ms| (knob::GLIDE, ms)));
        }
        let bpm = self.project.bpm;
        let file = aside("create-keep", move || written(&dir, &note(&spec, key, held, bpm)));
        // As written, which has a step end after a step, unless it is one that rings on.
        let gate = if channel.play.gate == 0 && !rings { 100 } else { channel.play.gate };
        self.panel.keeping = Some(Keeping { id, name, pitch, gate, knobs, file });
    }

    /// Puts the note kept as audio on a new channel once it is written, in tune on every key. That one is opened if
    /// the channel it came from still is; whoever has gone on to something else is left at it.
    pub(super) fn keep_tick(&mut self, s: &mut State) {
        // Nothing moves under a finger, nor comes between what it does and one step to undo it.
        if !s.fingers_on(|t| matches!(t, Target::Create(_))).is_empty() {
            return;
        }
        let Some(file) = self.panel.keeping.as_ref().map(|k| &k.file) else { return };
        // Nobody else holds the slot: whoever was to fill it is done, or never came to it.
        let over = std::sync::Arc::strong_count(file) == 1;
        let done = match answer(file) {
            Some(done) => done,
            None if over => Err("The sound could not be kept".to_owned()),
            None => return,
        };
        let Some(Keeping { id, name, pitch, gate, knobs, .. }) = self.panel.keeping.take() else { return };
        match done {
            Ok(path) => {
                self.edit();
                let c = self.project.add_channel(&format!("{name} audio"), Sound::Sample(path, Edit::default()));
                // It takes the place in the mix of the channel it came from.
                let of = self.project.channels.iter().find(|x| x.id == id);
                let place = of.map(|x| (x.volume, x.pan, x.strip, x.solo, x.play.cut, x.play.mono));
                let new = &mut self.project.channels[c];
                knobs.iter().for_each(|&(k, v)| new.turn(k, v));
                (new.pitch, new.play.follow, new.play.gate) = (pitch, true, gate);
                if let Some(place) = place {
                    (new.volume, new.pan, new.strip, new.solo, new.play.cut, new.play.mono) = place;
                }
                say(s, format!("{name} is audio now, on a channel of its own"));
                if self.section == SOUND && self.project.channels[self.channel].id == id {
                    self.channel = c;
                    self.audition();
                }
            }
            Err(e) => say(s, e),
        }
    }

    /// The buttons for these from `(x, y)` as far as `end`; where they stop.
    pub(super) fn keep_chips(&mut self, p: &mut Painter, s: &mut State, (mut x, y): (f32, f32), end: f32) -> f32 {
        if let Some(drum) = self.drum_pitch()
            && x + 118.0 <= end
        {
            let root = self.project.root % 12;
            let name = look::name(root);
            let label = format!("In key, {}", name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-'));
            x = chip(p, s, Rect::new(x, y, 112.0, 36.0), &label, drum.in_key(), Cr::Sound(Sp::InKey)) + 6.0;
        }
        if self.makes_its_sound() && x + 104.0 <= end {
            let on = self.panel.keeping.is_some();
            x = chip(p, s, Rect::new(x, y, 98.0, 36.0), "To audio", on, Cr::Sound(Sp::ToAudio)) + 6.0;
        }
        x
    }
}

/// `sample` in a new file in `dir`.
fn written(dir: &Path, sample: &Sample) -> Result<PathBuf, String> {
    let file = (0..).map(|n| dir.join(format!("sound-{}-{n}.opus", stamp()))).find(|f| !f.exists());
    let file = file.ok_or("No room to keep it")?;
    write_audio(&file, sample)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::sound::Slicing;
    use crate::state::View;
    use djsugar_studio::instrument::presets::PRESETS;

    fn open(name: &str) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Preset(PRESETS.iter().position(|p| p.name == name).unwrap() as u16));
        s
    }

    #[test]
    fn a_kick_goes_to_the_songs_root_the_short_way_and_back() {
        assert_eq!(nearest(31.0, 5.0, (12.0, 84.0)), 29.0);
        assert_eq!(nearest(31.0, 0.0, (12.0, 84.0)), 36.0);
        assert_eq!(nearest(36.4, 0.0, (12.0, 84.0)), 36.0);
        assert_eq!((moved(5.25, 0.0), moved(-3.0, 1.0)), (0.25, -3.0));
        assert_eq!(nearest(12.0, 11.0, (12.0, 84.0)), 23.0, "not under the knob's least");
        for (name, k) in [("Boom kick", boom::PITCH), ("Kick 909", drum::PITCH)] {
            let mut s = open(name);
            s.create.project.root = 9;
            for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
                paint_at(&mut s, w, h);
                assert!(s.rect_of(Target::Create(Cr::Sound(Sp::InKey))).is_some(), "{name} at {w}");
            }
            let pitch = |s: &State| s.create.project.channels[s.create.channel].spec().unwrap().value(k);
            let was = pitch(&s);
            s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
            assert_eq!(pitch(&s), 33.0);
            s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
            assert_eq!(pitch(&s), was);
        }
        // Tuned by hand and with a pitch of the channel's own, it goes to what sounds the root and back to the hand's.
        let mut s = open("Boom kick");
        let c = s.create.channel;
        s.create.project.root = 9;
        s.create.project.channels[c].pitch = 2.0;
        s.create.project.channels[c].turn(boom::PITCH, 40.37);
        let pitch = |s: &State| s.create.project.channels[c].spec().unwrap().value(boom::PITCH);
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        assert_eq!(pitch(&s), 43.0, "two semitones under an A");
        assert!(s.create.drum_pitch().unwrap().in_key());
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        assert_eq!(pitch(&s), 40.37);
        // Another drum put in key in between has nothing to do with it.
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        let kick = Sound::Preset(PRESETS.iter().position(|p| p.name == "Kick 909").unwrap() as u16);
        s.create.channel = s.create.project.add_channel("Other", kick);
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        s.create.channel = c;
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        assert_eq!(pitch(&s), 40.37);
        // Undone and asked again, it goes back to the hand's all the same.
        s.with_create(|c, s| c.press(s, Cr::Undo));
        assert_eq!(pitch(&s), 43.0);
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        assert_eq!(pitch(&s), 40.37);
        // Tapped again, the preset it plays is heard as it has been shaped.
        let boom = PRESETS.iter().position(|p| p.name == "Boom kick").unwrap();
        s.create_press(Cr::Sound(Sp::Preset(boom as u16)), (0.0, 0.0));
        s.create_release(Cr::Sound(Sp::Preset(boom as u16)), (0.0, 0.0));
        assert_eq!(pitch(&s), 40.37);
        // Another preset is as it was made, and has nothing of the last one's to go back to.
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        let techno = PRESETS.iter().position(|p| p.name == "Kick techno").unwrap();
        s.create_press(Cr::Sound(Sp::Preset(techno as u16)), (0.0, 0.0));
        s.create_release(Cr::Sound(Sp::Preset(techno as u16)), (0.0, 0.0));
        assert_eq!(s.create.project.channels[c].spec(), Some(PRESETS[techno].spec()));
        // The song moved up two semitones, a drum that is the same on every key has to be moved as far.
        let mut s = open("Boom kick");
        let c = s.create.channel;
        (s.create.project.root, s.create.project.pitch) = (9, 2.0);
        s.create.project.channels[c].turn(boom::TRACK, 0.0);
        s.with_create(|c, s| c.press(s, Cr::Sound(Sp::InKey)));
        let spec = s.create.project.channels[c].spec().unwrap();
        assert_eq!(spec.value(boom::PITCH), 35.0, "a B, as an A of the song's is heard");
        let mut s = open("808 classic");
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(s.rect_of(Target::Create(Cr::Sound(Sp::InKey))).is_none(), "a bass line is in key by its notes");
    }

    /// Until the note is written and on its channel.
    fn wait(s: &mut State) {
        for _ in 0..2000 {
            s.with_create(|c, s| c.keep_tick(s));
            if s.create.panel.keeping.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn it_is_kept_as_its_channel_plays_it() {
        let mut s = open("Nylon guitar");
        let c = s.create.channel;
        let clear = |s: &mut State| {
            for p in &mut s.create.project.patterns {
                p.steps[c].fill(0);
                p.notes[c].clear();
            }
        };
        clear(&mut s);
        assert_eq!(s.create.kept_key(), (72, false), "with nothing to play, where it is best heard");
        for pitch in [40, 45, 52] {
            s.create.project.patterns[0].notes[c].push(crate::create::Note::new(0, 24, pitch, 100));
        }
        assert_eq!(s.create.kept_key(), (45, false), "amid its notes");
        // A line of long notes is kept as long as the longest.
        let long = std::env::temp_dir().join(format!("create-kept-long-{}", std::process::id()));
        std::fs::create_dir_all(&long).unwrap();
        s.create.project.set_sound(c, Sound::Studio(InstrumentSpec::new(Kind::Organ)));
        s.create.project.bpm = 60.0;
        s.create.project.patterns[0].notes[c][0].len = 8 * PPQ;
        s.create.keep_note_in(long.clone());
        wait(&mut s);
        let Sound::Sample(path, _) = &s.create.project.channels.last().unwrap().sound else { panic!("a sample") };
        let secs = sugar_decode::file(path).unwrap().frames.len() as f32 / 48_000.0;
        assert!((8.0..9.0).contains(&secs), "{secs}");
        let _ = std::fs::remove_dir_all(long);
        s.create.channel = c;
        s.create.project.bpm = 120.0;
        s.create
            .project
            .set_sound(c, Sound::Preset(PRESETS.iter().position(|p| p.name == "Nylon guitar").unwrap() as u16));
        s.create.project.patterns[0].steps[c][0] = 100;
        assert_eq!(s.create.kept_key(), (60, false), "at the steps' key where it has both");
        clear(&mut s);
        s.create.project.patterns[0].steps[c][0] = 100;
        assert_eq!(s.create.kept_key(), (60, true));
        let dir = std::env::temp_dir().join(format!("create-kept-step-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.create.project.channels[c].solo = true;
        s.create.project.channels[c].play.mono = true;
        s.create.keep_note_in(dir.clone());
        let knobs = s.create.panel.keeping.as_ref().unwrap().knobs.clone();
        // Not one shot: what chokes the guitar chokes this too.
        assert!(knobs.contains(&(knob::ONE_SHOT, 0.0)) && knobs.contains(&(knob::ROOT, 60.0)));
        assert!(knobs.iter().any(|k| k.0 == knob::RELEASE && k.1 > 100.0), "{knobs:?}");
        wait(&mut s);
        let new = s.create.project.channels.last().unwrap();
        assert_eq!(new.play.gate, 100, "a step ends after a step");
        assert!(new.solo && new.play.mono, "heard beside the one it came from, and one note at a time as that is");
        // A plain synth plays chords, for all its glide.
        let soft = Sound::Synth { wave: 1, attack: 5, release: 120, glide: 80 };
        s.create.channel = s.create.project.add_channel("Soft", soft);
        s.create.keep_note_in(dir.clone());
        assert!(s.create.panel.keeping.take().unwrap().knobs.iter().all(|k| k.0 != knob::VOICES));
        s.create.channel = c;
        s.create.keep_note_in(dir.clone());
        s.with_create(|c, s| c.press(s, Cr::Undo));
        assert!(s.create.panel.keeping.is_none(), "nothing lands in what was gone back to");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_wobbles_in_time_is_kept_in_the_songs_time() {
        let spec = PRESETS.iter().find(|p| p.name.to_lowercase().contains("wobble")).unwrap().spec();
        assert!(note(&spec, 36, 1.0, 90.0).left != note(&spec, 36, 1.0, 174.0).left);
    }

    #[test]
    fn one_that_rings_on_is_kept_no_longer_than_after_a_step() {
        let mut spec = InstrumentSpec::new(Kind::Boom);
        spec.params = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
        (spec.params[boom::KEY_UP], spec.params[boom::SUSTAIN], spec.params[boom::DECAY]) = (0.0, 0.5, 0.3);
        assert!(note(&spec, 36, 0.0, 120.0).len() < note(&spec, 36, HELD, 120.0).len() / 4);
    }

    #[test]
    fn a_designed_note_becomes_a_sample_on_a_channel_of_its_own_in_tune() {
        let mut s = open("808 sub");
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Sound(Sp::ToAudio))).is_some());
        let was = s.create.project.channels.len();
        let dir = std::env::temp_dir().join(format!("create-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let from = s.create.channel;
        s.create.project.channels[from].pitch = -3.0;
        (s.create.project.channels[from].volume, s.create.project.channels[from].strip) = (0.4, 2);
        s.create.keep_note_in(dir.clone());
        wait(&mut s);
        let c = s.create.channel;
        assert_eq!((c, s.create.project.channels.len()), (was, was + 1));
        let ch = &s.create.project.channels[c];
        assert_eq!((ch.pitch, ch.volume, ch.strip), (-3.0, 0.4, 2), "played as the channel it came from is");
        assert_eq!(ch.spec().unwrap().value(knob::VELOCITY_VOLUME), 0.7);
        let Sound::Sample(path, _) = &ch.sound else { panic!("a sample") };
        assert_eq!(ch.step_key(), 36, "its own key");
        let sounds = |path: &Path| {
            let back = sugar_decode::file(path).unwrap();
            let mono: Vec<f32> = back.frames.iter().map(|f| f[0]).collect();
            let heard = Sample::mono(back.rate as f32, mono);
            djsugar_studio::pitch::note(&heard, heard.len() / 6, heard.len() / 2).expect("a note")
        };
        assert!((sounds(path) - 36.0).abs() < 0.3, "{}", sounds(path));
        let one_shot = |s: &State| s.create.project.channels[s.create.channel].spec().unwrap().value(knob::ONE_SHOT);
        assert_eq!(one_shot(&s), 0.0, "it lets go with its key, as the 808 does");
        let glide = s.create.project.channels[c].spec().unwrap().value(knob::GLIDE);
        assert!((glide - 80.0).abs() < 0.1, "and slides as it does: {glide}");
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Sound(Sp::ToAudio))).is_none(), "a sample is audio already");
        assert!(s.create.project.channels[c].pitched(), "it goes along with the song's pitch");
        let mut cut = s.create.project.channels[c].clone();
        cut.sound = Sound::Sample("a.opus".into(), Edit { slicing: Slicing::Hits, ..Edit::default() });
        assert!(!cut.pitched(), "cut into slices, its keys are those");
        // The plain instrument, whose steps sound two octaves under their key, takes a bass line as it is written.
        let plain = Sound::Studio(InstrumentSpec::new(Kind::Boom));
        s.create.channel = s.create.project.add_channel("Boom", plain);
        s.create.keep_note_in(dir.clone());
        wait(&mut s);
        assert_eq!(s.create.project.channels[s.create.channel].step_key(), 36);
        // Three down it plays the A over the C: folded once, not twice.
        s.create.channel -= 1;
        let c = s.create.channel;
        s.create.project.channels[c].pitch = -3.0;
        s.create.keep_note_in(dir.clone());
        wait(&mut s);
        let ch = &s.create.project.channels[s.create.channel];
        let Sound::Sample(path, _) = &ch.sound else { panic!("a sample") };
        assert_eq!(ch.step_key(), 48);
        assert!((sounds(path) - 48.0).abs() < 0.3, "{}", sounds(path));
        // A kick rings to its end however short its note.
        let kick = Sound::Preset(PRESETS.iter().position(|p| p.name == "Boom kick").unwrap() as u16);
        s.create.channel = s.create.project.add_channel("Kick", kick);
        s.create.keep_note_in(dir.clone());
        wait(&mut s);
        assert_eq!((one_shot(&s), s.create.project.channels[s.create.channel].step_key()), (1.0, 60));
        let spec = s.create.project.channels[s.create.channel].spec().unwrap();
        assert_eq!(spec.value(knob::VOICES), 1.0, "and is cut by the next, as the kick is");
        // The same on every key, it is kept in the octave it sounds in.
        let flat = InstrumentSpec::new(Kind::Boom);
        s.create.channel = s.create.project.add_channel("Flat", Sound::Studio(flat));
        let c = s.create.channel;
        s.create.project.channels[c].turn(boom::TRACK, 0.0);
        s.create.keep_note_in(dir.clone());
        wait(&mut s);
        let ch = &s.create.project.channels[s.create.channel];
        let Sound::Sample(path, _) = &ch.sound else { panic!("a sample") };
        assert_eq!(ch.step_key(), 60);
        assert!((sounds(path) - 36.0).abs() < 0.3, "{}", sounds(path));
        let was = was + 7;
        // One whose work ended with nothing says so and can be tried again.
        s.create.panel.keeping =
            Some(Keeping { id: 0, name: String::new(), pitch: 0.0, gate: 0, knobs: Vec::new(), file: Slot::default() });
        s.with_create(|c, s| c.keep_tick(s));
        assert!(s.create.panel.keeping.is_none() && s.create.project.channels.len() == was + 1);
        // Whoever has gone on to another channel stays there, and another project gets nothing of this one's.
        s.create.channel = from;
        s.create.keep_note_in(dir.clone());
        s.create.channel = 0;
        wait(&mut s);
        assert_eq!((s.create.channel, s.create.project.channels.len()), (0, was + 2));
        s.create.channel = from;
        s.create.keep_note_in(dir.clone());
        s.create.put_project(crate::create::Project::default(), None);
        assert!(s.create.panel.keeping.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
