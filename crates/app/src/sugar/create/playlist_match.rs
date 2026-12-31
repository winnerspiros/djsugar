//! Sounds put on the song in its own time and key: a library song or loop is fitted to the tempo and moved to the key
//! as it lands, from what the library measured of it or else once it is listened to; and a song on the playlist
//! split into its stems, a track each in a group of their own, all kept in step.

use std::path::Path;

use super::playlist::Home;
use super::playlist_do::insert_track;
use super::*;
use crate::create::sound::key_shift;
use crate::create::{SCALES, Track};
use crate::library::meta_cache;

/// Shorter than this a sound is a hit or a phrase, played as it is.
const LOOP: f32 = 3.0;
/// How often the project is looked over for sounds to make ready.
const LOOK: std::time::Duration = std::time::Duration::from_millis(500);

/// A song being split: its name, where the stems will be, the clip they take the place of and the arrangement it is in.
pub(super) type Stems = (String, Arc<Mutex<Option<Result<Vec<(String, PathBuf)>, String>>>>, Clip, Home);

impl Create {
    /// Fits audio clip `i`, just put down, to the song: at once when the library knows its tempo and key, else as
    /// soon as it has been listened to.
    pub(super) fn match_clip(&mut self, s: &mut State, i: usize) {
        let Some(Clip { kind: Kind::Audio(path), .. }) = self.project.clips.get(i) else { return };
        if !self.list.matching {
            return;
        }
        let path = path.clone();
        match meta_cache::get(&path) {
            Some(m) if m.bpm > 0.0 => self.fit_clip(s, i, m.bpm, m.key.map(|k| (k.tonic, k.minor)), m.secs),
            _ => {
                let secs = sugar_decode::seconds(&path).unwrap_or(0.0) as f32;
                if secs < LOOP {
                    return;
                }
                // Put down before, it has been heard already.
                match self.list.waves.heard(&path) {
                    Some((Some(bpm), key)) => self.fit_clip(s, i, bpm as f32, key, secs),
                    Some((None, _)) => {}
                    None => self.list.unmatched.push((path, secs)),
                }
            }
        }
    }

    /// The steps of the song the sound at `path` will take when it is put down, as far as is known before it is heard.
    pub(super) fn steps_of(&self, path: &Path) -> u32 {
        let known = meta_cache::get(path).filter(|m| self.list.matching && m.bpm > 0.0 && m.secs >= LOOP);
        let steps = known.map_or_else(
            || sugar_decode::seconds(path).unwrap_or(8.0) / self.project.seconds_per_step(),
            |m| f64::from(m.secs * m.bpm / 15.0),
        );
        (steps as u32).max(1)
    }

    /// Takes what was heard since the last frame to the clips waiting for it, those not turned by hand meanwhile.
    pub(super) fn match_tick(&mut self, s: &mut State) {
        // Not under a finger: a clip being carried goes back to how it was taken at each move.
        if self.list.hold.is_some() || self.list.unmatched.is_empty() {
            return;
        }
        let waiting = std::mem::take(&mut self.list.unmatched);
        for (path, secs) in waiting {
            let Some((bpm, key)) = self.list.waves.heard(&path) else {
                self.list.unmatched.push((path, secs));
                continue;
            };
            let Some(bpm) = bpm else { continue };
            let plain = |c: &Clip| !c.fit && c.speed == 1.0 && c.pitch == 0.0;
            let on: Vec<usize> = (0..self.project.clips.len())
                .filter(|&i| matches!(&self.project.clips[i].kind, Kind::Audio(p) if *p == path))
                .filter(|&i| plain(&self.project.clips[i]))
                .collect();
            for i in on {
                self.fit_clip(s, i, bpm as f32, key, secs);
            }
        }
    }

    /// Clip `i`, `secs` long at `bpm` in `key`, set to play at the song's tempo and in its key, over as many steps
    /// as that takes. The first sound of an empty project gives the project its tempo and key instead.
    fn fit_clip(&mut self, s: &mut State, i: usize, bpm: f32, key: Option<(u8, bool)>, secs: f32) {
        if secs < LOOP || !(40.0..=240.0).contains(&bpm) {
            return;
        }
        let alone = self.project.clips.iter().enumerate().all(|(k, c)| k == i || !matches!(c.kind, Kind::Audio(_)));
        let p = &mut self.project;
        // The tempo it was put down at, before it can change the project's.
        let song = p.bpm_at(p.clips[i].at as f32);
        let noted = p.patterns.iter().any(|x| x.notes.iter().any(|n| !n.is_empty()));
        let blank = (0..p.channels.len()).all(|c| p.patterns.iter().all(|x| x.is_empty(c)));
        if alone && blank && p.tempo.is_empty() {
            p.bpm = bpm;
        }
        let minor = SCALES[p.scale.min(SCALES.len() - 1)].1.contains(&3);
        let shift = match key {
            Some((tonic, own)) if alone && !noted => {
                let named = |n: &str| SCALES.iter().position(|x| x.0 == n);
                (p.root, p.scale) = (tonic, named(if own { "Minor" } else { "Major" }).unwrap_or(p.scale));
                0
            }
            // Every note is in the chromatic scale: no key to move to.
            Some(k) if SCALES[p.scale.min(SCALES.len() - 1)].1.len() < 12 => key_shift(k, p.root, minor),
            _ => 0,
        };
        let c = &mut p.clips[i];
        let was = c.len;
        (c.fit, c.tempo, c.pitch) = (true, bpm, f32::from(shift));
        // As long as it was put down, it takes the length it has now; one cut meanwhile keeps its own.
        let natural = |per_min: f32| ((secs * per_min / 15.0) as u32).max(1);
        if was.abs_diff(natural(song)) <= 1 {
            c.set_ticks(c.at_ticks(), natural(bpm) * STEP, c.offset_ticks());
        }
        let moved = match shift {
            0 => String::new(),
            n => format!(", moved {n:+} semitones to its key"),
        };
        let name = self.clip_name(i);
        say(s, format!("{name}: {bpm:.0} BPM, in time with the song{moved}"));
    }

    /// Until the studio first plays, reads and stretches the project's sounds beside the screen, so that Play finds
    /// them ready: looked at twice a second, and again as they come.
    pub(super) fn ahead_tick(&mut self) {
        if self.live.is_some() {
            (self.list.ahead, self.list.ahead_of) = (None, Vec::new());
            return;
        }
        let come = self.list.ahead.as_mut().is_some_and(render::Decoded::collect);
        if !come && self.list.ahead_at.is_some_and(|t| crate::clock::elapsed(t) < LOOK) {
            return;
        }
        self.list.ahead_at = Some(crate::clock::now());
        let p = &self.project;
        let clips = p.clips.iter().filter_map(|c| if let Kind::Audio(f) = &c.kind { Some(f) } else { None });
        let mut files: Vec<PathBuf> = clips.cloned().collect();
        files.extend(p.channels.iter().filter_map(|c| match &c.sound {
            Sound::Sample(f, _) | Sound::Table(f) => Some(f.clone()),
            _ => None,
        }));
        files.sort_unstable();
        files.dedup();
        if files.is_empty() || !come && files == self.list.ahead_of {
            return;
        }
        let ahead = self.list.ahead.get_or_insert_with(render::Decoded::live);
        render::to_studio(p, &render::clips(p, What::Song), 0, ahead);
        self.list.ahead_of = files;
    }

    /// The sounds made ready so far, for the studio as it starts.
    pub(super) fn sounds_ahead(&mut self) -> render::Decoded {
        self.list.ahead.take().unwrap_or_else(render::Decoded::live)
    }

    /// Splits the chosen song into its stems off this thread: those it has beside it, else made here.
    pub(super) fn split_stems(&mut self, s: &mut State) {
        let Some(c) = self.clip.and_then(|i| self.project.clips.get(i)).cloned() else { return };
        let Kind::Audio(path) = &c.kind else { return };
        if self.list.stems.is_some() {
            return say(s, "One song at a time: the stems of the last are on their way".into());
        }
        let (path, name) = (path.clone(), self.clip_name(self.clip.unwrap_or(0)));
        let slot = Arc::new(Mutex::new(None));
        let (out, title) = (slot.clone(), name.clone());
        let made = std::thread::Builder::new().name("create-stems".into()).spawn(move || {
            let got = sound::split(&path, &title);
            if let Ok(mut o) = out.lock() {
                *o = Some(got);
            }
        });
        if made.is_ok() {
            say(s, format!("Splitting {name} into its stems..."));
            self.list.stems = Some((name, slot, c, self.arrangement_open()));
        }
    }

    /// Takes finished stems: each on a track of its own under the song's, which heads them as a group.
    pub(super) fn stems_tick(&mut self, s: &mut State) {
        // Not under a finger, which holds the clips by their places.
        if self.list.hold.is_some() {
            return;
        }
        let Some((_, slot, ..)) = &self.list.stems else { return };
        let Some(got) = slot.lock().ok().and_then(|mut g| g.take()) else { return };
        let Some((name, _, song, arrangement)) = self.list.stems.take() else { return };
        let stems = match got {
            Ok(v) if !v.is_empty() => v,
            Ok(_) => return say(s, format!("No stems came out of {name}")),
            Err(e) => return say(s, e),
        };
        // The clip itself, or as it stands now, wherever it was moved meanwhile.
        let same = |c: &Clip| c.kind == song.kind && c.offset == song.offset && c.len == song.len;
        let is = |c: &Clip| *c == song;
        let home = self.home_of(&arrangement, is).filter(|&n| self.clips_in(n).iter().any(is));
        let Some(arrangement) = home.or_else(|| self.home_of(&arrangement, same)) else {
            return say(s, format!("{name} is not on the song any more"));
        };
        let there = self.clips_in(arrangement);
        let Some(i) = there.iter().position(is).or_else(|| there.iter().position(same)) else {
            return say(s, format!("{name} is not on the song any more"));
        };
        self.edit();
        self.in_arrangement(arrangement, |c| c.lay_stems(&name, i, &stems));
        say(s, format!("{name}: {} stems, a track each", stems.len()));
    }

    /// Puts `stems` in place of clip `i`, the song `name` they were made from.
    fn lay_stems(&mut self, name: &str, i: usize, stems: &[(String, PathBuf)]) {
        let mut song = self.project.clips.remove(i);
        if song.fit && song.tempo == 0.0 {
            // Heard alone each stem would tell a tempo of its own; they all keep the song's.
            let Kind::Audio(path) = &song.kind else { return };
            song.tempo = self.own_tempo(path).unwrap_or(0.0);
        }
        let top = song.track;
        let head = self.project.track(top);
        for (k, (stem, path)) in stems.iter().enumerate() {
            let part = stem.strip_prefix(name).map_or(stem.as_str(), |x| x.trim_start_matches([' ', '-'])).to_owned();
            // Drums have no key to move to another.
            let pitch = if part.eq_ignore_ascii_case("drums") { 0.0 } else { song.pitch };
            let track = top + 1 + k;
            insert_track(
                &mut self.project,
                track,
                Track { name: part, under: true, strip: head.strip, ..Track::default() },
            );
            let kind = Kind::Audio(path.clone());
            self.project.clips.push(Clip { track, kind, pitch, takes: Vec::new(), ..song.clone() });
        }
        let t = self.project.track_mut(top);
        if t.name.is_empty() {
            name.clone_into(&mut t.name);
        }
        let from = self.project.clips.len() - stems.len();
        self.choose((from..self.project.clips.len()).collect(), Some(from));
    }

    /// Gives those of clips `on` that are filled by their sound, as no tempo is heard in it, the tempo that comes to: cut,
    /// each part then plays what it did.
    pub(super) fn pin_fills(&mut self, on: &[usize]) {
        for &i in on {
            let c = &self.project.clips[i];
            let Kind::Audio(path) = &c.kind else { continue };
            if !c.fit || c.tempo > 0.0 {
                continue;
            }
            let steps = f64::from(c.offset_ticks() + c.len_ticks()) / f64::from(STEP);
            if let (Some(w), Some((None, _))) = (self.list.waves.peek(path), self.list.waves.heard(path)) {
                self.project.clips[i].tempo = (15.0 * steps / w.secs().max(0.01)) as f32;
            }
        }
    }

    /// Takes the chosen sounds' own tempo as `by` times what it was taken for: they play as many times slower or
    /// faster, over as many times the steps.
    pub(super) fn right_tempo(&mut self, s: &mut State, by: f32) {
        let mut said = None;
        for i in self.chosen_clips() {
            let c = &self.project.clips[i];
            let Kind::Audio(path) = c.kind.clone() else { continue };
            let own = if c.tempo > 0.0 { Some(c.tempo) } else { self.own_tempo(&path) };
            let Some(bpm) = own.map(|t| t * by).filter(|t| (20.0..=400.0).contains(t)) else { continue };
            if said.is_none() {
                self.edit();
            }
            let c = &mut self.project.clips[i];
            (c.fit, c.tempo) = (true, bpm);
            let scaled = |t: u32| (t as f32 * by).round() as u32;
            c.set_ticks(c.at_ticks(), scaled(c.len_ticks()).max(1), scaled(c.offset_ticks()));
            c.fades = (c.fades.0.min(c.len), c.fades.1.min(c.len.saturating_sub(c.fades.0)));
            said = Some(bpm);
        }
        say(s, said.map_or("Its tempo is not known yet".into(), |b| format!("Taken as {b:.0} BPM")));
    }

    /// Has `change` done to audio clip `i`, which goes on playing the same part of its sound: from the same place at
    /// another speed, and from that part's end when it is turned round.
    pub(super) fn same_part(&mut self, i: usize, change: impl Fn(&mut Clip)) {
        let Some(was) = self.project.clips.get(i).cloned() else { return };
        let mut now = was.clone();
        change(&mut now);
        if let Kind::Audio(path) = &was.kind
            && let Some(frames) = self.list.waves.get(path, now.fit).0.map(|w| w.frames() as f64)
            && let (Some(before), Some(after)) = (self.frames_a_tick(&was, path), self.frames_a_tick(&now, path))
        {
            let mut from = f64::from(was.offset_ticks()) * before;
            if was.reverse != now.reverse {
                // What is past the sound's end is silence: left out, or turned round it would be other sound.
                let heard = ((frames - from) / before).round().max(1.0) as u32;
                now.resize(was.len_ticks().min(heard));
                now.fades = (now.fades.0.min(now.len), now.fades.1.min(now.len.saturating_sub(now.fades.0)));
                from = frames - from - f64::from(now.len_ticks()) * before;
            }
            now.set_ticks(now.at_ticks(), now.len_ticks(), (from / after).round().max(0.0) as u32);
        }
        self.project.clips[i] = now;
    }

    /// The frames of its file `path` clip `c` plays a tick; None while the tempo it is fitted by is not known.
    fn frames_a_tick(&mut self, c: &Clip, path: &Path) -> Option<f64> {
        let bpm = self.list.waves.heard(path).and_then(|h| h.0);
        if c.fit && c.tempo <= 0.0 && bpm.is_none() {
            return None;
        }
        let w = self.list.waves.get(path, c.fit).0?;
        Some(playlist_wave::frames_per_step(&self.project, c, &w, bpm) / f64::from(STEP))
    }

    pub(super) fn own_tempo(&mut self, path: &Path) -> Option<f32> {
        let kept = meta_cache::get(path).map(|m| m.bpm).filter(|&b| b > 0.0);
        kept.or_else(|| self.list.waves.heard(path)?.0.map(|b| b as f32))
    }
}
