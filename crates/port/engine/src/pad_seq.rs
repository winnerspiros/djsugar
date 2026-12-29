//! The pad studio's sequencer `[PadSeq]`: 16 pads (`[Sampler17]`-`[Sampler32]`), lanes of `padK_length` 16ths (1-64);
//! `padK_steps` masks the first 16, `padK_cellN` holds a step's velocity, pitch and lateness ([`cell`]). Clocked as
//! [`crate::groove::Clock`]: `play`, `stop_at_bar`, `swing`, `position`, `padK_tap` (recorded), `padK_mute`, `clear`.

use djsugar_control::{Behavior, ControlHandle, ControlRegistry};

use crate::controls::Edge;
use crate::groove::{Clock, STEPS, Source};

pub const PADS: usize = 16;
/// The sampler slot pad 0 plays; the decks' pads have the ones before it.
pub const FIRST_SLOT: usize = 16;
pub const GROUP: &str = "[PadSeq]";
/// The longest lane: four bars of 16ths.
pub const MAX_LEN: usize = 64;
/// The most steps one buffer may start (every pad on every step of a long buffer).
const MAX_HITS: usize = PADS * 8;
/// Lateness is counted in 256ths of a 16th, up to half of one.
const LATE_UNITS: f64 = 256.0;
pub const MAX_LATE: u8 = 127;
/// Velocity of a step set only in the mask.
const MASK_VELOCITY: u8 = 100;

/// One step as a control value: velocity 1-127 (0 is no hit), pitch -24..=24 semitones, lateness 0-127.
pub fn cell(velocity: u8, pitch: i8, late: u8) -> f64 {
    let v = f64::from(velocity.min(127));
    let p = f64::from((pitch.clamp(-24, 24) + 24) as u8);
    v + 128.0 * p + 128.0 * 64.0 * f64::from(late.min(MAX_LATE))
}

/// A step read back: (velocity, pitch, late).
pub fn uncell(value: f64) -> (u8, i8, u8) {
    let n = value.max(0.0) as u32;
    ((n & 127) as u8, ((n >> 7 & 63) as i8 - 24).clamp(-24, 24), (n >> 13 & 127) as u8)
}

/// One hit the sampler starts: at `frame`, `pad`, gain 0-1 and speed for its pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub frame: usize,
    pub pad: usize,
    pub gain: f32,
    pub speed: f32,
}

/// One step of a lane as Flow writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub at: u8,
    pub velocity: u8,
    pub pitch: i8,
    pub late: u8,
}

/// What Flow (or any caller off the audio thread) asks of the pad studio; see [`apply`].
#[derive(Clone, Debug, PartialEq)]
pub enum PadCommand {
    /// Pad `pad` (0-15) gets a lane of `length` steps, replacing what it had.
    Lane {
        pad: usize,
        length: usize,
        steps: Vec<Step>,
    },
    /// Empties one pad's lane.
    Clear {
        pad: usize,
    },
    /// Starts on the next bar line of the beat it follows.
    Start,
    /// Stops at the next bar line; `now` stops at once.
    Stop {
        now: bool,
    },
    Swing(f64),
    Mute {
        pad: usize,
        on: bool,
    },
    /// The pad's slot volume, 0-1 (the mixer's lanes may ramp it instead).
    Volume {
        pad: usize,
        level: f64,
    },
}

/// Carries out `cmd` through the named controls. Not for the audio thread: it formats names.
pub fn apply(reg: &ControlRegistry, cmd: &PadCommand) {
    writes(cmd, |group, item, v| {
        if let Some(c) = reg.get(group, item) {
            c.set(v);
        }
    });
}

/// The (group, control, value) writes that carry out `cmd`, for callers that set controls by name.
pub fn writes(cmd: &PadCommand, mut put: impl FnMut(&str, &str, f64)) {
    match cmd {
        PadCommand::Lane { pad, length, steps } if *pad < PADS => {
            let k = pad + 1;
            put(GROUP, &format!("pad{k}_steps"), 0.0);
            put(GROUP, &format!("pad{k}_length"), (*length).clamp(1, MAX_LEN) as f64);
            let mut cells = [0.0; MAX_LEN];
            for s in steps.iter().filter(|s| usize::from(s.at) < MAX_LEN) {
                cells[usize::from(s.at)] = cell(s.velocity, s.pitch, s.late);
            }
            for (n, v) in cells.iter().enumerate() {
                put(GROUP, &format!("pad{k}_cell{}", n + 1), *v);
            }
        }
        PadCommand::Clear { pad } if *pad < PADS => {
            writes(&PadCommand::Lane { pad: *pad, length: STEPS, steps: Vec::new() }, put);
        }
        PadCommand::Start => put(GROUP, "play", 1.0),
        PadCommand::Stop { now: true } => put(GROUP, "play", 0.0),
        PadCommand::Stop { now: false } => put(GROUP, "stop_at_bar", 1.0),
        PadCommand::Swing(v) => put(GROUP, "swing", v.clamp(0.0, 0.75)),
        PadCommand::Mute { pad, on } if *pad < PADS => {
            put(GROUP, &format!("pad{}_mute", pad + 1), f64::from(u8::from(*on)));
        }
        PadCommand::Volume { pad, level } if *pad < PADS => {
            put(&crate::sampler::sampler_group(FIRST_SLOT + pad), "volume", level.clamp(0.0, 1.0));
        }
        _ => {}
    }
}

struct Pad {
    steps: ControlHandle,
    length: ControlHandle,
    cells: Vec<ControlHandle>,
    mute: ControlHandle,
    tap: ControlHandle,
    tap_edge: Edge,
    /// A step just recorded, not to be played again until the count has passed it.
    skip: Option<usize>,
}

pub(crate) struct PadSeq {
    pads: Vec<Pad>,
    play: ControlHandle,
    record: ControlHandle,
    bpm: ControlHandle,
    swing: ControlHandle,
    position: ControlHandle,
    clear: ControlHandle,
    clear_edge: Edge,
    stop_bar: ControlHandle,
    /// The beat at which an armed stop takes effect.
    end_at: Option<f64>,
    clock: Clock,
    /// This buffer's hits, in order of frame; never grown past what it was made with.
    hits: Vec<Hit>,
    /// Late hits that fall past this buffer, frames counted from its start.
    later: Vec<Hit>,
    frames: usize,
    /// The pads tapped this buffer, played at its first frame.
    taps: u16,
}

impl PadSeq {
    pub(crate) fn new(reg: &ControlRegistry) -> Self {
        let g = GROUP;
        let pads = (1..=PADS)
            .map(|k| Pad {
                steps: reg.create(g, &format!("pad{k}_steps"), 0.0, 0.0, 65_535.0, Behavior::Free),
                length: reg.create(g, &format!("pad{k}_length"), STEPS as f64, 1.0, MAX_LEN as f64, Behavior::Free),
                cells: (1..=MAX_LEN)
                    .map(|n| {
                        reg.create(g, &format!("pad{k}_cell{n}"), 0.0, 0.0, cell(127, 24, MAX_LATE), Behavior::Free)
                    })
                    .collect(),
                mute: reg.toggle(g, &format!("pad{k}_mute")),
                tap: reg.push(g, &format!("pad{k}_tap")),
                tap_edge: Edge::default(),
                skip: None,
            })
            .collect();
        Self {
            pads,
            play: reg.toggle(g, "play"),
            record: reg.toggle(g, "record"),
            bpm: reg.create(g, "bpm", crate::groove::DEFAULT_BPM, 40.0, 240.0, Behavior::Free),
            swing: reg.create(g, "swing", 0.0, 0.0, 0.75, Behavior::Linear),
            position: reg.create(g, "position", -1.0, -1.0, (MAX_LEN - 1) as f64, Behavior::Indicator),
            clear: reg.push(g, "clear"),
            clear_edge: Edge::default(),
            stop_bar: reg.push(g, "stop_at_bar"),
            end_at: None,
            clock: Clock::default(),
            hits: Vec::with_capacity(MAX_HITS),
            later: Vec::with_capacity(MAX_HITS),
            frames: 0,
            taps: 0,
        }
    }

    /// Its own tempo, for picking where the beat comes from.
    pub(crate) fn bpm(&self) -> f64 {
        self.bpm.get()
    }

    /// Works out the buffer of `frames` at `rate`: the pads to start and on which frame, read back with [`Self::hits`].
    pub(crate) fn plan(&mut self, frames: usize, rate: f64, source: Source) {
        self.hits.clear();
        let gone = self.frames;
        self.frames = frames;
        let mut i = 0;
        while i < self.later.len() {
            let h = &mut self.later[i];
            h.frame = h.frame.saturating_sub(gone);
            if h.frame < frames {
                self.hits.push(*h);
                self.later.swap_remove(i);
            } else {
                i += 1;
            }
        }
        self.taps = 0;
        if self.clear_edge.pressed(&self.clear) {
            for p in &self.pads {
                p.steps.set(0.0);
                for c in &p.cells {
                    c.set(0.0);
                }
            }
        }
        let on = self.play.get_bool();
        if on && !self.clock.running {
            self.clock.start(source);
            self.end_at = None;
        } else if !on && self.clock.running {
            self.halt();
        }
        let stop = self.stop_bar.get_bool();
        if stop {
            // Taken here, so the next ask is seen too.
            self.stop_bar.set(0.0);
        }
        if stop && self.clock.running {
            self.end_at = Some((self.clock.beat / 4.0).floor() * 4.0 + 4.0);
        }
        let running = self.clock.running;
        let span = running.then(|| self.clock.advance(frames, rate, source));
        let recording = running && self.record.get_bool();
        for (k, p) in self.pads.iter_mut().enumerate() {
            if !p.tap_edge.pressed(&p.tap) {
                continue;
            }
            self.taps |= 1 << k;
            if let (true, Some(span)) = (recording, span) {
                let step = (span.beat * 4.0).round().rem_euclid(STEPS as f64) as usize;
                p.steps.set(f64::from(p.steps.get() as u16 | 1 << step));
                // When the nearest step is still to come, the tap was it.
                if span.beat * 4.0 < (span.beat * 4.0).round() {
                    p.skip = Some(step);
                }
            }
        }
        let Some(span) = span else { return };
        let swing = self.swing.get();
        let sixteenth = 0.25 / span.per_frame.max(1e-12);
        let (pads, hits, later) = (&mut self.pads, &mut self.hits, &mut self.later);
        let mut last = None;
        let (start, end_at) = (&self.clock, self.end_at);
        span.steps(frames, swing, |frame, step, beat| {
            if !start.plays(beat) || end_at.is_some_and(|e| beat >= e - 1e-9) {
                return;
            }
            let abs = (beat * 4.0 + 1e-6).floor() as i64;
            last = Some(abs);
            for (k, p) in pads.iter_mut().enumerate() {
                if p.skip.take_if(|s| *s == step).is_some() || p.mute.get_bool() {
                    continue;
                }
                let len = (p.length.get() as i64).clamp(1, MAX_LEN as i64);
                let at = abs.rem_euclid(len) as usize;
                let (mut v, pitch, late) = uncell(p.cells[at].get());
                if v == 0 && at < STEPS && (p.steps.get() as u32) >> at & 1 == 1 {
                    v = MASK_VELOCITY;
                }
                if v == 0 || hits.len() + later.len() >= MAX_HITS {
                    continue;
                }
                let delay = (f64::from(late) / LATE_UNITS * sixteenth).round() as usize;
                let speed = 2f32.powf(f32::from(pitch) / 12.0);
                let hit = Hit { frame: frame + delay, pad: k, gain: f32::from(v) / 127.0, speed };
                if hit.frame < frames {
                    hits.push(hit);
                } else {
                    later.push(hit);
                }
            }
        });
        hits.sort_unstable_by_key(|h| h.frame);
        if let Some(abs) = last {
            let longest = self.pads.iter().map(|p| (p.length.get() as i64).clamp(1, MAX_LEN as i64)).max().unwrap_or(1);
            self.position.set(abs.rem_euclid(longest) as f64);
        }
        if self.end_at.is_some_and(|e| self.clock.beat >= e - 1e-9) {
            self.play.set(0.0);
            self.halt();
        }
    }

    fn halt(&mut self) {
        self.clock.stop();
        self.later.clear();
        self.end_at = None;
        self.position.set(-1.0);
    }

    /// The pads tapped this buffer, as a bit each.
    pub(crate) fn taps(&self) -> u16 {
        self.taps
    }

    /// This buffer's steps, in order of frame.
    pub(crate) fn hits(&self) -> &[Hit] {
        &self.hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn own(bpm: f64) -> Source {
        Source { bpm, beat: None }
    }

    #[test]
    fn steps_fall_on_their_sixteenths_at_its_own_tempo() {
        let reg = ControlRegistry::new();
        let mut s = PadSeq::new(&reg);
        // Pad 1 on every beat, pad 2 on the off-beat 16th after the first.
        reg.get(GROUP, "pad1_steps").unwrap().set(f64::from(0b0001_0001_0001_0001u16));
        reg.get(GROUP, "pad2_steps").unwrap().set(2.0);
        reg.get(GROUP, "play").unwrap().set(1.0);
        // 120 BPM: a 16th is 6000 frames. Two seconds is a bar.
        let mut heard = Vec::new();
        for b in 0..(2 * 48_000 / 512) {
            s.plan(512, RATE, own(120.0));
            heard.extend(s.hits().iter().map(|h| (b * 512 + h.frame, h.pad)));
        }
        assert_eq!(heard, vec![(0, 0), (6000, 1), (24_000, 0), (48_000, 0), (72_000, 0)]);
        assert_eq!(reg.get(GROUP, "position").unwrap().get(), 15.0);
        reg.get(GROUP, "play").unwrap().set(0.0);
        s.plan(512, RATE, own(120.0));
        assert!(s.hits().is_empty());
        assert_eq!(reg.get(GROUP, "position").unwrap().get(), -1.0);
    }

    #[test]
    fn a_tap_while_recording_lands_on_the_nearest_step_and_plays_once() {
        let reg = ControlRegistry::new();
        let mut s = PadSeq::new(&reg);
        reg.get(GROUP, "play").unwrap().set(1.0);
        reg.get(GROUP, "record").unwrap().set(1.0);
        // To just before step 3 (beat 0.5 is frame 12000).
        let mut f = 0;
        while f + 512 < 11_800 {
            s.plan(512, RATE, own(120.0));
            f += 512;
        }
        let tap = reg.get(GROUP, "pad3_tap").unwrap();
        tap.set(1.0);
        s.plan(512, RATE, own(120.0));
        tap.set(0.0);
        assert_eq!(s.taps(), 0b100);
        assert_eq!(reg.get(GROUP, "pad3_steps").unwrap().get(), 4.0);
        // Step 3 doesn't play it again this bar.
        assert!(s.hits().is_empty());
        let mut later = Vec::new();
        // A bar is two seconds.
        for _ in 0..(96_000 / 512 + 2) {
            s.plan(512, RATE, own(120.0));
            later.extend_from_slice(s.hits());
        }
        assert_eq!(later.len(), 1, "next bar plays it: {later:?}");
        // Without record, a tap only plays.
        reg.get(GROUP, "record").unwrap().set(0.0);
        reg.get(GROUP, "pad5_tap").unwrap().set(1.0);
        s.plan(512, RATE, own(120.0));
        assert_eq!(s.taps(), 0b1_0000);
        assert_eq!(reg.get(GROUP, "pad5_steps").unwrap().get(), 0.0);
        reg.get(GROUP, "clear").unwrap().set(1.0);
        s.plan(512, RATE, own(120.0));
        assert_eq!(reg.get(GROUP, "pad3_steps").unwrap().get(), 0.0);
    }

    #[test]
    fn cells_carry_velocity_pitch_and_lateness() {
        assert_eq!(uncell(cell(90, -7, 40)), (90, -7, 40));
        assert_eq!(uncell(cell(127, 24, MAX_LATE)), (127, 24, MAX_LATE));
        assert_eq!(uncell(0.0).0, 0);
    }

    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
    #[test]
    fn a_long_lane_plays_pitched_late_steps_and_stops_on_the_bar() {
        let reg = ControlRegistry::new();
        let mut s = PadSeq::new(&reg);
        let steps =
            vec![Step { at: 0, velocity: 127, pitch: 12, late: 0 }, Step { at: 20, velocity: 64, pitch: 0, late: 64 }];
        apply(&reg, &PadCommand::Lane { pad: 2, length: 24, steps });
        apply(&reg, &PadCommand::Start);
        let mut heard = Vec::new();
        // 120 BPM, two bars: steps 0 and 20 of the first pass, then 0 again at step 24 (frame 144000).
        for b in 0..(4 * 48_000 / 512) {
            s.plan(512, RATE, own(120.0));
            heard.extend(s.hits().iter().map(|h| (b * 512 + h.frame, h.pad, h.gain, h.speed)));
        }
        assert_eq!(heard.len(), 3, "{heard:?}");
        assert_eq!((heard[0].0, heard[0].1, heard[0].3), (0, 2, 2.0));
        // Step 20 is frame 120000, a quarter of a 16th (1500 frames) late.
        assert_eq!(heard[1].0, 121_500);
        assert!((heard[1].2 - 64.0 / 127.0).abs() < 1e-6);
        assert_eq!(heard[2].0, 144_000);
        apply(&reg, &PadCommand::Stop { now: false });
        let mut more = 0;
        for _ in 0..(4 * 48_000 / 512) {
            s.plan(512, RATE, own(120.0));
            more += s.hits().len();
        }
        assert_eq!(reg.get(GROUP, "play").unwrap().get(), 0.0);
        assert!(more <= 1, "stopped at the next bar line");
    }
}
