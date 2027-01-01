//! The SOUND section: the open channel's sound. Presets heard as they are picked, with the starred ones and the sounds
//! kept, a sample editor (trim, fades, reverse, gain, pitch, tempo and key fit, slices), recording from the mic, and a
//! library song split into stems on the chip in one tap.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use djsugar_studio::instrument::presets::{Family, PRESETS};
use djsugar_studio::instrument::sampler::knob;
use djsugar_studio::instrument::{FIRST_SLICE_KEY, grains};
use djsugar_studio::onsets::Onsets;
use djsugar_studio::pitch::{self, Sung};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::sound_shelf::Shelf;
use super::{BODY, Cr, Create, LABEL, ROW, SMALL, SUGAR, TEXT, TOUCH, chip, fade, hit, kit, say};
use crate::create::look;
use crate::create::sound::{Edit, Heard, Slicing, TUNE_MOST, fit_shift, hear};
use crate::create::{Note, SCALES, STEP, Sound, ear};
use crate::state::{State, Target};

/// What a press in the SOUND section touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sp {
    Family(u8),
    Preset(u16),
    /// A preset's star: kept among the favourites, or no longer.
    Star(u16),
    /// The favourites, of every family.
    Starred,
    /// The open channel's sound, every knob where it stands, kept among the user's own.
    Keep,
    /// One of the user's own sounds, and the corner that forgets it.
    Own(u16),
    Forget(u16),
    /// The tags opened under the bar or shut, one of them asked for or no longer, and all that narrows the list let go.
    Tags,
    Tag(u8),
    Mine(u8),
    Clear,
    /// A tag of the player's own taken off the open preset.
    Untag(u8),
    /// The previous or next preset.
    Step(i8),
    Hear,
    Record,
    /// The waveform: a drag moves the nearer trim edge.
    Wave,
    Reverse,
    Normalize,
    FitTempo,
    FitKey,
    Slicing,
    /// Notes for every slice, one a beat, into the open pattern.
    ToPattern,
    /// The sample becomes the deep synth's own wavetable.
    Table,
    /// The sample taken apart into its partials, for the additive synth to play at any speed on any key.
    Partials,
    /// The sample as a cloud of grains, from where its kept part starts.
    Grains,
    Pitch(i8),
    FadeIn(i8),
    FadeOut(i8),
    Gain(i8),
    Reset,
    /// The sample's own note put on its key, so every key plays in tune; again takes it back.
    Tune,
    /// The tune heard in the sample as notes for a new channel, in the open pattern.
    ToNotes,
    /// The notes heard in the sample as a multi-sample on a new channel, each on its own key.
    ToKeys,
    /// The sample editor's second row of tools, or back to the first.
    More,
    /// The trim put about the part that sounds.
    TrimSilence,
    Mono,
    SwapSides,
    Invert,
    /// The wave's resting level brought to nought.
    Level,
    /// The drum put on the song's root note, or back where it was made.
    InKey,
    /// The instrument's note kept as audio on a new channel.
    ToAudio,
    /// The library song picked, split into stems that become channels.
    Stems,
}

/// A sample's look and what was heard in it, worked out off the screen's thread.
/// Its file, peaks, seconds, tempo and key, and where it can be cut.
type Look = (PathBuf, Vec<f32>, f32, Heard, Cuts);

/// The hits found in a sample, the markers in its file, its length in frames and their rate, and the notes of
/// the tune in it.
#[derive(Debug, Default)]
struct Cuts {
    hits: usize,
    marks: Vec<usize>,
    frames: usize,
    rate: f32,
    tune: Vec<Sung>,
    /// The tune's notes from their attacks, each with the key heard in it.
    notes: Vec<ear::Found>,
    /// The part of it that sounds, as shares of the whole.
    sounds: (f32, f32),
}

type Split = Result<Vec<(String, PathBuf)>, String>;

/// A sample's page at least this tall has its knobs under it, and its waveform is at most this tall.
const KNOBS_UNDER: f32 = 600.0;
const WAVE_MOST: f32 = 400.0;
/// Under this width the section is on a phone held upright.
const UPRIGHT: f32 = 480.0;
const NARROWEST: f32 = 400.0;
/// Peaks drawn across the waveform.
const PEAKS: usize = 400;
/// Milliseconds a fade steps by, and decibels the gain does.
const FADE_STEP: i16 = 10;
const GAIN_STEP: f32 = 1.0;

#[derive(Default)]
pub struct Panel {
    family: u8,
    /// A note playing to audition a sound: its channel, key and when it lets go; or one waiting to start.
    heard: Option<(usize, u8, Option<Instant>)>,
    /// The preset grid as last drawn, how far it is scrolled, and whether the open preset is to be brought into it.
    grid: Rect,
    pub(super) scroll: f32,
    find: bool,
    /// The player's own sounds by name, and the count of the browser's changes they were read at.
    own: Option<(u32, Vec<(String, PathBuf)>)>,
    pub(super) shelf: Shelf,
    look: Option<Look>,
    looking: Option<Arc<Mutex<Option<Look>>>>,
    split: Option<(String, Arc<Mutex<Option<Split>>>)>,
    pub(super) keeping: Option<super::sound_keep::Keeping>,
    /// The drums put in key, one a channel.
    pub(super) keyed: Vec<super::sound_keep::Keyed>,
    wave: Rect,
    /// The trim edge a drag on the waveform holds: start or end.
    holding_end: bool,
    /// The sample editor shows its second row of tools.
    more: bool,
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("sound panel")
    }
}

impl Panel {
    pub fn busy(&self) -> bool {
        self.heard.is_some() || self.looking.is_some() || self.split.is_some() || self.keeping.is_some()
    }
}

/// The preset a sound is, if one.
pub(super) fn preset_of(s: &Sound) -> Option<usize> {
    match s {
        Sound::Preset(n) => Some(usize::from(*n)),
        _ => None,
    }
}

fn family_index(f: Family) -> u8 {
    Family::ALL.iter().position(|g| *g == f).unwrap_or(0) as u8
}

/// What `Panel::family` is while the favourites are shown, and while every family is.
const STARRED: u8 = Family::ALL.len() as u8;
const EVERY: u8 = STARRED + 1;

/// Under this tall, the presets' page shows its tags or its presets, not both.
const SMALL_PAGE: f32 = 420.0;

/// What the browser stars preset `n` under.
fn star_key(n: usize) -> Option<String> {
    Some(format!("sound {}", PRESETS.get(n)?.name))
}

/// A five-pointed star about `(x, y)`: bold when kept.
fn star(p: &mut Painter, (x, y): (f32, f32), size: f32, kept: bool) {
    let (ink, width) = if kept { (SUGAR, 2.4) } else { (kit::TEXT3, 1.3) };
    let at = |k: usize| {
        let (sin, cos) = (std::f32::consts::TAU * (k as f32 / 10.0 - 0.25)).sin_cos();
        let far = if k % 2 == 0 { size } else { size * 0.45 };
        (x + cos * far, y + sin * far)
    };
    (0..10).for_each(|k| p.line(at(k), at(k + 1), width, ink));
}

/// A folder of Create's own sounds: takes and stems.
pub(super) fn own_dir(sub: &str) -> Option<PathBuf> {
    let d = crate::create::projects_dir()?.join(sub);
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

pub(super) fn stamp() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Takes and stems are kept as Opus at this bitrate (kbit/s).
const KEEP_KBITS: u32 = 256;

/// Writes `s` as an Opus file, at the 48 kHz it takes.
pub(super) fn write_audio(path: &Path, s: &djsugar_studio::Sample) -> Result<(), String> {
    write_sound(path, s).map_err(|e| format!("{}: {e}", path.display()))
}

/// [`write_audio`], with what went wrong as it came.
pub(super) fn write_sound(path: &Path, s: &djsugar_studio::Sample) -> std::io::Result<()> {
    use djsugar_engine::audio_out::{AudioFormat, ExportWriter};
    let write = || -> std::io::Result<()> {
        let mut w = ExportWriter::create(path, AudioFormat::Opus(KEEP_KBITS), s.rate as u32)?;
        // A little at a time: minutes of sound are not held twice.
        let mut flat = Vec::with_capacity(16_384);
        for (l, r) in s.left.chunks(8_192).zip(s.right.chunks(8_192)) {
            flat.clear();
            flat.extend(l.iter().zip(r).flat_map(|(l, r)| [*l, *r]));
            w.write(&flat)?;
        }
        w.finish()
    };
    write().inspect_err(|_| {
        // Half a file is no sound.
        let _ = std::fs::remove_file(path);
    })
}

/// Splits `song` on the chip (or takes the stems kept for it) into WAV files, one a stem.
pub(super) fn split(song: &Path, title: &str) -> Split {
    use djsugar_engine::stems::{StemSource, find};
    if let Some(StemSource::Files(f)) = find(song) {
        return Ok(f.into_iter().zip(super::STEM_NAMES).map(|(p, n)| (format!("{title} {n}"), p)).collect());
    }
    let t = sugar_decode::file(song).map_err(|e| e.to_string())?;
    let audio = djsugar_engine::Audio::from_slice(t.rate, &t.frames);
    djsugar_engine::separation::separate_fast(&audio, 0, || true)?;
    let stems = audio.stems().ok_or("The stems could not be made here")?.clone();
    let dir = own_dir("stems").ok_or("No room to keep the stems")?;
    let safe: String = title.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let mut out = Vec::new();
    for k in 0..stems.count() {
        let name = stems.info.get(k).map_or_else(|| format!("stem {k}"), |i| i.name.to_lowercase());
        let path = dir.join(format!("{safe}-{name}.opus"));
        let mut gains = [0.0; djsugar_engine::stems::MAX_STEMS];
        gains[k] = 1.0;
        let (left, right) =
            (0..audio.len()).map(|i| stems.mix(i, &gains, || audio.frame(i))).map(|f| (f[0], f[1])).unzip();
        write_audio(&path, &djsugar_studio::Sample::stereo(t.rate as f32, left, right))?;
        out.push((format!("{title} {name}"), path));
    }
    Ok(out)
}

impl Create {
    fn sample_edit(&mut self) -> Option<&mut Edit> {
        match &mut self.project.channels.get_mut(self.channel)?.sound {
            Sound::Sample(_, e) => Some(e),
            _ => None,
        }
    }

    /// Plays the open channel's sound once it is built.
    pub(super) fn audition(&mut self) {
        let key = self.audition_key();
        self.sound_key(key);
    }

    /// The key the open channel's sound is best heard at.
    pub(super) fn audition_key(&self) -> u8 {
        match &self.project.channels[self.channel].sound {
            Sound::Preset(n) => PRESETS[usize::from(*n).min(PRESETS.len() - 1)].audition_key(),
            Sound::Sample(_, e) if e.slicing != Slicing::Whole => FIRST_SLICE_KEY,
            Sound::Sample(..) => self.project.channels[self.channel].step_key(),
            Sound::Kit(_) => self.pad_key(),
            _ => 60,
        }
    }

    /// Plays `key` on the open channel at the next frame, letting go of the one still heard.
    fn sound_key(&mut self, key: u8) {
        if let (Some((ch, was, Some(_))), Some(live)) = (self.panel.heard, &self.live) {
            live.audition(ch, was, 0.0);
        }
        self.panel.heard = Some((self.channel, key, None));
    }

    /// Plays `key` on the open channel, once the studio is up.
    pub(super) fn hear(&mut self, s: &mut State, key: u8) {
        self.start(s);
        self.sound_key(key);
    }

    pub(super) fn sound_press(&mut self, s: &mut State, t: Sp) {
        let ch = self.channel;
        match t {
            Sp::Family(f) => (self.panel.family, self.panel.scroll) = (f, 0.0),
            Sp::Starred => (self.panel.family, self.panel.scroll) = (STARRED, 0.0),
            Sp::Own(_) => self.grab = Some(super::Grab::Level(self.panel.scroll)),
            // The browser keeps it, as its own button does: the channel whole, samples and all.
            Sp::Keep => {
                self.browser_press(s, super::browser::Br::Keep);
                (self.panel.family, self.panel.scroll) = (STARRED, 0.0);
            }
            Sp::Forget(n) => {
                if let Some((_, file)) = self.own_sounds().get(usize::from(n)) {
                    let _ = std::fs::remove_file(file);
                    self.browser.changes += 1;
                }
            }
            // The browser's own stars, so a preset starred here is starred there.
            Sp::Star(n) => {
                if let Some(key) = star_key(usize::from(n)) {
                    self.browser.kept().star(&key);
                    self.browser.keep();
                }
            }
            // Picked when the finger lifts, so the grid can be dragged along.
            Sp::Preset(_) => self.grab = Some(super::Grab::Level(self.panel.scroll)),
            Sp::Step(by) => {
                // Through those listed, round from the last to the first.
                let all = self.listed();
                let at = preset_of(&self.project.channels[ch].sound).and_then(|n| all.iter().position(|k| *k == n));
                let at = at.map_or(if by > 0 { 0 } else { -1 }, |i| i as i32 + i32::from(by));
                if let Some(&n) = all.get(at.rem_euclid(all.len().max(1) as i32) as usize) {
                    self.set_preset(s, n);
                }
            }
            Sp::Tags | Sp::Tag(_) | Sp::Mine(_) | Sp::Clear | Sp::Untag(_) => self.shelf_press(s, t),
            Sp::Hear => {
                self.start(s);
                self.audition();
            }
            Sp::Record if self.rec.recording() => self.rec_end(s),
            Sp::Record => self.rec_begin(s, super::record::Dest::Channel),
            Sp::Wave => {
                let (x, w) = (self.tap.0, self.panel.wave);
                let u = ((x - w.x) / w.w.max(1.0)).clamp(0.0, 1.0);
                if let Some(e) = self.sample_edit() {
                    let end = (u - e.end).abs() < (u - e.start).abs();
                    self.panel.holding_end = end;
                }
                self.edit();
            }
            Sp::Stems => self.split_picked(s),
            Sp::More => self.panel.more = !self.panel.more,
            Sp::TrimSilence => {
                let Some(sounds) = self.silence() else { return };
                self.edit();
                if let Some(e) = self.sample_edit() {
                    (e.start, e.end) = sounds;
                }
                self.audition();
            }
            Sp::Tune => self.tune_by_ear(s),
            Sp::InKey => {
                self.start(s);
                self.drum_in_key();
            }
            Sp::ToAudio => self.keep_note(s),
            Sp::ToNotes => self.tune_to_notes(s),
            Sp::ToKeys => match own_dir("maps") {
                Some(dir) => self.tune_to_keys(s, &dir),
                None => say(s, "No room to keep it".to_owned()),
            },
            Sp::Table | Sp::Partials | Sp::Grains => {
                let Sound::Sample(path, e) = &self.project.channels[ch].sound else { return };
                let (path, from) = (path.clone(), e.start.min(e.end));
                let note = self.looked().and_then(|l| l.1.note);
                self.edit();
                let into = match t {
                    Sp::Table => Sound::Table,
                    Sp::Partials => Sound::Partials,
                    _ => Sound::Grains,
                };
                self.project.channels[ch].sound = into(path);
                self.project.channels[ch].knobs.clear();
                if t == Sp::Grains {
                    // From the trim's start, its own note on its key.
                    let ch = &mut self.project.channels[ch];
                    ch.turn(grains::POSITION, from.max(0.02));
                    if let Some(key) = note {
                        ch.turn(grains::ROOT, key);
                    }
                }
                // What can be done with it now are the pages of its waves, or its knobs.
                if t == Sp::Table {
                    self.wave_open()
                } else {
                    self.fx.knobs = true
                }
                self.start(s);
                self.audition();
            }
            _ => {
                self.edit();
                let Some(e) = self.sample_edit() else { return };
                match t {
                    Sp::Reverse => e.reverse = !e.reverse,
                    Sp::Normalize => e.normalize = !e.normalize,
                    Sp::FitTempo => e.fit_tempo = !e.fit_tempo,
                    Sp::FitKey => e.fit_key = !e.fit_key,
                    Sp::Slicing => {
                        let at = Slicing::ALL.iter().position(|x| *x == e.slicing).unwrap_or(0);
                        e.slicing = Slicing::ALL[(at + 1) % Slicing::ALL.len()];
                    }
                    Sp::Pitch(by) => e.semis = (e.semis + by).clamp(-24, 24),
                    Sp::FadeIn(by) => e.fade_in = (e.fade_in as i16 + i16::from(by) * FADE_STEP).clamp(0, 5000) as u16,
                    Sp::FadeOut(by) => {
                        e.fade_out = (e.fade_out as i16 + i16::from(by) * FADE_STEP).clamp(0, 5000) as u16;
                    }
                    Sp::Gain(by) => e.gain = (e.gain + f32::from(by) * GAIN_STEP).clamp(-24.0, 24.0),
                    Sp::Reset => *e = Edit::default(),
                    Sp::Mono => e.mono = !e.mono,
                    Sp::SwapSides => e.swap = !e.swap,
                    Sp::Invert => e.invert = !e.invert,
                    Sp::Level => e.level = !e.level,
                    Sp::ToPattern => {
                        self.slices_to_pattern();
                        return;
                    }
                    _ => {}
                }
                self.audition();
            }
        }
    }

    /// A tap on a preset picks it.
    pub(super) fn sound_release(&mut self, s: &mut State, t: Sp) {
        if let Sp::Preset(n) = t {
            self.set_preset(s, usize::from(n));
            self.panel.find = false;
        }
        if let Sp::Own(n) = t
            && let Some((_, file)) = self.own_sounds().get(usize::from(n)).cloned()
        {
            self.take_own(s, file);
        }
    }

    /// The player's own sounds, read again when the browser has kept or lost one.
    fn own_sounds(&mut self) -> &[(String, PathBuf)] {
        let now = self.browser.changes;
        if self.panel.own.as_ref().is_none_or(|o| o.0 != now) {
            self.panel.own = Some((now, crate::create::presets::all()));
        }
        self.panel.own.as_ref().map_or(&[], |o| &o.1)
    }

    /// The presets the browser has starred, by their places.
    fn stars(&mut self) -> Vec<u16> {
        let names = self.browser.kept().stars.iter().filter_map(|s| s.strip_prefix("sound "));
        names.filter_map(|n| PRESETS.iter().position(|p| p.name == n)).map(|i| i as u16).collect()
    }

    /// The presets of the family shown, or the favourites, before anything narrows them.
    pub(super) fn family_presets(&mut self) -> Vec<usize> {
        match self.panel.family {
            STARRED => self.stars().iter().map(|k| usize::from(*k)).collect(),
            f => match Family::ALL.get(usize::from(f)) {
                Some(family) => djsugar_studio::instrument::presets::of(*family).map(|p| p.0).collect(),
                None => (0..PRESETS.len()).collect(),
            },
        }
    }

    /// The preset grid moved along by `dy` from where it was scrolled to `from`.
    pub(super) fn presets_drag(&mut self, from: f32, dy: f32) {
        self.panel.scroll = (from - dy).max(0.0);
    }

    pub(super) fn sound_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        let over = self.section == super::SOUND && !self.editing() && self.panel.grid.hit(x, y);
        if over {
            self.presets_drag(self.panel.scroll, dy);
        }
        over
    }

    pub(super) fn sound_drag(&mut self, x: f32) {
        let w = self.panel.wave;
        let u = ((x - w.x) / w.w.max(1.0)).clamp(0.0, 1.0);
        let end = self.panel.holding_end;
        if let Some(e) = self.sample_edit() {
            if end {
                e.end = u.max(e.start + 0.005);
            } else {
                e.start = u.min(e.end - 0.005);
            }
        }
    }

    fn set_preset(&mut self, s: &mut State, n: usize) {
        let Some(p) = PRESETS.get(n) else { return };
        // The one it plays already is only heard: the knobs turned on it stay.
        if preset_of(&self.project.channels[self.channel].sound) == Some(n) {
            self.start(s);
            return self.audition();
        }
        self.edit();
        let ch = &mut self.project.channels[self.channel];
        // A channel still named for its old sound takes the new one's name.
        let named = match &ch.sound {
            Sound::Preset(o) => PRESETS.get(usize::from(*o)).is_some_and(|o| o.name == ch.name),
            _ => true,
        };
        if named {
            ch.name = p.name.to_owned();
        }
        // Knobs turned on the sound before were its own.
        self.project.set_sound(self.channel, Sound::Preset(n as u16));
        // Among the favourites, a preset of another family leaves them shown.
        if self.panel.family < STARRED {
            self.panel.family = family_index(p.family);
        }
        self.panel.find = true;
        self.start(s);
        self.audition();
    }

    /// The open sample, when it is the one looked at: its edit, and what was heard and found in it.
    fn looked(&self) -> Option<(Edit, &Heard, &Cuts)> {
        let Some(Sound::Sample(path, e)) = self.project.channels.get(self.channel).map(|c| &c.sound) else {
            return None;
        };
        let (file, _, _, heard, cuts) = self.panel.look.as_ref()?;
        (file == path).then_some((*e, heard, cuts))
    }

    /// The part of the open sample that sounds, when its trim is not about it already and there is silence
    /// enough at an end to be worth cutting.
    fn silence(&self) -> Option<(f32, f32)> {
        let (e, _, cuts) = self.looked()?;
        let (from, to) = cuts.sounds;
        let worth = to > from && (from > 0.005 || to < 0.995);
        let there = (e.start - from).abs() < 1e-4 && (e.end - to).abs() < 1e-4;
        (worth && !there).then_some((from, to))
    }

    /// Semitones the open sample's edit moves it: its pitch steps and its fit to the song's key.
    fn sample_shift(&self, e: &Edit, heard: &Heard) -> f32 {
        let p = &self.project;
        let minor = SCALES[p.scale.min(SCALES.len() - 1)].1.contains(&3);
        f32::from(e.semis) + if e.fit_key { fit_shift(*heard, p.root % 12, minor) } else { 0.0 }
    }

    /// The one note the open sample plays as edited, as a key with cents after the point, when it has one.
    fn sample_note(&self) -> Option<f32> {
        let (e, heard, _) = self.looked()?;
        Some(heard.note? + self.sample_shift(&e, heard))
    }

    /// Whether the open sample's root key and tune are the ones its own note asks for.
    fn in_tune(&self) -> bool {
        let Some((root, tune)) = self.sample_note().map(ear::tuning) else { return false };
        let spec = self.project.channels[self.channel].spec();
        spec.is_some_and(|s| s.value(knob::ROOT) == root && (s.value(knob::TUNE) - tune).abs() < 0.005)
    }

    /// Puts the open sample's own note on its key, with the cents it is off taken out, so every key plays in
    /// tune and a step plays it as it is; when it is so already, takes it back to middle C.
    fn tune_by_ear(&mut self, s: &mut State) {
        let Some(key) = self.sample_note() else { return };
        let (root, tune) = if self.in_tune() { (60.0, 0.0) } else { ear::tuning(key) };
        self.edit();
        let ch = &mut self.project.channels[self.channel];
        ch.turn(knob::ROOT, root);
        ch.turn(knob::TUNE, tune);
        say(s, format!("Its own note is on {} now", ear::name(root)));
        self.audition();
    }

    /// Writes the tune heard in the part of the open sample that is kept as notes of a new channel in the open
    /// pattern, which grows to hold them.
    fn tune_to_notes(&mut self, s: &mut State) {
        let Some((e, heard, cuts)) = self.looked() else { return };
        let (a, b) = (e.start.min(e.end), e.start.max(e.end));
        let mut span = ((a * cuts.frames as f32) as usize, (b * cuts.frames as f32).ceil() as usize);
        // Played backwards, the tune runs from its last note to its first.
        let mirror = |at: usize| cuts.frames.saturating_sub(at);
        let backwards: Vec<Sung> =
            cuts.tune.iter().rev().map(|n| Sung { from: mirror(n.to), to: mirror(n.from), ..*n }).collect();
        let sung = if e.reverse { &backwards } else { &cuts.tune };
        if e.reverse {
            span = (mirror(span.1), mirror(span.0));
        }
        // Fitted to the song's tempo, a beat heard in it is a beat of the song.
        let bpm = heard.bpm.filter(|_| e.fit_tempo).unwrap_or(f64::from(self.project.bpm));
        let shift = self.sample_shift(&e, heard).round() as i8;
        let mut notes = ear::notes(sung, cuts.rate, bpm, span);
        if notes.is_empty() {
            return say(s, "No tune heard in it".to_owned());
        }
        notes.iter_mut().for_each(|n| n.pitch = n.pitch.saturating_add_signed(shift).min(127));
        self.edit();
        let name = format!("{} tune", self.project.channels[self.channel].name);
        let keys = PRESETS.iter().position(|p| p.family == Family::Keys).unwrap_or(0);
        let c = self.project.add_channel(&name, Sound::Preset(keys as u16));
        let pat = &mut self.project.patterns[self.pattern];
        let steps = notes.iter().map(|n| n.at + n.len).max().unwrap_or(0).div_ceil(STEP);
        if steps > pat.len {
            pat.resize(steps.next_multiple_of(16));
        }
        notes.retain(|n| n.at < pat.len * STEP);
        say(s, format!("{} notes heard, now on {name}", notes.len()));
        pat.notes[c] = notes;
        self.channel = c;
        self.audition();
    }

    /// Makes a multi-sample of the notes heard in the open sample's file, kept in `dir`, on a new channel: each
    /// note on its own key and the keys about it, in tune. The file is used as it is, whatever its edit.
    fn tune_to_keys(&mut self, s: &mut State, dir: &Path) {
        let Some(Sound::Sample(path, _)) = self.project.channels.get(self.channel).map(|c| &c.sound) else { return };
        let Some((_, _, cuts)) = self.looked() else { return };
        let count = ear::keys(&cuts.notes);
        if count < 2 {
            return say(s, "No notes apart heard in it".to_owned());
        }
        let name = format!("{} keys", self.project.channels[self.channel].name);
        let file = (0..).map(|n| dir.join(format!("keys-{}-{n}.sfz", stamp()))).find(|f| !f.exists());
        let made = file.filter(|file| {
            // Places are said with slashes whatever the system; a name the map cannot say is a copy beside it.
            let mut from = path.to_string_lossy().into_owned();
            if cfg!(windows) {
                from = from.replace('\\', "/");
            }
            if !ear::can_name(&from) {
                let kind = path.extension().unwrap_or_default();
                let own = file.with_extension(kind);
                if std::fs::copy(path, &own).is_err() {
                    return false;
                }
                from = own.file_name().unwrap_or_default().to_string_lossy().into_owned();
            }
            ear::keys_sfz(&from, &cuts.notes).is_some_and(|text| std::fs::write(file, text).is_ok())
        });
        let Some(file) = made else {
            return say(s, "No room to keep it".to_owned());
        };
        self.edit();
        self.channel = self.project.add_channel(&name, Sound::Multi(file, 0));
        self.project.channels[self.channel].turn(knob::LOOP_FADE, ear::FADE);
        say(s, format!("{count} notes heard, each on its key on {name}"));
        self.audition();
    }

    /// Writes a note per slice, one a beat, into the open pattern.
    fn slices_to_pattern(&mut self) {
        let Some(slices) = self.panel.look.as_ref().map(|_| self.slice_count()) else { return };
        let (pat, ch) = (self.pattern, self.channel);
        let len = self.project.patterns[pat].len;
        let notes = &mut self.project.patterns[pat].notes[ch];
        notes.clear();
        let first = FIRST_SLICE_KEY;
        for k in 0..slices.min(len as usize / 4).max(1) {
            notes.push(Note::new(k as u32 * STEP * 4, STEP * 4, first + k as u8, 100));
        }
    }

    /// Slices the open sample is cut into, as heard in the waveform's sample.
    fn slice_count(&self) -> usize {
        let Some(Sound::Sample(_, e)) = self.project.channels.get(self.channel).map(|c| &c.sound) else { return 0 };
        let Some((_, _, secs, heard, cuts)) = &self.panel.look else { return 0 };
        let kept = f64::from(*secs * (e.end - e.start).abs());
        match e.slicing {
            Slicing::Whole => 1,
            Slicing::Beats => {
                let bpm = if e.fit_tempo { f64::from(self.project.bpm) } else { heard.bpm.unwrap_or(120.0) };
                let ratio = heard.bpm.filter(|_| e.fit_tempo).map_or(1.0, |h| h / f64::from(self.project.bpm));
                ((kept * ratio * bpm / 60.0).round() as usize).clamp(1, 128)
            }
            // The hits of the whole sample, as many as fall in the part kept.
            Slicing::Hits => ((cuts.hits as f32 * (e.end - e.start).abs()).round() as usize).max(1),
            Slicing::Marks => e.marked(&cuts.marks, cuts.frames, cuts.frames).len(),
            // The notes heard for a tenth of a second or more in the part kept: one cut off by the trim is
            // still a note there. (The slices themselves are heard again in the sample as edited.)
            Slicing::Notes => {
                let (a, b) = (e.start.min(e.end), e.start.max(e.end));
                let (a, b) = (a * cuts.frames as f32, b * cuts.frames as f32);
                let kept = |n: &&Sung| (n.to as f32).min(b) - (n.from as f32).max(a) >= 0.1 * cuts.rate;
                cuts.tune.iter().filter(kept).count().max(1)
            }
        }
    }

    fn split_picked(&mut self, s: &mut State) {
        if self.panel.split.is_some() {
            return;
        }
        let Some((title, path)) = self.picked.clone() else { return say(s, "Pick a song first".into()) };
        let slot = Arc::new(Mutex::new(None));
        let (out, t) = (slot.clone(), title.clone());
        let started = std::thread::Builder::new()
            .name("create-stems".into())
            .spawn(move || {
                let got = split(&path, &t);
                if let Ok(mut o) = out.lock() {
                    *o = Some(got);
                }
            })
            .is_ok();
        if started {
            self.panel.split = Some((title, slot));
            say(s, "Splitting into stems".into());
        }
    }

    /// Lets auditioned notes go, takes in the mic, the waveform and the stems as they come.
    pub(super) fn sound_tick(&mut self, s: &mut State) {
        if let Some((ch, key, until)) = self.panel.heard {
            match (until, &self.live) {
                (None, Some(live)) => {
                    live.audition(ch, key, 0.85);
                    self.panel.heard = Some((ch, key, Some(Instant::now() + std::time::Duration::from_millis(700))));
                }
                (Some(t), Some(live)) if Instant::now() >= t => {
                    live.audition(ch, key, 0.0);
                    self.panel.heard = None;
                }
                (_, None) => self.panel.heard = None,
                _ => {}
            }
        }
        self.look_tick();
        self.heard_note.collect();
        self.keep_tick(s);
        let Some((title, slot)) = &self.panel.split else { return };
        let Some(got) = slot.lock().ok().and_then(|mut g| g.take()) else { return };
        let title = title.clone();
        self.panel.split = None;
        match got {
            Ok(stems) if !stems.is_empty() => {
                self.edit();
                for (name, path) in stems {
                    let fit = Edit { fit_tempo: true, ..Edit::default() };
                    self.channel = self.project.add_channel(&name, Sound::Sample(path, fit));
                }
                say(s, format!("{title}: its stems are channels, in time with the song"));
            }
            Ok(_) => say(s, "No stems came out".into()),
            Err(e) => say(s, e),
        }
    }

    /// The shape and seconds of the sound file the open channel's synth plays, once it was looked at.
    pub(super) fn synth_look(&self) -> Option<(&[f32], f32)> {
        let (Sound::Partials(path) | Sound::Grains(path)) = &self.project.channels.get(self.channel)?.sound else {
            return None;
        };
        self.panel.look.as_ref().filter(|l| l.0 == *path).map(|l| (&l.1[..], l.2))
    }

    /// Starts working out the open sample's look when it changed, and takes it once made.
    fn look_tick(&mut self) {
        if let Some(slot) = &self.panel.looking
            && let Some(got) = slot.lock().ok().and_then(|mut g| g.take())
        {
            self.panel.look = Some(got);
            self.panel.looking = None;
        }
        let sound = self.project.channels.get(self.channel).map(|c| &c.sound);
        let Some(Sound::Sample(path, _) | Sound::Partials(path) | Sound::Grains(path)) = sound else { return };
        if self.panel.looking.is_some() || self.panel.look.as_ref().is_some_and(|l| &l.0 == path) {
            return;
        }
        let slot = Arc::new(Mutex::new(None));
        let (out, path) = (slot.clone(), path.clone());
        let _ = std::thread::Builder::new().name("create-look".into()).spawn(move || {
            let Ok(t) = sugar_decode::file(&path) else { return };
            let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
            let s = djsugar_studio::Sample::stereo(t.rate as f32, left, right);
            let per = s.len().div_ceil(PEAKS).max(1);
            let peaks = (0..PEAKS)
                .map(|i| {
                    let a = (i * per).min(s.len());
                    let b = (a + per).min(s.len());
                    s.left[a..b].iter().chain(&s.right[a..b]).fold(0.0f32, |m, x| m.max(x.abs()))
                })
                .collect();
            let secs = s.len() as f32 / s.rate;
            let marks = crate::create::cue::read(&path);
            let tune = if secs <= TUNE_MOST { pitch::tune(&s) } else { Vec::new() };
            let onsets = Onsets::find(&s);
            let notes = ear::found(&s, &tune, &onsets.at(0.6));
            let hits = onsets.slices(0.6).len();
            let sounds = crate::create::sound::sounding(&s);
            let cuts = Cuts { hits, marks, frames: s.len(), rate: s.rate, tune, notes, sounds };
            let heard = hear(&s);
            if let Ok(mut o) = out.lock() {
                *o = Some((path, peaks, secs, heard, cuts));
            }
        });
        self.panel.looking = Some(slot);
    }

    pub(super) fn sound_section(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let (mut x, y) = (r.x + 8.0, r.y + 4.0);
        let ch = &self.project.channels[self.channel];
        let name = ch.name.clone();
        let (mark, _, kind) = super::sound_mark(&self.project.channels[self.channel].sound);
        kit::badge(p, Rect::new(x, y, 36.0, 36.0), mark, look::hue(self.channel));
        let body = Rect::new(r.x, y + 46.0, r.w, r.h - 50.0);
        // On a phone held upright the marks say it without their words.
        let small = r.w < UPRIGHT;
        let narrow = r.w < NARROWEST;
        let room = match (narrow, small) {
            (true, _) => -8.0,
            (_, true) => 64.0,
            _ => 114.0,
        };
        // The narrowest have room for the badge alone.
        if !narrow {
            p.text_in(x + 46.0, y + 17.0, room, kit::TITLE, &name);
            p.text_in(x + 46.0, y + 32.0, room, kit::CAPTION, kind);
        }
        x += room + 54.0;
        // The FM synth's grid takes the room between the name and what stands over its other half.
        let raised = self.fm_raised(body);
        if raised {
            x = r.x + r.w - 8.0 - super::fxui_fm::ASIDE;
        }
        let hear = Target::Create(Cr::Sound(Sp::Hear));
        let (w, word) = if small { (TOUCH, "") } else { (84.0, "Hear") };
        kit::tool(p, s, Rect::new(x, y, w, 36.0), (Some(kit::Icon::Play), word), kit::Look::Main(SUGAR), hear);
        x += w + 6.0;
        let on = self.rec.recording();
        let rec = if on { format!("Stop {:.1}s", self.rec.seconds()) } else { word.replace("Hear", "Record") };
        let rx = x;
        let w = if small && !on { TOUCH } else { 104.0 };
        x = chip(p, s, Rect::new(x, y, w, 36.0), &rec, on, Cr::Sound(Sp::Record)) + 6.0;
        if on {
            p.rect(rx + 4.0, y + 32.0, (w - 8.0) * self.rec.level().min(1.0), 3.0, 1.5, TEXT);
        }
        if matches!(self.project.channels[self.channel].sound, Sound::Sample(..)) {
            x = chip(
                p,
                s,
                Rect::new(x, y, if small { 58.0 } else { 64.0 }, 36.0),
                "Edit",
                false,
                Cr::Edit(super::edit::Ed::Channel),
            ) + 6.0;
        }
        x = self.to_pads_chip(p, s, Rect::new(x, y, if small { 50.0 } else { 84.0 }, 36.0));
        x = self.keep_chips(p, s, (x, y), r.x + r.w - 192.0);
        if let Some((title, _)) = &self.panel.split {
            p.text_in(x, y + 24.0, r.x + r.w - x - 8.0, SMALL, &format!("Splitting {title}..."));
        }
        let w = if small { TOUCH } else { 84.0 };
        self.knobs_chip(p, s, Rect::new(r.x + r.w - w - 8.0, y, w, 36.0));
        // Beside the knobs, and the plugins where there are any.
        let beside = if cfg!(any(target_os = "android", target_os = "ios")) { 2.0 } else { 3.0 };
        self.wave_chip(p, s, Rect::new(r.x + r.w - (w + 8.0) * beside, y, w, 36.0));
        if self.wave_shown() {
            return self.wave_page(p, s, body);
        }
        self.hardware_chip(p, s, Rect::new(r.x + r.w - 92.0, y, 84.0, 36.0));
        if self.hardware_shown() {
            return self.hardware(p, s, body);
        }
        if self.knobs_shown() {
            return self.synth_panel(p, s, body);
        }
        if matches!(self.project.channels[self.channel].sound, Sound::Sample(..)) {
            self.sample_editor(p, s, body);
        } else {
            self.presets(p, s, body);
        }
    }

    fn presets(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let current = preset_of(&self.project.channels[self.channel].sound);
        let (mut x, mut y) = (r.x + 8.0, r.y);
        // A phone has room for the tags or for the presets and their families.
        let small = r.h < SMALL_PAGE;
        let tagging = small && self.panel.shelf.open;
        let families = if tagging { 0 } else { Family::ALL.len() + 1 };
        for (i, name) in [(EVERY, "All")].into_iter().chain((0..).zip(Family::ALL.map(Family::name))).take(families) {
            let w = (p.text_width(LABEL, name) + 24.0).max(TOUCH + 8.0);
            if x + w > r.x + r.w - 8.0 {
                (x, y) = (r.x + 8.0, y + 42.0);
            }
            x = chip(p, s, Rect::new(x, y, w, 36.0), name, self.panel.family == i, Cr::Sound(Sp::Family(i))) + 6.0;
        }
        // The search, the tags, the favourites and the steps from preset to preset.
        let w = 48.0;
        y += if tagging { 0.0 } else { 42.0 };
        let starred = self.panel.family == STARRED;
        let favourites = Rect::new(r.x + r.w - 3.0 * w - 20.0, y, w, 36.0);
        chip(p, s, favourites, "", starred, Cr::Sound(Sp::Starred));
        star(p, (favourites.x + w * 0.5, y + 18.0), 8.0, starred);
        chip(p, s, Rect::new(r.x + r.w - 2.0 * w - 14.0, y, w, 36.0), "<", false, Cr::Sound(Sp::Step(-1)));
        chip(p, s, Rect::new(r.x + r.w - w - 8.0, y, w, 36.0), ">", false, Cr::Sound(Sp::Step(1)));
        self.shelf_bar(p, s, Rect::new(r.x + 8.0, y, favourites.x - r.x - 14.0, 36.0), small);
        y += 44.0;
        if self.panel.shelf.open {
            y = self.shelf_tags(p, s, Rect::new(r.x + 8.0, y, r.w - 16.0, r.y + r.h - y));
            if small {
                self.panel.grid = Rect::new(0.0, 0.0, 0.0, 0.0);
                return;
            }
        }
        let stars = self.stars();
        // Big tiles, as many across as fit at a thumb's width.
        // Wider on a wide screen, where each tile also says which instrument plays it.
        let cols = ((r.w - 16.0) / if r.w >= 1100.0 { 236.0 } else { 170.0 }).floor().max(2.0);
        let tw = (r.w - 16.0 - (cols - 1.0) * 6.0) / cols;
        // Whole rows only, scrolled a row at a time, over the hint's line while no preset plays here.
        let line = ROW + 6.0;
        let all: Vec<_> = self.listed().into_iter().filter_map(|k| Some((k, PRESETS.get(k)?))).collect();
        // Among the favourites, with nothing narrowing them: a tile that keeps the open sound, then the user's own.
        let starred = starred && !self.narrowed();
        let own: Vec<String> =
            if starred { self.own_sounds().iter().map(|o| o.0.clone()).collect() } else { Vec::new() };
        let lead = if starred { 1 + own.len() } else { 0 };
        let low = r.y + r.h - if current.is_none() { 22.0 } else { 0.0 };
        let fit = ((low - y + 6.0) / line).floor().max(1.0);
        let rows = ((lead + all.len()) as f32 / cols).ceil();
        let most = (rows - fit).max(0.0) * line;
        if std::mem::take(&mut self.panel.find)
            && let Some(k) = all.iter().position(|a| current == Some(a.0))
        {
            let at = ((lead + k) as f32 / cols).floor() * line;
            self.panel.scroll = self.panel.scroll.clamp((at - (fit - 1.0) * line).max(0.0), at);
        }
        self.panel.scroll = self.panel.scroll.min(most);
        self.panel.grid = Rect::new(r.x, y, r.w, fit * line);
        let first = (self.panel.scroll / line).round();
        if most > 0.0 {
            let (h, x) = (fit * line - 6.0, r.x + r.w - 5.0);
            p.rect(x, y, 3.0, h, 1.5, kit::INK0);
            p.rect(x, y + h * first / rows, 3.0, h * fit / rows, 1.5, kit::TEXT3);
        }
        for k in 0..lead + all.len() {
            let row = (k as f32 / cols).floor() - first;
            if row < 0.0 || row >= fit {
                continue;
            }
            let (cx, cy) = (r.x + 8.0 + (k as f32 % cols) * (tw + 6.0), y + row * line);
            let b = Rect::new(cx, cy, tw, ROW);
            if k < lead {
                // The tile that keeps, or one of the user's own with the corner that forgets it.
                let t = if k == 0 { Sp::Keep } else { Sp::Own(k as u16 - 1) };
                let (d, _) = kit::face(p, s, b, kit::Look::Plain, Target::Create(Cr::Sound(t)));
                let (mark, name) =
                    if k == 0 { (kit::Icon::Plus, "Keep this sound") } else { (kit::Icon::Sound, own[k - 1].as_str()) };
                kit::icon(p, (d.x + 20.0, d.y + d.h * 0.5), 8.0, mark, SUGAR);
                p.text_in(d.x + 38.0, d.y + d.h * 0.5 + 4.5, d.w - if k == 0 { 46.0 } else { 72.0 }, BODY, name);
                hit(s, b, Target::Create(Cr::Sound(t)));
                if k > 0 {
                    let corner = Rect::new(b.x + b.w - TOUCH, b.y, TOUCH, b.h);
                    kit::icon(
                        p,
                        (corner.x + TOUCH * 0.5, corner.y + corner.h * 0.5),
                        6.0,
                        kit::Icon::Close,
                        kit::TEXT3,
                    );
                    hit(s, corner, Target::Create(Cr::Sound(Sp::Forget(k as u16 - 1))));
                }
                continue;
            }
            let (i, preset) = all[k - lead];
            let on = current == Some(i);
            let t = Target::Create(Cr::Sound(Sp::Preset(i as u16)));
            let (d, _) = kit::face(p, s, b, if on { kit::Look::On(SUGAR) } else { kit::Look::Plain }, t);
            let (mark, hue, _) = super::sound_mark(&Sound::Preset(i as u16));
            kit::icon(p, (d.x + 20.0, d.y + d.h * 0.5), 8.0, mark, hue);
            // Its name, the instrument that plays it where there is room to say so, and its star.
            let engine = preset.engine.name();
            let said = if tw >= 230.0 { p.text_width(kit::CAPTION, engine) + 8.0 } else { 0.0 };
            p.text_in(d.x + 38.0, d.y + d.h * 0.5 + 4.5, d.w - 72.0 - said, BODY, preset.name);
            if said > 0.0 {
                p.text(b.x + b.w - 34.0 - said, d.y + d.h * 0.5 + 3.5, kit::CAPTION, engine);
            }
            hit(s, b, Target::Create(Cr::Sound(Sp::Preset(i as u16))));
            let corner = Rect::new(b.x + b.w - TOUCH, b.y, TOUCH, b.h);
            star(p, (corner.x + TOUCH * 0.5, corner.y + corner.h * 0.5), 7.0, stars.contains(&(i as u16)));
            hit(s, corner, Target::Create(Cr::Sound(Sp::Star(i as u16))));
        }
        if all.is_empty() && self.narrowed() {
            let room = Rect::new(r.x, y, r.w, (low - y).min(200.0));
            kit::empty(p, room, kit::Icon::Search, "No preset is all of that", "Take a tag off, or try fewer letters");
        }
        let hint = match (starred && all.is_empty() && own.is_empty(), current) {
            (true, _) => "Tap a preset's star to keep it here",
            (false, None) => "Tap a preset to hear it and play it on this channel",
            _ => "",
        };
        if !hint.is_empty() {
            p.text(r.x + 10.0, r.y + r.h - 10.0, Style { colour: kit::TEXT3, ..SMALL }, hint);
        }
    }

    fn sample_editor(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(Sound::Sample(_, e)) = self.project.channels.get(self.channel).map(|c| c.sound.clone()) else {
            return;
        };
        // A tall page has the knobs under it too.
        let knobs = r.h >= KNOBS_UNDER && !self.project.channels[self.channel].descs().is_empty();
        let whole = r;
        let r = if knobs { Rect::new(r.x, r.y, r.w, (r.h * 0.5).floor()) } else { r };
        let info = match &self.panel.look {
            Some((_, _, secs, h, _)) => {
                let bpm = h.bpm.map_or_else(|| "no beat".to_owned(), |b| format!("{b:.0} BPM"));
                // One note is named as the note it is; anything else by its key.
                let key = h.key.map(|(t, m)| sugar_analysis::Key { tonic: t, minor: m }.name());
                let key = h.note.map(ear::name).or(key).map_or_else(String::new, |k| format!(" - {k}"));
                format!("{secs:.1} s - {bpm}{key}")
            }
            None => "Listening...".to_owned(),
        };
        p.text(r.x + 10.0, r.y + 12.0, SMALL, &info);
        let slicing = format!("Slice {}", e.slicing.name().to_lowercase());
        // A sample with one note can be put in tune by ear, one with a tune written out as notes.
        let tune = self.sample_note().map(|k| (format!("Tune {}", ear::name(k)), self.in_tune(), Sp::Tune));
        let sung = self.looked().is_some_and(|l| l.2.tune.len() > 1);
        let apart = self.looked().is_some_and(|l| ear::keys(&l.2.notes) > 1);
        let first = [
            Some(("Reverse".to_owned(), e.reverse, Sp::Reverse)),
            Some(("Normalize".to_owned(), e.normalize, Sp::Normalize)),
            Some(("Fit tempo".to_owned(), e.fit_tempo, Sp::FitTempo)),
            Some(("Fit key".to_owned(), e.fit_key, Sp::FitKey)),
            tune,
            Some((slicing, e.slicing != Slicing::Whole, Sp::Slicing)),
            Some(("To pattern".to_owned(), false, Sp::ToPattern)),
            sung.then(|| ("To notes".to_owned(), false, Sp::ToNotes)),
            apart.then(|| ("To keys".to_owned(), false, Sp::ToKeys)),
            Some(("To synth".to_owned(), false, Sp::Table)),
            Some(("To partials".to_owned(), false, Sp::Partials)),
            Some(("To grains".to_owned(), false, Sp::Grains)),
            // Lit when a tool of the second row is on, so it is not forgotten there.
            Some(("More".to_owned(), e.mono || e.swap || e.invert || e.level, Sp::More)),
            Some(("Reset".to_owned(), false, Sp::Reset)),
        ];
        // The second row: what is done to a take once, and a sampler's small switches.
        let second = [
            self.silence().map(|_| ("Trim silence".to_owned(), false, Sp::TrimSilence)),
            Some(("Mono".to_owned(), e.mono, Sp::Mono)),
            Some(("Swap sides".to_owned(), e.swap, Sp::SwapSides)),
            Some(("Invert".to_owned(), e.invert, Sp::Invert)),
            Some(("Remove DC".to_owned(), e.level, Sp::Level)),
            Some(("Back".to_owned(), false, Sp::More)),
        ];
        let toggles = if self.panel.more { &second[..] } else { &first[..] };
        // Each tool's place along its row and its width, and the row.
        let (mut x, mut row) = (8.0, 0);
        let mut places = Vec::with_capacity(toggles.len());
        for (label, _, t) in toggles.iter().flatten() {
            let mark = super::mark_of(Cr::Sound(*t)).map(|m| m.0);
            let w = kit::tool_width(p, mark, label, false).max(TOUCH);
            if x + w > r.w - 8.0 {
                (x, row) = (8.0, row + 1);
            }
            places.push((x, w, row));
            x += w + 6.0;
        }
        let cols = if r.w >= 760.0 { 4 } else { 2 };
        // The waveform: the part kept bright, slices and fades drawn over it. It leaves the tools their room.
        let rows = (row + 1 + 4 / cols) as f32 * 42.0;
        let high = (r.h - 20.0 - rows).clamp(TOUCH, WAVE_MOST);
        let wave = Rect::new(r.x + 8.0, r.y + 20.0, r.w - 16.0, high);
        self.panel.wave = wave;
        kit::well(p, wave);
        let (a, b) = (e.start.min(e.end), e.start.max(e.end));
        if let Some((_, peaks, secs, _, _)) = &self.panel.look {
            let hue = look::hue(self.channel);
            look::waveform(p, wave, peaks, |u| {
                let at = if e.reverse { a + b - u } else { u };
                if (a..=b).contains(&at) { hue } else { kit::LINE }
            });
            let span = (b - a) * secs;
            let fade_w = |ms: u16| (f32::from(ms) / 1000.0 / span.max(0.01)).min(1.0) * (b - a) * wave.w;
            let (x0, x1) = (wave.x + a * wave.w, wave.x + b * wave.w);
            if e.fade_in > 0 {
                p.tri([(x0, wave.y), (x0, wave.y + wave.h), (x0 + fade_w(e.fade_in), wave.y)], 1.0, fade(0, 0x80));
            }
            if e.fade_out > 0 {
                p.tri([(x1, wave.y), (x1, wave.y + wave.h), (x1 - fade_w(e.fade_out), wave.y)], 1.0, fade(0, 0x80));
            }
            let n = self.slice_count();
            if n > 1 && e.slicing == Slicing::Beats && !e.reverse {
                for k in 1..n {
                    let sx = x0 + (x1 - x0) * k as f32 / n as f32;
                    p.rect(sx, wave.y + 4.0, 1.0, wave.h - 8.0, 0.0, TEXT);
                }
            }
        }
        // The cuts kept in the file, or where the notes heard in it start.
        let cuts = self.panel.look.as_ref().map(|l| &l.4);
        let starts: Vec<usize> = match (cuts, e.slicing) {
            (Some(c), Slicing::Marks) => c.marks.clone(),
            (Some(c), Slicing::Notes) if !e.reverse => c.tune.iter().map(|n| n.from).collect(),
            _ => Vec::new(),
        };
        let frames = cuts.map_or(1, |c| c.frames.max(1)) as f32;
        for m in starts.iter().map(|m| *m as f32 / frames).filter(|m| (a..b).contains(m)) {
            p.rect(wave.x + m * wave.w, wave.y + 4.0, 1.0, wave.h - 8.0, 0.0, TEXT);
        }
        for edge in [a, b] {
            let ex = wave.x + edge * wave.w;
            p.rect(ex - 2.0, wave.y, 4.0, wave.h, 2.0, TEXT);
        }
        hit(s, wave, Target::Create(Cr::Sound(Sp::Wave)));
        let mut y = wave.y + wave.h + 6.0;
        for ((label, on, t), (x, w, row)) in toggles.iter().flatten().zip(places) {
            chip(p, s, Rect::new(r.x + x, y + row as f32 * 42.0, w, 36.0), label, *on, Cr::Sound(*t));
        }
        y += (row + 1) as f32 * 42.0;
        let steppers: [(String, Sp, Sp); 4] = [
            (format!("Pitch {:+}", e.semis), Sp::Pitch(-1), Sp::Pitch(1)),
            (format!("Fade in {} ms", e.fade_in), Sp::FadeIn(-1), Sp::FadeIn(1)),
            (format!("Fade out {} ms", e.fade_out), Sp::FadeOut(-1), Sp::FadeOut(1)),
            (format!("Gain {:+.0} dB", e.gain), Sp::Gain(-1), Sp::Gain(1)),
        ];
        let cw = (r.w - 16.0 - (cols - 1) as f32 * 8.0) / cols as f32;
        for (k, (label, down, up)) in steppers.iter().enumerate() {
            let cx = r.x + 8.0 + (k % cols) as f32 * (cw + 8.0);
            let cy = y + (k / cols) as f32 * 42.0;
            if cy + 36.0 > r.y + r.h {
                break;
            }
            chip(p, s, Rect::new(cx, cy, TOUCH, 36.0), "-", false, Cr::Sound(*down));
            chip(p, s, Rect::new(cx + cw - TOUCH, cy, TOUCH, 36.0), "+", false, Cr::Sound(*up));
            let mid = Rect::new(cx + TOUCH, cy, cw - 2.0 * TOUCH, 36.0);
            kit::centred(p, mid, Style { colour: TEXT, ..LABEL }, label);
        }
        if knobs {
            y += (4 / cols) as f32 * 42.0 + 10.0;
            self.synth_panel(p, s, Rect::new(whole.x, y, whole.w, whole.y + whole.h - y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{SECTIONS, SOUND};
    use super::*;
    use crate::state::View;

    fn state() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        s
    }

    fn press(s: &mut State, t: Sp) {
        s.create_press(Cr::Sound(t), (0.0, 0.0));
        s.create_release(Cr::Sound(t), (0.0, 0.0));
    }

    fn sample(s: &mut State) -> usize {
        let c = s.create.project.add_channel("Loop", Sound::Sample("/x/loop.wav".into(), Edit::default()));
        s.create.channel = c;
        c
    }

    fn edit_of(s: &State, c: usize) -> Edit {
        match &s.create.project.channels[c].sound {
            Sound::Sample(_, e) => *e,
            _ => panic!("a sample"),
        }
    }

    #[test]
    fn audio_kept_in_create_is_opus_that_reads_back() {
        let dir = std::env::temp_dir().join(format!("create-take-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("take.opus");
        let tone = (0..44_100).map(|i| (i as f32 * 0.06).sin() * 0.5).collect();
        write_audio(&path, &djsugar_studio::Sample::mono(44_100.0, tone)).unwrap();
        let back = sugar_decode::file(&path).unwrap();
        assert_eq!(back.rate, 48_000);
        assert!((back.frames.len() as f32 / 48_000.0 - 1.0).abs() < 0.05, "{}", back.frames.len());
        assert!(back.frames.iter().any(|f| f[0].abs() > 0.3));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_preset_tapped_plays_on_the_channel_and_names_it() {
        let mut s = state();
        s.create.channel = 4;
        let n = PRESETS.iter().position(|p| p.name == "Warm pad").unwrap();
        press(&mut s, Sp::Preset(n as u16));
        let ch = &s.create.project.channels[4];
        assert_eq!((ch.sound.clone(), ch.name.as_str()), (Sound::Preset(n as u16), "Warm pad"));
        assert_eq!(s.create.panel.family, family_index(Family::Pad), "its family is shown");
        press(&mut s, Sp::Step(1));
        assert_eq!(s.create.project.channels[4].sound, Sound::Preset(n as u16 + 1));
        assert_eq!(s.create.project.channels[4].name, PRESETS[n + 1].name, "still named for its sound");
        assert!(s.create.panel.heard.is_some(), "and heard");
    }

    #[test]
    fn a_starred_preset_is_among_the_favourites_here_and_in_the_browser_until_its_star_is_tapped_again() {
        let mut s = state();
        let place = |name: &str| PRESETS.iter().position(|p| p.name == name).unwrap() as u16;
        let (pad, kick) = (place("Warm pad"), place("Kick 808"));
        for (w, h) in [(772.0, 360.0), (1920.0, 1080.0)] {
            press(&mut s, Sp::Family(family_index(Family::Pad)));
            super::super::tests::paint_at(&mut s, w, h);
            // Every star is a finger wide, on the screen, and on its own preset's tile.
            let stars =
                |x: &&crate::state::Hit| matches!(x.target, Target::Create(Cr::Sound(Sp::Star(_) | Sp::Starred)));
            for x in s.hits.iter().filter(stars) {
                assert!(x.rect.w >= TOUCH - 0.5 && x.rect.x >= 0.0 && x.rect.x + x.rect.w <= w, "{:?}", x.rect);
            }
            let star = s.rect_of(Target::Create(Cr::Sound(Sp::Star(pad)))).expect("its star");
            let tile = s.hits.iter().find(|x| x.target == Target::Create(Cr::Sound(Sp::Preset(pad)))).unwrap().rect;
            let mid = (star.x + star.w * 0.5, star.y + star.h * 0.5);
            assert!(tile.hit(mid.0, mid.1));
            assert_eq!(s.over(mid.0, mid.1), Some(Target::Create(Cr::Sound(Sp::Star(pad)))));
        }
        let before = s.create.project.channels[s.create.channel].sound.clone();
        press(&mut s, Sp::Star(pad));
        press(&mut s, Sp::Star(kick));
        assert_eq!(s.create.project.channels[s.create.channel].sound, before, "a star picks no preset");
        assert!(s.create.browser.kept().starred("sound Warm pad"), "the browser has it starred too");
        press(&mut s, Sp::Starred);
        super::super::tests::paint_at(&mut s, 772.0, 360.0);
        let shown = |s: &State, n: u16| s.rect_of(Target::Create(Cr::Sound(Sp::Preset(n)))).is_some();
        assert!(shown(&s, pad) && shown(&s, kick), "of any family");
        // A favourite of another family picked leaves the favourites shown.
        press(&mut s, Sp::Preset(kick));
        assert_eq!(s.create.project.channels[s.create.channel].sound, Sound::Preset(kick));
        press(&mut s, Sp::Star(pad));
        super::super::tests::paint_at(&mut s, 772.0, 360.0);
        assert!(!shown(&s, pad) && shown(&s, kick));
    }

    #[test]
    fn a_sound_made_with_the_knobs_is_kept_played_again_and_forgotten() {
        use djsugar_studio::instrument::InstrumentSpec;
        use djsugar_studio::param::{ParamId, Slot};

        use crate::create::CHANNEL_KNOB;
        let dir = std::env::temp_dir().join(format!("djsugar-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        let mut s = state();
        // An organ with a drawbar pushed in, under a name of its own.
        let c = s.create.channel;
        let organ = InstrumentSpec::new(djsugar_studio::instrument::Kind::Organ);
        s.create.project.set_sound(c, Sound::Studio(organ));
        s.create.project.channels[c].name = "Sunday".into();
        s.with_create(|cr, _| cr.project.set_learned(ParamId::new(c as u16, Slot::Source, CHANNEL_KNOB), 0.25));
        let made = s.create.project.channels[c].spec().unwrap();
        assert_eq!(made.value(0), 2.0);
        press(&mut s, Sp::Keep);
        // The next launch shows it among the favourites, a finger wide with its corner, and plays it on any channel.
        let mut next = state();
        press(&mut next, Sp::Starred);
        for (w, h) in [(772.0, 360.0), (1920.0, 1080.0)] {
            super::super::tests::paint_at(&mut next, w, h);
            for t in [Sp::Keep, Sp::Own(0), Sp::Forget(0)] {
                let r = next.rect_of(Target::Create(Cr::Sound(t))).unwrap_or_else(|| panic!("{t:?} at {w}"));
                assert!(r.w >= TOUCH - 0.5 && r.h >= TOUCH - 0.5 && r.x >= 0.0 && r.x + r.w <= w, "{t:?}: {r:?}");
            }
            assert!(next.rect_of(Target::Create(Cr::Sound(Sp::Own(1)))).is_none(), "one sound was kept");
        }
        press(&mut next, Sp::Own(0));
        let ch = &next.create.project.channels[next.create.channel];
        assert_eq!((ch.name.as_str(), ch.spec().unwrap()), ("Sunday", made.clone()));
        next.create_press(Cr::Undo, (0.0, 0.0));
        assert_ne!(next.create.project.channels[next.create.channel].name, "Sunday", "undo takes it back");
        press(&mut next, Sp::Forget(0));
        super::super::tests::paint_at(&mut next, 772.0, 360.0);
        assert!(next.rect_of(Target::Create(Cr::Sound(Sp::Own(0)))).is_none());
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "writes pictures"]
    fn sound_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        let dir = std::env::temp_dir().join(format!("djsugar-sound-shots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::keep_in(Some(dir.clone()));
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            let mut s = state();
            let place = |name: &str| PRESETS.iter().position(|p| p.name == name).unwrap();
            for name in ["Warm pad", "Kick 808", "Grand piano", "Jazz drawbars"] {
                press(&mut s, Sp::Star(place(name) as u16));
            }
            s.with_create(|c, s| c.set_preset(s, place("Stage tines")));
            press(&mut s, Sp::Keep);
            for (family, name) in [(Family::Keys, "keys"), (Family::Drum, "drum")] {
                press(&mut s, Sp::Family(family_index(family)));
                super::super::tests::shot(&mut s, (w, h, scale), &format!("{out}/sound-{name}-{tag}.png"));
            }
            press(&mut s, Sp::Starred);
            super::super::tests::shot(&mut s, (w, h, scale), &format!("{out}/sound-favourites-{tag}.png"));
            for (kind, name) in [
                (djsugar_studio::instrument::Kind::Organ, "organ"),
                (djsugar_studio::instrument::Kind::Piano, "piano"),
                (djsugar_studio::instrument::Kind::Drum, "drum-knobs"),
            ] {
                let c = s.create.channel;
                s.create.project.set_sound(c, Sound::Studio(djsugar_studio::instrument::InstrumentSpec::new(kind)));
                s.create.fx.knobs = true;
                super::super::tests::shot(&mut s, (w, h, scale), &format!("{out}/sound-{name}-{tag}.png"));
                s.create.fx.knobs = false;
            }
        }
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_preset_of_a_family_is_reached_by_dragging_the_grid() {
        let mut s = state();
        for f in 0..Family::ALL.len() {
            // The one shown pressed again would show them all.
            if usize::from(s.create.panel.family) != f {
                press(&mut s, Sp::Family(f as u8));
            }
            let of: Vec<usize> = djsugar_studio::instrument::presets::of(Family::ALL[f]).map(|p| p.0).collect();
            let mut seen = std::collections::HashSet::new();
            for _ in 0..of.len() + 1 {
                super::super::tests::paint_at(&mut s, 772.0, 360.0);
                let on = |i: &&usize| s.rect_of(Target::Create(Cr::Sound(Sp::Preset(**i as u16)))).is_some();
                let shown: Vec<usize> = of.iter().filter(on).copied().collect();
                assert!(!shown.is_empty());
                let t = Cr::Sound(Sp::Preset(shown[0] as u16));
                seen.extend(shown);
                s.create_press(t, (100.0, 200.0));
                s.create_drag(t, 100.0, 146.0);
                s.create_release(t, (100.0, 146.0));
            }
            assert_eq!(seen.len(), of.len(), "{}", Family::ALL[f].name());
            assert!(s.create.panel.heard.is_none(), "a drag picks none");
        }
    }

    #[test]
    fn the_sample_editor_changes_the_edit_and_undo_takes_it_back() {
        let mut s = state();
        let c = sample(&mut s);
        for t in [Sp::Reverse, Sp::FitTempo, Sp::Slicing, Sp::Pitch(1), Sp::Pitch(1), Sp::FadeIn(1), Sp::Gain(-1)] {
            press(&mut s, t);
        }
        let e = edit_of(&s, c);
        assert!(e.reverse && e.fit_tempo);
        assert_eq!((e.slicing, e.semis, e.fade_in, e.gain), (Slicing::Beats, 2, 10, -1.0));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(edit_of(&s, c).gain, 0.0, "one step back");
        press(&mut s, Sp::Reset);
        assert!(edit_of(&s, c).is_plain());
    }

    #[test]
    fn a_samples_buttons_stand_apart_on_every_phone_held_upright() {
        let mut s = state();
        sample(&mut s);
        for w in [360.0, 390.0, 411.0, 479.0] {
            super::super::tests::paint_at(&mut s, w, 800.0);
            let row = [
                Cr::Sound(Sp::Hear),
                Cr::Sound(Sp::Record),
                Cr::Edit(super::super::edit::Ed::Channel),
                Cr::Pads(super::super::pads::Pd::ChopOpen),
                Cr::Fx(super::super::fxui::Fx::Knobs),
            ];
            let at: Vec<Rect> = row.iter().map(|t| s.rect_of(Target::Create(*t)).expect("on the row")).collect();
            assert!(at.windows(2).all(|r| r[0].x + r[0].w <= r[1].x + 0.5), "{w}: {at:?}");
            assert!(at.iter().all(|r| r.w >= TOUCH - 0.5), "{w}: {at:?}");
        }
    }

    #[test]
    fn a_sample_becomes_a_synth_and_undo_brings_it_back() {
        let mut s = state();
        let c = sample(&mut s);
        press(&mut s, Sp::Table);
        assert_eq!(s.create.project.channels[c].sound, Sound::Table("/x/loop.wav".into()));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert!(edit_of(&s, c).is_plain());
        press(&mut s, Sp::Partials);
        assert_eq!(s.create.project.channels[c].sound, Sound::Partials("/x/loop.wav".into()));
        assert!(s.create.knobs_shown(), "its knobs are what it is played with now");
        s.create_press(Cr::Undo, (0.0, 0.0));
        s.create.sample_edit().unwrap().start = 0.4;
        press(&mut s, Sp::Grains);
        let ch = &s.create.project.channels[c];
        assert_eq!(
            (&ch.sound, ch.spec().unwrap().value(grains::POSITION)),
            (&Sound::Grains("/x/loop.wav".into()), 0.4)
        );
        s.create_press(Cr::Undo, (0.0, 0.0));
        s.create.sample_edit().unwrap().start = 0.0;
        assert!(edit_of(&s, c).is_plain());
    }

    #[test]
    fn the_trim_edges_follow_a_drag_on_the_waveform() {
        let mut s = state();
        let c = sample(&mut s);
        s.create.panel.wave = Rect::new(0.0, 0.0, 1000.0, 100.0);
        s.create_press(Cr::Sound(Sp::Wave), (100.0, 50.0));
        s.create_drag(Cr::Sound(Sp::Wave), 250.0, 50.0);
        s.create_press(Cr::Sound(Sp::Wave), (900.0, 50.0));
        s.create_drag(Cr::Sound(Sp::Wave), 800.0, 50.0);
        let e = edit_of(&s, c);
        assert_eq!((e.start, e.end), (0.25, 0.8));
    }

    #[test]
    fn slices_go_into_the_pattern_a_beat_apart() {
        let mut s = state();
        let c = sample(&mut s);
        press(&mut s, Sp::Slicing);
        s.create.panel.look = Some((
            "/x/loop.wav".into(),
            vec![0.5; 8],
            2.0,
            Heard { bpm: Some(120.0), ..Heard::default() },
            Cuts::default(),
        ));
        press(&mut s, Sp::ToPattern);
        let notes = &s.create.project.patterns[s.create.pattern].notes[c];
        let keys: Vec<u8> = notes.iter().map(|n| n.pitch).collect();
        assert_eq!(keys, [36, 37, 38, 39], "2 s at 120 BPM is four beats");
        assert_eq!(notes[1].at, STEP * 4);
    }

    fn looked(s: &mut State, cuts: Cuts) {
        let heard = Heard { bpm: Some(120.0), ..Heard::default() };
        s.create.panel.look = Some(("/x/loop.wav".into(), vec![0.5; 8], 2.0, heard, cuts));
    }

    /// The sample looked at is heard to play the one note `note`.
    fn heard_note(s: &mut State, note: f32) {
        s.create.panel.look.as_mut().expect("looked at").3.note = Some(note);
    }

    #[test]
    fn a_sample_is_put_in_tune_by_ear_and_a_step_still_plays_it_as_it_is() {
        let mut s = state();
        let c = sample(&mut s);
        let knobs = |s: &State| {
            let spec = s.create.project.channels[c].spec().unwrap();
            (spec.value(knob::ROOT), spec.value(knob::TUNE))
        };
        press(&mut s, Sp::Tune);
        assert_eq!(knobs(&s), (60.0, 0.0), "nothing heard yet, nothing done");
        looked(&mut s, Cuts::default());
        heard_note(&mut s, 33.25);
        press(&mut s, Sp::Pitch(1));
        press(&mut s, Sp::Tune);
        let (root, tune) = knobs(&s);
        assert!(root == 34.0 && (tune + 0.25).abs() < 1e-4, "a quarter tone sharp of A#1 once pitched up: {tune}");
        assert_eq!(s.create.project.channels[c].step_key(), 34);
        assert!(s.create.in_tune());
        assert_eq!(s.create.panel.heard.map(|h| h.1), Some(34), "heard at its own pitch");
        press(&mut s, Sp::Tune);
        assert_eq!(knobs(&s), (60.0, 0.0), "and back");
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(knobs(&s).0, 34.0);
    }

    #[test]
    fn a_tune_heard_in_a_sample_becomes_notes_on_a_channel_of_its_own() {
        let mut s = state();
        let c = sample(&mut s);
        let sung = |from, to, key| Sung { from, to, key, level: 1.0 };
        // At 48 kHz and the song's 120 BPM a step is 6000 frames; the last note ends past the pattern's 16 steps.
        s.create.project.bpm = 120.0;
        let tune = vec![sung(6000, 30_000, 60), sung(30_000, 54_000, 64), sung(54_000, 126_000, 67)];
        looked(&mut s, Cuts { frames: 130_000, rate: 48_000.0, tune, ..Cuts::default() });
        press(&mut s, Sp::Pitch(1));
        press(&mut s, Sp::ToNotes);
        let p = &s.create.project;
        assert_eq!((p.channels.len(), s.create.channel), (c + 2, c + 1), "a channel after it, opened");
        assert_eq!(p.channels[c + 1].name, "Loop tune");
        assert!(matches!(p.channels[c + 1].sound, Sound::Preset(n) if PRESETS[usize::from(n)].family == Family::Keys));
        let pat = &p.patterns[s.create.pattern];
        let got: Vec<(u32, u32, u8)> = pat.notes[c + 1].iter().map(|n| (n.at / STEP, n.len / STEP, n.pitch)).collect();
        assert_eq!(got, [(0, 4, 61), (4, 4, 65), (8, 12, 68)], "pitched as the sample is");
        assert_eq!(pat.len, 32, "the pattern grew to hold it");
        assert!(pat.notes[c].is_empty());
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(s.create.project.channels.len(), c + 1);
        // Reversed and with its first note cut off, the last note comes first and the first is left out.
        s.create.channel = c;
        press(&mut s, Sp::Reverse);
        match &mut s.create.project.channels[c].sound {
            Sound::Sample(_, e) => e.start = 31_000.0 / 130_000.0,
            _ => unreachable!(),
        }
        press(&mut s, Sp::ToNotes);
        let pat = &s.create.project.patterns[s.create.pattern];
        let got: Vec<(u32, u32, u8)> = pat.notes[c + 1].iter().map(|n| (n.at / STEP, n.len / STEP, n.pitch)).collect();
        assert_eq!(got, [(0, 12, 68), (12, 4, 65)]);
    }

    #[test]
    fn notes_heard_in_a_sample_become_a_multi_sample_on_a_channel_of_its_own() {
        let dir = std::env::temp_dir().join(format!("create-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = state();
        let c = sample(&mut s);
        let f = |from, to, key| ear::Found { from, to, key, hold: None };
        looked(&mut s, Cuts { notes: vec![f(0, 9000, 48.0)], ..Cuts::default() });
        s.with_create(|c, s| c.tune_to_keys(s, &dir));
        assert_eq!(s.create.project.channels.len(), c + 1, "one note is no map");
        looked(&mut s, Cuts { notes: vec![f(0, 9000, 48.0), f(9000, 20_000, 55.1)], ..Cuts::default() });
        for made in 1..=2 {
            s.create.channel = c;
            s.with_create(|c, s| c.tune_to_keys(s, &dir));
            assert_eq!((s.create.project.channels.len(), s.create.channel), (c + 1 + made, c + made));
        }
        let files: Vec<PathBuf> = (1..=2)
            .map(|k| match &s.create.project.channels[c + k].sound {
                Sound::Multi(file, 0) => file.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_ne!(files[0], files[1], "a second map does not write over the first");
        assert_eq!(s.create.project.channels[c + 1].name, "Loop keys");
        assert_eq!(s.create.project.channels[c + 1].spec().unwrap().value(knob::LOOP_FADE), ear::FADE);
        let m = djsugar_studio::instrument::multi::from_sfz(&std::fs::read_to_string(&files[0]).unwrap(), &|_| None);
        assert_eq!(m.files, ["/x/loop.wav"]);
        assert_eq!(m.regions.iter().map(|r| r.keys).collect::<Vec<_>>(), [(0, 51), (52, 127)]);
        // A file whose name no map can say is played from a copy.
        let odd = dir.join("a=b.wav");
        std::fs::write(&odd, crate::sounds::wav(2, 48_000, &[0.5; 48_000])).unwrap();
        s.create.project.channels[c].sound = Sound::Sample(odd.clone(), Edit::default());
        s.create.panel.look.as_mut().unwrap().0 = odd;
        s.create.channel = c;
        s.with_create(|c, s| c.tune_to_keys(s, &dir));
        let Sound::Multi(file, 0) = &s.create.project.channels[c + 3].sound else { panic!() };
        assert_eq!(crate::create::pads::load(file, 0).map(|l| (l.regions.len(), l.sounds.len())), Some((2, 1)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn slicing_by_notes_counts_the_notes_heard_in_the_part_kept() {
        let mut s = state();
        let c = sample(&mut s);
        let sung = |from, key| Sung { from, to: from + 20_000, key, level: 1.0 };
        let tune = vec![sung(1000, 60), sung(30_000, 62), sung(60_000, 64), sung(90_000, 65)];
        looked(&mut s, Cuts { frames: 120_000, rate: 48_000.0, tune, ..Cuts::default() });
        for _ in 0..4 {
            press(&mut s, Sp::Slicing);
        }
        assert_eq!(edit_of(&s, c).slicing, Slicing::Notes);
        assert_eq!(s.create.slice_count(), 4);
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        // Cut inside the second note: what is left of it (0.2 s) is still a note; a sliver would not be.
        let start = |s: &mut State, at: f32| match &mut s.create.project.channels[c].sound {
            Sound::Sample(_, e) => e.start = at / 120_000.0,
            _ => unreachable!(),
        };
        start(&mut s, 40_000.0);
        assert_eq!(s.create.slice_count(), 3);
        start(&mut s, 48_000.0);
        assert_eq!(s.create.slice_count(), 2);
        press(&mut s, Sp::Slicing);
        assert_eq!(edit_of(&s, c).slicing, Slicing::Whole, "and round again");
    }

    #[test]
    fn the_second_row_trims_silence_and_has_the_small_switches() {
        let mut s = state();
        let c = sample(&mut s);
        looked(&mut s, Cuts { sounds: (0.25, 0.75), ..Cuts::default() });
        let drawn = |s: &mut State, t: Sp| {
            super::super::tests::paint_at(s, 890.0, 411.0);
            s.rect_of(Target::Create(Cr::Sound(t)))
        };
        assert!(drawn(&mut s, Sp::Mono).is_none() && drawn(&mut s, Sp::Reverse).is_some());
        press(&mut s, Sp::More);
        for t in [Sp::TrimSilence, Sp::Mono, Sp::SwapSides, Sp::Invert, Sp::Level, Sp::More] {
            let r = drawn(&mut s, t).unwrap_or_else(|| panic!("{t:?}"));
            assert!(r.h >= 36.0 && r.w >= TOUCH && r.x + r.w <= 890.5, "{t:?}: {r:?}");
        }
        assert!(drawn(&mut s, Sp::Reverse).is_none(), "one row at a time");
        press(&mut s, Sp::TrimSilence);
        let e = edit_of(&s, c);
        assert_eq!((e.start, e.end), (0.25, 0.75));
        assert!(drawn(&mut s, Sp::TrimSilence).is_none(), "nothing left to trim");
        for t in [Sp::Mono, Sp::SwapSides, Sp::Invert, Sp::Level, Sp::Invert] {
            press(&mut s, t);
        }
        let e = edit_of(&s, c);
        assert_eq!((e.mono, e.swap, e.invert, e.level), (true, true, false, true));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert!(edit_of(&s, c).invert, "each a step of undo");
        press(&mut s, Sp::More);
        assert!(drawn(&mut s, Sp::Reverse).is_some() && drawn(&mut s, Sp::Mono).is_none(), "and back");
        // A sound with no silence about it has nothing to trim.
        looked(&mut s, Cuts { sounds: (0.0, 1.0), ..Cuts::default() });
        press(&mut s, Sp::More);
        assert!(drawn(&mut s, Sp::TrimSilence).is_none() && drawn(&mut s, Sp::Mono).is_some());
    }

    #[test]
    fn tune_and_to_notes_are_offered_only_for_what_was_heard() {
        let mut s = state();
        sample(&mut s);
        let drawn = |s: &mut State, t: Sp| {
            super::super::tests::paint_at(s, 890.0, 411.0);
            s.rect_of(Target::Create(Cr::Sound(t)))
        };
        looked(&mut s, Cuts::default());
        assert!(drawn(&mut s, Sp::Tune).is_none() && drawn(&mut s, Sp::ToNotes).is_none());
        let sung = |from, key| Sung { from, to: from + 9000, key, level: 1.0 };
        looked(&mut s, Cuts { tune: vec![sung(0, 60), sung(9000, 62)], ..Cuts::default() });
        heard_note(&mut s, 45.0);
        for t in [Sp::Tune, Sp::ToNotes, Sp::Reset] {
            let r = drawn(&mut s, t).unwrap_or_else(|| panic!("{t:?}"));
            assert!(r.h >= 36.0 && r.w >= TOUCH && r.x + r.w <= 890.5, "{t:?}: {r:?}");
        }
        assert!(drawn(&mut s, Sp::ToKeys).is_none(), "no notes apart");
        // With every tool offered, none runs into another and the steppers still have room on a small phone.
        let f = |from, to, key| ear::Found { from, to, key, hold: None };
        let notes = vec![f(0, 9000, 60.0), f(9000, 18_000, 62.0)];
        looked(&mut s, Cuts { tune: vec![sung(0, 60), sung(9000, 62)], notes, ..Cuts::default() });
        heard_note(&mut s, 66.18);
        let knob_of_sound = |x: &&crate::state::Hit| matches!(x.target, Target::Create(Cr::Turn(id)) if id.slot == djsugar_studio::param::Slot::Source);
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (1600.0, 1000.0)] {
            super::super::tests::paint_at(&mut s, w, h);
            let all =
                [Sp::Reverse, Sp::Tune, Sp::ToPattern, Sp::ToNotes, Sp::ToKeys, Sp::Table, Sp::Reset, Sp::Gain(1)];
            let at =
                all.map(|t| s.rect_of(Target::Create(Cr::Sound(t))).unwrap_or_else(|| panic!("{t:?} at {w} x {h}")));
            for (i, a) in at.iter().enumerate() {
                assert!(a.x + a.w <= w + 0.5 && a.y + a.h <= h + 6.5, "{:?} at {w}: {a:?}", all[i]);
                let over = |b: &Rect| a.x + 1.0 < b.x + b.w && b.x + 1.0 < a.x + a.w && (a.y - b.y).abs() < 20.0;
                assert!(!at[..i].iter().any(over), "{:?} at {w}: {a:?}", all[i]);
            }
            // A tall page has the sampler's knobs under its tools, none in their way.
            let turns: Vec<Rect> = s.hits.iter().filter(knob_of_sound).map(|x| x.rect).collect();
            assert_eq!(turns.is_empty(), h < 1000.0, "{w} x {h}");
            assert!(turns.iter().all(|k| k.y >= at[7].y + at[7].h && k.y + k.h <= h), "{turns:?}");
        }
    }

    /// The page of a sample with every tool as pictures on phones and a desktop, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let sizes = [("small", 2316u32, 1080u32, 3.0f32), ("phone", 2316, 1080, 2.6), ("desktop", 1920, 1080, 1.0)];
        for (tag, w, h, scale) in sizes {
            let mut s = state();
            sample(&mut s);
            let sung = |from, key| Sung { from, to: from + 9000, key, level: 1.0 };
            let f = |from, to, key| ear::Found { from, to, key, hold: None };
            let notes = vec![f(0, 9000, 60.0), f(9000, 18_000, 62.0)];
            let tune = vec![sung(0, 60), sung(9000, 62)];
            looked(&mut s, Cuts { tune, notes, ..Cuts::default() });
            heard_note(&mut s, 66.18);
            let wave = (0..512).map(|i| (i as f32 * 0.7).sin().abs() * (1.0 - (i % 128) as f32 / 140.0));
            s.create.panel.look.as_mut().unwrap().1 = wave.collect();
            // The first row of tools, then the second with one of its switches on.
            for which in ["", "-more"] {
                if !which.is_empty() {
                    s.create.panel.look.as_mut().unwrap().4.sounds = (0.1, 0.9);
                    press(&mut s, Sp::More);
                    press(&mut s, Sp::Mono);
                }
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
                for _ in 0..2 {
                    p.begin(scale);
                    super::super::super::paint(&mut p, &mut s, w as f32 / scale, h as f32 / scale);
                }
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    std::fs::write(format!("{dir}/{tag}-sample{which}.ppm"), out).unwrap();
                });
            }
        }
    }

    #[test]
    fn the_sound_section_is_drawn_for_presets_and_samples_with_room_to_touch() {
        assert_eq!(SECTIONS[usize::from(SOUND)], "Sound");
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (1600.0, 1000.0)] {
            let mut s = state();
            for sampled in [false, true] {
                if sampled {
                    sample(&mut s);
                }
                super::super::tests::paint_at(&mut s, w, h);
                let t = if sampled { Sp::Reverse } else { Sp::Preset(0) };
                let r = s.rect_of(Target::Create(Cr::Sound(t))).unwrap_or_else(|| panic!("{t:?} at {w}"));
                assert!(r.h >= 36.0 && r.x + r.w <= w + 0.5, "{t:?} at {w}: {r:?}");
                let hear = s.rect_of(Target::Create(Cr::Sound(Sp::Hear))).expect("Hear is drawn");
                assert!(hear.w >= TOUCH);
            }
        }
    }
}
