//! What keeps time with DJ Sugar over MIDI: the outputs that get its clock, each moved earlier or later for gear
//! that sounds late or early, time code beside it, and the input whose clock is followed. Kept as lines of text.

use std::path::PathBuf;

use djsugar_engine::midi_clock::{MAX_OFFSET_MS, OutputConfig};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sync {
    pub outs: Vec<OutputConfig>,
    /// The input whose clock leads, decks and Create alike.
    pub follow: Option<String>,
    pub timecode: bool,
    /// The clock runs on while nothing plays, for gear that drifts when it stops.
    pub keeps_on: bool,
    /// Machine commands (MMC) go out with the clock, for recorders that know no clock.
    pub mmc: bool,
    /// Which transport buttons of the gear work Create's.
    pub buttons: Buttons,
}

/// What of the gear's own transport is listened to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Buttons {
    None,
    /// Machine commands, which nothing sends by itself.
    #[default]
    Mmc,
    /// A drum machine's Start and Stop too.
    All,
}

fn file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("midi-sync.tsv"))
}

impl Sync {
    pub fn parse(text: &str) -> Sync {
        let mut s = Sync::default();
        for l in text.lines() {
            match l.split('\t').collect::<Vec<_>>()[..] {
                ["out", offset, port] => {
                    let offset_ms = offset.parse::<f64>().unwrap_or(0.0).clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS);
                    s.outs.push(OutputConfig { port: port.to_owned(), offset_ms });
                }
                ["follow", port] => s.follow = Some(port.to_owned()),
                ["timecode"] => s.timecode = true,
                ["keeps on"] => s.keeps_on = true,
                ["mmc"] => s.mmc = true,
                ["buttons", "none"] => s.buttons = Buttons::None,
                ["buttons", "all"] => s.buttons = Buttons::All,
                _ => {}
            }
        }
        s
    }

    pub fn text(&self) -> String {
        let mut t: String = self.outs.iter().map(|o| format!("out\t{}\t{}\n", o.offset_ms, o.port)).collect();
        if let Some(p) = &self.follow {
            t += &format!("follow\t{p}\n");
        }
        let lines = [
            (self.timecode, "timecode\n"),
            (self.keeps_on, "keeps on\n"),
            (self.mmc, "mmc\n"),
            (self.buttons == Buttons::None, "buttons\tnone\n"),
            (self.buttons == Buttons::All, "buttons\tall\n"),
        ];
        for (on, line) in lines {
            t += if on { line } else { "" };
        }
        t
    }

    pub fn load() -> Sync {
        Sync::parse(&file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
    }

    pub fn save(&self) {
        if let Some(f) = file().filter(|_| !cfg!(test)) {
            let _ = std::fs::write(f, self.text());
        }
    }

    /// Sends the clock to `port`, or no more.
    pub fn toggle(&mut self, port: &str) {
        match self.outs.iter().position(|o| o.port == port) {
            Some(i) => {
                self.outs.remove(i);
            }
            None => self.outs.push(OutputConfig { port: port.to_owned(), offset_ms: 0.0 }),
        }
    }

    /// Moves `port`'s clock `by` milliseconds.
    pub fn nudge(&mut self, port: &str, by: f64) {
        if let Some(o) = self.outs.iter_mut().find(|o| o.port == port) {
            o.offset_ms = (o.offset_ms + by).clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_keeps_time_is_kept_as_it_was() {
        let mut s = Sync {
            follow: Some("Drum box".into()),
            timecode: true,
            mmc: true,
            buttons: Buttons::All,
            ..Sync::default()
        };
        s.toggle("Synth A");
        s.toggle("Synth\u{a0}B");
        s.nudge("Synth A", -12.0);
        s.nudge("Synth\u{a0}B", 900.0);
        assert_eq!(s.outs[1].offset_ms, MAX_OFFSET_MS);
        assert_eq!(Sync::parse(&(s.text() + "junk\nout\tx\n")), s);
        s.toggle("Synth A");
        assert_eq!(s.outs.len(), 1);
    }
}
