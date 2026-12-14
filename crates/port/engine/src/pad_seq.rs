//! The pad studio's sequencer, `[PadSeq]`: sixteen pads, each a sampler slot of its own (`[Sampler17]` to
//! `[Sampler32]`, past the decks' pads), and a bar of sixteen steps for each. `padK_steps` (K 1-16) holds pad K's
//! steps as a 16-bit number (bit s on = step s+1 plays). `play` runs it; it keeps time as a Groove Box does (see
//! [`crate::groove::Clock`]): the leading deck while one plays, Link while it is on, else its own `bpm`, starting on
//! the leader's next downbeat. `swing` (0-0.75) puts every second step late. `position` is the step playing (0-15),
//! -1 stopped. `padK_tap` plays pad K now; with `record` on while running, the tap is also written into the step
//! nearest it, and that step doesn't play it again this time round. `padK_mute` silences a pad's steps, `clear`
//! empties every pad's steps.

use djsugar_control::{Behavior, ControlHandle, ControlRegistry};

use crate::controls::Edge;
use crate::groove::{Clock, Source, STEPS};

pub const PADS: usize = 16;
/// The sampler slot pad 0 plays; the decks' pads have the ones before it.
pub const FIRST_SLOT: usize = 16;
pub const GROUP: &str = "[PadSeq]";
/// The most steps one buffer may start (every pad on every step of a long buffer).
const MAX_HITS: usize = PADS * 8;

struct Pad {
    steps: ControlHandle,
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
    clock: Clock,
    /// This buffer's hits: (frame, pad), in order; never grown past what it was made with.
    hits: Vec<(usize, usize)>,
    /// The pads tapped this buffer, played at its first frame.
    taps: u16,
}

impl PadSeq {
    pub(crate) fn new(reg: &ControlRegistry) -> Self {
        let g = GROUP;
        let pads = (1..=PADS)
            .map(|k| Pad {
                steps: reg.create(g, &format!("pad{k}_steps"), 0.0, 0.0, 65_535.0, Behavior::Free),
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
            position: reg.create(g, "position", -1.0, -1.0, (STEPS - 1) as f64, Behavior::Indicator),
            clear: reg.push(g, "clear"),
            clear_edge: Edge::default(),
            clock: Clock::default(),
            hits: Vec::with_capacity(MAX_HITS),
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
        self.taps = 0;
        if self.clear_edge.pressed(&self.clear) {
            for p in &self.pads {
                p.steps.set(0.0);
            }
        }
        let on = self.play.get_bool();
        if on && !self.clock.running {
            self.clock.start(source);
        } else if !on && self.clock.running {
            self.clock.stop();
            self.position.set(-1.0);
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
        let (pads, hits) = (&mut self.pads, &mut self.hits);
        let mut last = None;
        let start = &self.clock;
        span.steps(frames, swing, |frame, step, beat| {
            if !start.plays(beat) {
                return;
            }
            last = Some(step);
            for (k, p) in pads.iter_mut().enumerate() {
                if p.skip.take_if(|s| *s == step).is_some() {
                    continue;
                }
                if p.mute.get_bool() || (p.steps.get() as u32) >> step & 1 == 0 || hits.len() == MAX_HITS {
                    continue;
                }
                hits.push((frame, k));
            }
        });
        if let Some(step) = last {
            self.position.set(step as f64);
        }
    }

    /// The pads tapped this buffer, as a bit each.
    pub(crate) fn taps(&self) -> u16 {
        self.taps
    }

    /// This buffer's steps: (frame, pad), in order of frame.
    pub(crate) fn hits(&self) -> &[(usize, usize)] {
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
            heard.extend(s.hits().iter().map(|&(f, p)| (b * 512 + f, p)));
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
}
