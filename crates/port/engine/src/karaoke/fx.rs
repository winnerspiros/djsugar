//! The singer's voice dressed for hearing back and for the takes: a room's reverb, an echo, and a light pull of
//! each note onto the nearest semitone. All memory is taken up front, so a block is worked without allocating.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How much of each effect, 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Amounts {
    pub reverb: f32,
    pub echo: f32,
    pub tune: f32,
}

/// The room's combs and passes, in samples at 44.1 kHz.
const COMBS: [usize; 4] = [1116, 1188, 1277, 1356];
const PASSES: [usize; 2] = [556, 441];
const FEEDBACK: f32 = 0.8;
const DAMP: f32 = 0.25;
/// The echo's gap in seconds and how much of it comes round again.
const ECHO: f32 = 0.32;
const ECHO_AGAIN: f32 = 0.35;
/// The pitch shifter's window in seconds, and how fast its pull follows a new note.
const WINDOW: f32 = 0.04;
const GLIDE: f32 = 0.025;

/// A ring of the last samples.
struct Ring {
    buf: Box<[f32]>,
    at: usize,
}

impl Ring {
    fn new(n: usize) -> Self {
        Self { buf: vec![0.0; n.max(2)].into_boxed_slice(), at: 0 }
    }

    /// The oldest sample, the one written the ring's length ago.
    fn oldest(&self) -> f32 {
        self.buf[self.at]
    }

    /// The sample `back` samples ago, between whole samples too (1 is the last written).
    fn back(&self, back: f32) -> f32 {
        let n = self.buf.len();
        let b = back.clamp(1.0, (n - 1) as f32);
        let (whole, part) = (b as usize, b.fract());
        let at = |k: usize| self.buf[(self.at + n - k) % n];
        at(whole) + (at((whole + 1).min(n - 1)) - at(whole)) * part
    }

    fn push(&mut self, x: f32) {
        self.buf[self.at] = x;
        self.at = (self.at + 1) % self.buf.len();
    }
}

/// One singer's chain of effects at one rate.
pub struct Chain {
    combs: [(Ring, f32); 4],
    passes: [Ring; 2],
    echo: Ring,
    shift: Ring,
    window: f32,
    /// Where the shifter's first head is in its window, 0 to 1, the pull it gives and the pull it heads for.
    phase: f32,
    ratio: f32,
    wanted: f32,
    glide: f32,
}

impl Chain {
    pub fn new(rate: u32) -> Self {
        let rate = rate.max(8_000) as f32;
        let scaled = |n: usize| (n as f32 * rate / 44_100.0) as usize;
        let window = (WINDOW * rate).max(16.0);
        Self {
            combs: COMBS.map(|n| (Ring::new(scaled(n)), 0.0)),
            passes: PASSES.map(|n| Ring::new(scaled(n))),
            echo: Ring::new((ECHO * rate) as usize),
            shift: Ring::new(window as usize + 4),
            window,
            phase: 0.0,
            ratio: 1.0,
            wanted: 1.0,
            glide: 1.0 / (GLIDE * rate),
        }
    }

    /// The pitch now sung, in MIDI notes (none when quiet): the tune pulls it `tune` of the way onto its semitone.
    pub fn sung(&mut self, pitch: Option<f32>, tune: f32) {
        self.wanted = pitch.map_or(1.0, |m| ((m.round() - m) * tune.clamp(0.0, 1.0) / 12.0).exp2());
    }

    /// Works `x` in place.
    pub fn work(&mut self, x: &mut [f32], a: Amounts) {
        for s in x {
            let mut v = *s;
            if a.tune > 0.0 {
                v = self.shifted(v);
            }
            let echo = self.echo.oldest();
            self.echo.push(v + echo * ECHO_AGAIN);
            v += echo * a.echo.clamp(0.0, 1.0) * 0.6;
            let into = v * 0.25;
            let mut wet = 0.0;
            for (ring, low) in &mut self.combs {
                let y = ring.oldest();
                *low = y + (*low - y) * DAMP;
                ring.push(into + *low * FEEDBACK);
                wet += y;
            }
            for ring in &mut self.passes {
                let b = ring.oldest();
                ring.push(wet + b * 0.5);
                wet = b - wet;
            }
            *s = v + wet * a.reverb.clamp(0.0, 1.0) * 0.5;
        }
    }

    /// Two heads read the voice back at a slowly changing distance, each faded in and out over the window.
    fn shifted(&mut self, v: f32) -> f32 {
        self.ratio += (self.wanted - self.ratio) * self.glide;
        self.shift.push(v);
        self.phase = (self.phase + (1.0 - self.ratio) / self.window).rem_euclid(1.0);
        let other = (self.phase + 0.5).fract();
        let gain = |p: f32| 1.0 - (2.0 * p - 1.0).abs();
        let w = self.window;
        self.shift.back(1.0 + self.phase * w) * gain(self.phase) + self.shift.back(1.0 + other * w) * gain(other)
    }
}

/// The most singers heard back at once.
pub const LINES: usize = 4;
/// How loud the voices are in the mix.
const LEVEL: f32 = 0.8;
/// Each seat's end of its line to the mix, waiting for the mix to take it, and whether it is new.
static WAITING: [Mutex<(bool, Option<rtrb::Consumer<f32>>)>; LINES] = [const { Mutex::new((false, None)) }; LINES];
/// Samples a line gathers before the mix reads it, so the game's uneven handing over is not heard as gaps.
static PRIME: AtomicUsize = AtomicUsize::new(0);

/// A singer's voice heard back in the main mix, at the mix's rate.
pub struct Monitor {
    tx: rtrb::Producer<f32>,
    step: f64,
    at: f64,
    last: f32,
}

impl Monitor {
    /// A line for seat `seat` to a mix at `out` Hz, fed at `rate` Hz; it takes the place of the seat's last one.
    pub fn open(seat: usize, rate: u32, out: u32) -> Self {
        let out = out.max(8_000);
        let (tx, rx) = rtrb::RingBuffer::new(out as usize / 2);
        PRIME.store(out as usize / 25, Ordering::Relaxed);
        if let Ok(mut w) = WAITING[seat % LINES].lock() {
            *w = (true, Some(rx));
        }
        Self { tx, step: f64::from(rate.max(1)) / f64::from(out), at: 0.0, last: 0.0 }
    }

    /// Voice at the feeding rate, handed on at the mix's.
    pub fn push(&mut self, x: &[f32]) {
        for &v in x {
            while self.at < 1.0 {
                let _ = self.tx.push(self.last + (v - self.last) * self.at as f32);
                self.at += self.step;
            }
            self.at -= 1.0;
            self.last = v;
        }
    }
}

/// The mix's ends of the singers' lines.
#[derive(Default)]
pub(crate) struct Heard {
    lines: [(Option<rtrb::Consumer<f32>>, bool); LINES],
}

impl Heard {
    /// Takes up new lines, never waiting on the game. An old end goes back in its place, to be freed there.
    pub(crate) fn begin(&mut self) {
        for (slot, (rx, flowing)) in WAITING.iter().zip(&mut self.lines) {
            let Ok(mut w) = slot.try_lock() else { continue };
            if w.0 {
                w.0 = false;
                std::mem::swap(rx, &mut w.1);
                *flowing = false;
            }
        }
    }

    /// The voices' next sample; a line run dry waits to gather again, one far ahead skips to catch up.
    pub(crate) fn next(&mut self) -> f32 {
        let prime = PRIME.load(Ordering::Relaxed);
        let mut sum = 0.0;
        for (rx, flowing) in &mut self.lines {
            let Some(rx) = rx else { continue };
            if !*flowing {
                if rx.slots() < prime {
                    continue;
                }
                *flowing = true;
            }
            if rx.slots() > prime * 3 {
                let _ = rx.pop();
            }
            match rx.pop() {
                Ok(v) => sum += v,
                Err(_) => *flowing = false,
            }
        }
        sum * LEVEL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect()
    }

    #[test]
    fn with_nothing_on_the_voice_passes_untouched() {
        let mut c = Chain::new(48_000);
        let dry = tone(220.0, 48_000, 4_800);
        let mut x = dry.clone();
        c.work(&mut x, Amounts::default());
        assert_eq!(x, dry);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_echo_and_the_room_ring_on_after_the_voice() {
        let mut c = Chain::new(48_000);
        let mut x = tone(220.0, 48_000, 4_800);
        x.resize(48_000, 0.0);
        c.work(&mut x, Amounts { reverb: 1.0, echo: 1.0, tune: 0.0 });
        let tail: f32 = x[16_000..20_000].iter().map(|v| v.abs()).sum();
        assert!(tail > 10.0, "{tail}");
        assert!(x.iter().all(|v| v.is_finite() && v.abs() < 2.0));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_voice_off_its_note_is_pulled_onto_it_without_allocating() {
        let rate = 16_000;
        // A quarter of a semitone sharp of A3.
        let midi = 57.25;
        let mut x = tone(crate::karaoke::pitch::hz(midi), rate, rate as usize);
        let mut c = Chain::new(rate);
        let tuned = crate::rt_guard::assert_no_alloc(|| {
            for block in x.chunks_mut(256) {
                c.sung(Some(midi), 1.0);
                c.work(block, Amounts { tune: 1.0, ..Amounts::default() });
            }
            c.ratio
        });
        assert!((tuned - (-0.25f32 / 12.0).exp2()).abs() < 1e-3, "{tuned}");
        let heard = crate::karaoke::pitch::track(&x[rate as usize / 2..], rate);
        let found: Vec<f32> = heard.into_iter().flatten().collect();
        let mean = found.iter().sum::<f32>() / found.len().max(1) as f32;
        assert!((mean - 57.0).abs() < 0.12, "{mean}");
    }

    #[test]
    fn a_monitor_line_reaches_the_mix_at_its_rate() {
        let mut heard = Heard::default();
        let mut m = Monitor::open(LINES - 1, 24_000, 48_000);
        heard.begin();
        m.push(&vec![0.5; 2_400]);
        let got: Vec<f32> = (0..4_800).map(|_| heard.next()).collect();
        assert!(got.iter().filter(|v| **v > 0.3).count() > 4_000);
    }
}
