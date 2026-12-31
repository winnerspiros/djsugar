//! The beat of the song picked in the browser, listened for off the screen's thread and laid out as a pattern.

use super::browser::Pick;
use super::pads::{Slot, aside};
use super::*;
use crate::create::borrow::{self, Beat};

/// A song being listened to: its name, and its beats once heard or why it cannot be.
pub(super) type Hearing = (String, Slot<Result<Vec<Beat>, String>>);

/// Longer than this, in seconds, it is a song rather than a loop.
const SONG_SECS: f64 = 45.0;
/// Shorter than this, it is one hit rather than a loop.
const LOOP_SECS: f64 = 1.5;

impl Create {
    /// Listens to what is picked for its beat: a loop or a stem as it is, a song by its drums alone, split off here
    /// when it has no stems yet.
    pub(super) fn take_beat(&mut self, s: &mut State) {
        if self.browser.beat.is_some() {
            return;
        }
        let Some((name, path)) = self.picked.clone() else { return say(s, "Pick a song first".into()) };
        say(s, format!("Listening for the beat of {name}..."));
        let (stem, title) = (self.stems.iter().any(|x| x.1 == path), name.clone());
        let work = move || {
            let song = !stem && sugar_decode::seconds(&path).is_none_or(|t| t > SONG_SECS);
            let drums = if song { sound::split(&path, &title)?.into_iter().next().map(|d| d.1) } else { None };
            let t = sugar_decode::file(&drums.unwrap_or(path)).map_err(|e| e.to_string())?;
            Ok(borrow::hear(t.rate, &t.frames))
        };
        self.browser.beat = Some((name, aside("create-beat", work)));
    }

    /// The rack's way to it: the song picked last, or else the library to pick one from.
    pub(super) fn song_beat(&mut self, s: &mut State) {
        let long = |p: &PathBuf| sugar_decode::seconds(p).is_none_or(|t| t > LOOP_SECS);
        let song = matches!(self.browser.chosen, Some(Pick::Song(_) | Pick::File(_)))
            && self.picked.as_ref().is_some_and(|x| long(&x.1));
        if song || self.browser.beat.is_some() {
            return self.take_beat(s);
        }
        self.section = BROWSE;
        self.browse_tab(s, browser::SONGS);
        say(s, "Pick a song, then Take its beat".into());
    }

    /// Takes the beats once heard: a pattern of each, the song's main one opened in the rack. A project with nothing in
    /// it yet takes the song's tempo too.
    pub(super) fn beat_tick(&mut self, s: &mut State) {
        let Some((_, slot)) = &self.browser.beat else { return };
        let Some(got) = slot.lock().ok().and_then(|mut g| g.take()) else { return };
        let Some((name, _)) = self.browser.beat.take() else { return };
        let beats = match got {
            Ok(b) => b,
            Err(e) => return say(s, e),
        };
        let Some(first) = beats.first() else { return say(s, format!("No beat stands out in {name}")) };
        self.edit();
        let p = &mut self.project;
        let audio = p.clips.iter().any(|c| matches!(c.kind, Kind::Audio(_)));
        let blank =
            !audio && p.tempo.is_empty() && (0..p.channels.len()).all(|c| p.patterns.iter().all(|x| x.is_empty(c)));
        if blank {
            p.bpm = first.bpm;
        }
        self.pattern = first.put(p, &format!("Beat of {name}"));
        for (n, other) in beats.iter().enumerate().skip(1) {
            other.put(p, &format!("Beat of {name}, {}", n + 1));
        }
        let song = p.bpm;
        (self.section, self.song) = (RACK, false);
        let own = if (first.bpm - song).abs() > 1.0 {
            format!(", played there at {:.0} BPM", first.bpm)
        } else {
            String::new()
        };
        let what = match beats.len() {
            1 => format!("The beat of {name} is a pattern"),
            n => format!("The {n} beats of {name} are patterns, its main one open"),
        };
        say(s, format!("{what}{own}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::render::{RATE, render};

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn the_picked_songs_beat_becomes_a_pattern_and_an_empty_project_takes_its_tempo() {
        let mut song = Project { bpm: 100.0, ..Project::default() };
        song.clips = vec![Clip::new(0, 0, 16 * 12, Kind::Pattern(0))];
        let path = std::env::temp_dir().join(format!("create-beat-{}.wav", std::process::id()));
        std::fs::write(&path, crate::sounds::wav(2, RATE, &render(&song, What::Song, RATE))).unwrap();
        let mut s = State::new(None, |_| None, None, 48_000);
        s.create.project = crate::create::template(0);
        s.create.project.patterns.iter_mut().for_each(|p| p.steps.iter_mut().for_each(|r| r.fill(0)));
        // From the rack with nothing picked, the library opens to pick from.
        s.with_create(|c, s| c.song_beat(s));
        assert!(s.create.browser.beat.is_none() && s.create.section == BROWSE);
        s.create.picked = Some(("Four".into(), path.clone()));
        s.with_create(|c, s| c.take_beat(s));
        for _ in 0..600 {
            s.with_create(|c, s| c.beat_tick(s));
            if s.create.browser.beat.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let c = &s.create;
        let pat = &c.project.patterns[c.pattern];
        let on = |i: usize| (0..pat.steps[i].len()).filter(|&k| pat.steps[i][k] > 0).collect::<Vec<_>>();
        assert_eq!((pat.name.as_str(), c.section, on(0)), ("Beat of Four", RACK, vec![0, 4, 8, 12]));
        assert!((c.project.bpm - 100.0).abs() < 1.0, "{}", c.project.bpm);
        let _ = std::fs::remove_file(path);
    }
}
