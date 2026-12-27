//! Show files: presets, cue stacks, executors and submasters as versioned JSON, so a show saved
//! today opens in later builds and one from a later build is refused instead of half read.

use serde::{Deserialize, Serialize};

use crate::cues::playback::Playbacks;
use crate::programmer::preset::Presets;

/// The format this build writes.
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Show {
    pub version: u32,
    pub name: String,
    pub presets: Presets,
    pub playbacks: Playbacks,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Unreadable(String),
    /// Saved by a newer build, in this format version.
    Newer(u32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unreadable(e) => write!(f, "not a show file: {e}"),
            Error::Newer(v) => write!(f, "saved by a newer version (format {v})"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Deserialize)]
struct Header {
    version: u32,
}

impl Show {
    pub fn new(name: &str) -> Self {
        Self { version: VERSION, name: name.into(), presets: Presets::default(), playbacks: Playbacks::default() }
    }

    pub fn save(&self) -> String {
        let out = Show { version: VERSION, ..self.clone() };
        serde_json::to_string_pretty(&out).unwrap_or_default()
    }

    pub fn load(text: &str) -> Result<Show, Error> {
        let bad = |e: serde_json::Error| Error::Unreadable(e.to_string());
        let h: Header = serde_json::from_str(text).map_err(bad)?;
        if h.version > VERSION {
            return Err(Error::Newer(h.version));
        }
        serde_json::from_str(text).map_err(bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cues::playback::{Executor, Mode, Submaster};
    use crate::cues::{CueStack, Follow, Timing};
    use crate::programmer::phaser::{Effect, Shape};
    use crate::programmer::{Attribute, Family, Programmer, Value};

    fn sample() -> Show {
        let mut show = Show::new("Club");
        let mut p = Programmer::default();
        p.selection.order = vec![0, 3];
        p.set_color([1.0, 0.2, 0.0]);
        show.presets.record(1, "Amber", Some(Family::Color), &p);
        p.clear();
        p.selection.order = vec![0, 3];
        p.set(Attribute::Dimmer, Value::Level(1.0));
        show.presets.apply(1, &mut p);
        p.effects.push(Effect::new(Attribute::Pan, vec![0, 3], Shape::Step(3)));
        let mut stack = CueStack { name: "Intro".into(), ..CueStack::default() };
        let timing = Timing { fade: 1.5, delay: 0.25, families: [(Family::Position, (3.0, 0.0))].into() };
        let i = stack.record(1.0, &p, &show.presets, timing);
        stack.cues[i].follow = Some(Follow::Wait(4.0));
        stack.cues[i].timecode = Some(12.5);
        let mut x = Executor::new(stack);
        x.mode = Mode::Chase { beats: 0.5, crossfade: 0.25 };
        x.priority = 2;
        show.playbacks.executors.push(x);
        show.playbacks.submasters.push(Submaster { name: "Back".into(), fixtures: vec![3], level: 0.7 });
        show
    }

    #[test]
    fn a_show_round_trips_with_preset_references_intact() {
        let show = sample();
        let text = show.save();
        let back = Show::load(&text).unwrap();
        assert_eq!(back, show);
        let cue = &back.playbacks.executors[0].stack.cues[0];
        assert_eq!(cue.values[&3][&Attribute::Red], Value::Preset(1));
    }

    #[test]
    fn newer_and_broken_files_are_refused() {
        let text = sample().save().replacen("\"version\": 1", "\"version\": 9", 1);
        assert_eq!(Show::load(&text), Err(Error::Newer(9)));
        assert!(matches!(Show::load("{"), Err(Error::Unreadable(_))));
        assert!(Show::load("{\"version\": 1}").is_err());
    }
}
