//! Control surfaces driving Create: Mackie Control and HUI faders, mutes, solos, transport and jog, with the
//! channel names on the scribble strips; pad grids launching clips on their upper rows and stepping in below.

use std::collections::HashMap;

use djsugar_controllers::surface::{Hui, HuiEvent, Layout, Mackie, Profile};

use super::Project;

/// Strips a surface shows at once; banks move by this many channels.
pub const STRIPS: usize = 8;
/// Grid rows given to launching clips, from the top; the rest step in the open pattern.
const CLIP_ROWS: u8 = 6;
/// Mackie buttons: the first of each row of eight, then single ones.
const REC_ARM: u8 = 0x00;
const SOLO: u8 = 0x08;
const MUTE: u8 = 0x10;
const BANK_LEFT: u8 = 0x2E;
const BANK_RIGHT: u8 = 0x2F;
const STOP: u8 = 0x5D;
const PLAY: u8 = 0x5E;
const RECORD: u8 = 0x5F;
/// HUI's transport zone and its switches.
const HUI_TRANSPORT: u8 = 0x0E;

/// What a surface asks of Create, channels already counted from the bank shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Volume(usize, f32),
    Mute(usize),
    Solo(usize),
    Play,
    Stop,
    Record,
    /// Steps the song's start moves.
    Jog(i8),
    /// The track's n-th clip launched or stopped.
    Launch(usize, usize),
    /// A step of the open pattern's channel turned on or off.
    Step(usize),
    /// Bytes to answer the surface with at once.
    Reply(Vec<u8>),
}

/// What Create shows on a surface, for [`Surfaces::show`].
pub struct Shown<'a> {
    pub project: &'a Project,
    pub pattern: usize,
    pub channel: usize,
    pub playing: bool,
    pub recording: bool,
    /// The open pattern's step playing.
    pub step: Option<usize>,
}

/// The surfaces' banks and what each was last sent, so only changes go out.
#[derive(Debug, Default)]
pub struct Surfaces {
    bank: usize,
    hui: HashMap<String, Hui>,
    sent: HashMap<String, HashMap<u32, Vec<u8>>>,
}

impl Surfaces {
    /// What one message from `port` asks for.
    pub fn read(&mut self, port: &str, profile: Profile, m: [u8; 3]) -> Vec<Act> {
        let bank = self.bank;
        match profile {
            Profile::Mackie => match Mackie::read(&m) {
                Some(Mackie::Fader { strip, value }) if usize::from(strip) < STRIPS => {
                    // The fader is where the hand put it: no echo to fight it.
                    self.mark(port, 0xE0 | u32::from(strip), Mackie::fader(strip, value).to_vec());
                    vec![Act::Volume(bank + usize::from(strip), value)]
                }
                Some(Mackie::Jog { step }) => vec![Act::Jog(step)],
                Some(Mackie::Button { id, down: true }) => match id {
                    REC_ARM..SOLO => vec![Act::Record],
                    SOLO..MUTE => vec![Act::Solo(bank + usize::from(id - SOLO))],
                    MUTE..0x18 => vec![Act::Mute(bank + usize::from(id - MUTE))],
                    BANK_LEFT => self.bank(-1),
                    BANK_RIGHT => self.bank(1),
                    STOP => vec![Act::Stop],
                    PLAY => vec![Act::Play],
                    RECORD => vec![Act::Record],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            },
            Profile::Hui => match self.hui.entry(port.to_string()).or_default().read(&m) {
                Some(HuiEvent::Ping) => vec![Act::Reply(Hui::PONG.to_vec())],
                Some(HuiEvent::Fader { strip, value }) => {
                    self.mark(port, 0xE0 | u32::from(strip), Hui::fader(strip, value).concat());
                    vec![Act::Volume(bank + usize::from(strip), value)]
                }
                Some(HuiEvent::Knob { step, .. }) => vec![Act::Jog(step)],
                Some(HuiEvent::Switch { zone, port: sw, down: true }) => match (zone, sw) {
                    (0..8, 2) => vec![Act::Mute(bank + usize::from(zone))],
                    (0..8, 3) => vec![Act::Solo(bank + usize::from(zone))],
                    (HUI_TRANSPORT, 3) => vec![Act::Stop],
                    (HUI_TRANSPORT, 4) => vec![Act::Play],
                    (HUI_TRANSPORT, 5) => vec![Act::Record],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            },
            Profile::Grid(layout) => match m {
                [s, note, v] if s & 0xF0 == 0x90 && v > 0 => match layout.pad(note) {
                    Some((row, col)) if row >= 8 - CLIP_ROWS => {
                        vec![Act::Launch(bank + usize::from(col), usize::from(7 - row))]
                    }
                    Some((row, col)) => vec![Act::Step(usize::from((1 - row) * 8 + col))],
                    None => Vec::new(),
                },
                _ => Vec::new(),
            },
            Profile::Keys => Vec::new(),
        }
    }

    fn bank(&mut self, by: isize) -> Vec<Act> {
        self.bank = self.bank.saturating_add_signed(by * STRIPS as isize);
        Vec::new()
    }

    /// Counts `bytes` as what `port` shows under `key`; true when that is news.
    fn mark(&mut self, port: &str, key: u32, bytes: Vec<u8>) -> bool {
        let shown = self.sent.entry(port.to_string()).or_default();
        if shown.get(&key) == Some(&bytes) {
            return false;
        }
        shown.insert(key, bytes);
        true
    }

    /// What `port` needs sent to show Create as it is now; nothing it already shows.
    pub fn show(&mut self, port: &str, profile: Profile, now: &Shown) -> Vec<Vec<u8>> {
        let mut all: Vec<(u32, Vec<u8>)> = Vec::new();
        let p = now.project;
        let channels = (self.bank..self.bank + STRIPS).map(|c| (c - self.bank, p.channels.get(c)));
        match profile {
            Profile::Mackie | Profile::Hui => {
                let mackie = profile == Profile::Mackie;
                for (s, c) in channels {
                    let (vol, mute, solo, name) =
                        c.map_or((0.0, false, false, ""), |c| (c.volume, c.mute, c.solo, c.name.as_str()));
                    let s8 = s as u8;
                    if mackie {
                        all.push((0xE0 | u32::from(s8), Mackie::fader(s8, vol).to_vec()));
                        all.push((u32::from(MUTE + s8), Mackie::light(MUTE + s8, mute, false).to_vec()));
                        all.push((u32::from(SOLO + s8), Mackie::light(SOLO + s8, solo, false).to_vec()));
                        let cell: String = format!("{name:<7}").chars().take(7).collect();
                        all.push((0x1000 + u32::from(s8), Mackie::display(s8 * 7, &cell, false)));
                    } else {
                        all.push((0xE0 | u32::from(s8), Hui::fader(s8, vol).concat()));
                        all.push((0x100 + u32::from(s8) * 8 + 2, Hui::light(s8, 2, mute).concat()));
                        all.push((0x100 + u32::from(s8) * 8 + 3, Hui::light(s8, 3, solo).concat()));
                    }
                }
                let transport = [(STOP, 3, !now.playing), (PLAY, 4, now.playing), (RECORD, 5, now.recording)];
                for (id, sw, on) in transport {
                    if mackie {
                        all.push((u32::from(id), Mackie::light(id, on, false).to_vec()));
                    } else {
                        all.push((0x200 + sw, Hui::light(HUI_TRANSPORT, sw as u8, on).concat()));
                    }
                }
            }
            Profile::Grid(layout) => {
                let (step_on, head, clip, launched) = match layout {
                    Layout::Tens => (5, 13, 45, 21),
                    Layout::Eights => (3, 5, 5, 1),
                };
                for col in 0..8u8 {
                    let track = self.bank + usize::from(col);
                    let clips: Vec<_> = p.clips.iter().filter(|c| c.track == track).collect();
                    for n in 0..CLIP_ROWS {
                        let colour = clips.get(usize::from(n)).map_or(0, |c| if c.launched { launched } else { clip });
                        let row = 7 - n;
                        all.push((u32::from(row) * 8 + u32::from(col), layout.light(row, col, colour).to_vec()));
                    }
                }
                let steps = p.patterns.get(now.pattern).and_then(|pat| pat.steps.get(now.channel));
                for k in 0..16usize {
                    let (row, col) = (1 - (k / 8) as u8, (k % 8) as u8);
                    let on = steps.and_then(|s| s.get(k)).is_some_and(|v| *v > 0);
                    let colour = if now.step == Some(k) {
                        head
                    } else if on {
                        step_on
                    } else {
                        0
                    };
                    all.push((u32::from(row) * 8 + u32::from(col), layout.light(row, col, colour).to_vec()));
                }
            }
            Profile::Keys => {}
        }
        all.into_iter().filter(|(k, b)| self.mark(port, *k, b.clone())).map(|(_, b)| b).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(p: &Project) -> Shown<'_> {
        Shown { project: p, pattern: 0, channel: 0, playing: false, recording: false, step: None }
    }

    #[test]
    fn a_mackie_surface_moves_the_mixer_and_transport_and_names_the_channels() {
        let mut s = Surfaces::default();
        let mut p = Project::default();
        let [lo, hi] = [Mackie::fader(2, 0.5)[1], Mackie::fader(2, 0.5)[2]];
        let acts = s.read("X-Touch", Profile::Mackie, [0xE2, lo, hi]);
        assert!(matches!(acts[..], [Act::Volume(2, v)] if (v - 0.5).abs() < 1e-3), "{acts:?}");
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, MUTE + 1, 0x7F]), [Act::Mute(1)]);
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, PLAY, 0x7F]), [Act::Play]);
        let out = s.show("X-Touch", Profile::Mackie, &shown(&p));
        let name = Mackie::display(0, &format!("{:<7}", p.channels[0].name), false);
        assert!(out.contains(&name), "the first strip is named");
        assert!(s.show("X-Touch", Profile::Mackie, &shown(&p)).is_empty(), "nothing new, nothing sent");
        p.channels[0].mute = true;
        assert_eq!(s.show("X-Touch", Profile::Mackie, &shown(&p)), [Mackie::light(MUTE, true, false).to_vec()]);
        s.read("X-Touch", Profile::Mackie, [0x90, BANK_RIGHT, 0x7F]);
        assert_eq!(s.read("X-Touch", Profile::Mackie, [0x90, SOLO, 0x7F]), [Act::Solo(STRIPS)]);
    }

    #[test]
    fn hui_answers_its_ping_and_reads_its_zones() {
        let mut s = Surfaces::default();
        assert_eq!(s.read("HUI", Profile::Hui, [0x90, 0, 0]), [Act::Reply(Hui::PONG.to_vec())]);
        s.read("HUI", Profile::Hui, [0xB0, 0x0F, HUI_TRANSPORT]);
        assert_eq!(s.read("HUI", Profile::Hui, [0xB0, 0x2F, 0x44]), [Act::Play]);
    }

    #[test]
    fn a_grid_launches_clips_above_and_steps_in_below() {
        let mut s = Surfaces::default();
        let grid = Profile::Grid(Layout::Tens);
        assert_eq!(s.read("Launchpad", grid, Layout::Tens.light(7, 0, 1)), [Act::Launch(0, 0)]);
        assert_eq!(s.read("Launchpad", grid, Layout::Tens.light(0, 3, 1)), [Act::Step(11)]);
        let mut p = Project::default();
        p.patterns[0].steps[0][2] = 100;
        let out = s.show("Launchpad", grid, &shown(&p));
        assert!(out.contains(&Layout::Tens.light(1, 2, 5).to_vec()), "the step on is lit");
        assert!(out.contains(&Layout::Tens.light(7, 0, 45).to_vec()), "the first track's clip is shown");
    }
}
