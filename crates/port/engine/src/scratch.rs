//! A scratch played by the engine, sample by sample: the record's path under the hand and the fader's gate, both in
//! beats, built off the audio thread into fixed arrays and read on the beat grid. Every technique below is one of a
//! few parametric families (strokes, clicks, coasting under the motor), so a policy can play any of them by number.

use std::sync::Arc;

/// Points a gesture's path holds, and fader edges its gate holds.
pub const MAX_POINTS: usize = 64;
pub const MAX_EDGES: usize = 96;

/// How the record moves from a point to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    /// Under the hand: a cubic through the two points' places and speeds.
    Hand,
    /// Let go, the motor pulling it to this speed (0 is the stop button) at the platter's torque.
    Motor(f32),
    /// Let go with the motor off: it slows by the bearing's friction alone.
    Free,
}

/// A point of the record's path: at `at` beats into the gesture, `pos` beats of record from where it began, moving
/// at `vel` times normal speed, and how it moves on to the next point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub at: f32,
    pub pos: f32,
    pub vel: f32,
    pub then: Move,
}

/// The platter: seconds the motor takes from a stop to normal speed and back, and a let-go record's spin-down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Platter {
    pub start: f32,
    pub stop: f32,
    pub friction: f32,
}

impl Default for Platter {
    /// An SL-1200 turntable at its default torque: 0.7 s to speed.
    fn default() -> Self {
        Self { start: 0.7, stop: 0.6, friction: 4.0 }
    }
}

/// What the gesture scratches.
#[derive(Clone, Debug)]
pub enum Source {
    /// The record where it is.
    Here,
    /// The deck's hot cue `n` (from 0).
    HotCue(usize),
    /// A span of the song in seconds, as a word of the vocal stem: the path is fitted to its length.
    Word { start: f64, end: f64 },
    /// A sound of its own, at the output's rate: the deck plays on under it unheard.
    Sample(Arc<[[f32; 2]]>),
}

/// Where the record stands, and the fader's gain, as the gesture plays.
#[derive(Clone, Copy, Debug, Default)]
struct Run {
    started: bool,
    wait: u64,
    /// Gesture time and record position in beats, the record's speed, the gate's gain.
    t: f64,
    pos: f64,
    vel: f64,
    gain: f32,
    seg: usize,
    /// Added to the hand's points after a coast, so the hand takes the record up where it is.
    offset: f64,
    beat_dt: f64,
    seconds_dt: f64,
    ramp: f32,
    scale: f64,
    sample_pos: f64,
}

/// One frame of a playing gesture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Record travel this frame, in beats, and its speed in times normal.
    pub step: f64,
    pub vel: f64,
    /// The fader's gain, 0 to 1.
    pub gain: f32,
}

/// A whole scratch: path, gate, platter, source, and the grid it starts on.
#[derive(Clone, Debug)]
pub struct ScratchGesture {
    points: [Point; MAX_POINTS],
    len: usize,
    /// Beats at which the fader opens (true) or closes; open before the first.
    edges: [(f32, bool); MAX_EDGES],
    edge_len: usize,
    pub ramp_ms: f32,
    pub platter: Platter,
    pub source: Source,
    /// Starts on the next multiple of this many beats on the grid; 0 starts at once.
    pub quantize: f32,
    /// Starts instead on a beat the engine times to the frame: beat `.2` counted on the deck's grid from the beat
    /// at second `.0` of its track, `.1` beats to a bar (as `LaneClock::DeckFrom` counts), so a score can lay it
    /// ahead of time. A beat already passed starts at once.
    pub at: Option<(f64, f64, f64)>,
    /// Afterwards the deck carries on where it would have been, as in slip mode.
    pub slip: bool,
    run: Run,
}

const HOLD: Point = Point { at: 0.0, pos: 0.0, vel: 0.0, then: Move::Hand };

impl ScratchGesture {
    /// An empty gesture: the record held still from beat 0, gate open, starting on the next beat.
    pub fn new() -> Self {
        Self {
            points: [HOLD; MAX_POINTS],
            len: 1,
            edges: [(0.0, true); MAX_EDGES],
            edge_len: 0,
            ramp_ms: 1.0,
            platter: Platter::default(),
            source: Source::Here,
            quantize: 1.0,
            at: None,
            slip: true,
            run: Run::default(),
        }
    }

    /// The free gesture: any path of (beat, position) the hand draws, speeds taken from its neighbours (still at
    /// the ends), and the fader's edges as (beat, open).
    pub fn free(path: &[(f32, f32)], gate: &[(f32, bool)]) -> Self {
        let mut g = Self::new();
        g.len = 0;
        let path = &path[..path.len().min(MAX_POINTS)];
        for (i, &(at, pos)) in path.iter().enumerate() {
            let vel = match (i.checked_sub(1).map(|k| path[k]), path.get(i + 1)) {
                (Some(a), Some(b)) => (b.1 - a.1) / (b.0 - a.0).max(1e-4),
                _ => 0.0,
            };
            g.push(Point { at, pos, vel, then: Move::Hand });
        }
        if g.len == 0 {
            g.push(HOLD);
        }
        for &(at, open) in gate {
            g.edge(at, open);
        }
        g
    }

    pub fn points(&self) -> &[Point] {
        &self.points[..self.len]
    }

    pub fn edges(&self) -> &[(f32, bool)] {
        &self.edges[..self.edge_len]
    }

    /// Beats from start to finish.
    pub fn beats(&self) -> f32 {
        let last = self.points[self.len - 1].at;
        let gate = self.edges().last().map_or(0.0, |e| e.0);
        last.max(gate)
    }

    /// Adds a point after the last; a full path keeps what it has.
    pub fn push(&mut self, p: Point) -> &mut Self {
        if self.len < MAX_POINTS {
            self.points[self.len] = p;
            self.len += 1;
        }
        self
    }

    /// Adds a fader edge, kept in time order.
    pub fn edge(&mut self, at: f32, open: bool) -> &mut Self {
        if self.edge_len < MAX_EDGES {
            let mut i = self.edge_len;
            while i > 0 && self.edges[i - 1].0 > at {
                self.edges[i] = self.edges[i - 1];
                i -= 1;
            }
            self.edges[i] = (at, open);
            self.edge_len += 1;
        }
        self
    }

    /// A click of the fader shut from `at` for `len` beats.
    pub fn click(&mut self, at: f32, len: f32) -> &mut Self {
        self.edge(at, false).edge(at + len, true)
    }

    /// Plays from `source` instead of where the record is.
    pub fn on(mut self, source: Source) -> Self {
        self.source = source;
        self
    }

    /// This gesture and then `next`, joined where this one ends.
    pub fn then(mut self, next: &ScratchGesture) -> Self {
        let (t0, p0) = (self.beats(), self.points[self.len - 1].pos);
        let gate_ends_open = self.edges().last().is_none_or(|e| e.1);
        for p in next.points() {
            self.push(Point { at: p.at + t0, pos: p.pos + p0, ..*p });
        }
        if !gate_ends_open {
            self.edge(t0, true);
        }
        for &(at, open) in next.edges() {
            self.edge(at + t0, open);
        }
        self
    }

    pub fn sample(&self) -> Option<&[[f32; 2]]> {
        match &self.source {
            Source::Sample(s) => Some(s),
            _ => None,
        }
    }

    /// Readies the gesture to play: output frames per beat, frames to wait for the grid, and the out rate.
    /// A word's span, `word_beats` long, has the path fitted to it.
    pub fn prepare(&mut self, beat_frames: f64, wait: u64, out_rate: f64, word_beats: Option<f64>) {
        let reach = self.points().iter().fold(0f32, |m, p| m.max(p.pos.abs())) as f64;
        let scale = match word_beats {
            Some(w) if reach > 1e-6 => w / reach,
            _ => 1.0,
        };
        let ramp_frames = (self.ramp_ms.clamp(0.5, 3.0) as f64 * 1e-3 * out_rate).max(1.0);
        let open = self.edges().first().is_none_or(|e| e.0 > 0.0 || e.1);
        self.run = Run {
            wait,
            vel: self.points[0].vel as f64 * scale,
            pos: self.points[0].pos as f64 * scale,
            gain: if open { 1.0 } else { 0.0 },
            beat_dt: 1.0 / beat_frames.max(1.0),
            seconds_dt: 1.0 / out_rate,
            ramp: (1.0 / ramp_frames) as f32,
            scale,
            ..Run::default()
        };
    }

    /// Whether it waits on the grid yet.
    pub fn waiting(&self) -> bool {
        self.run.wait > 0
    }

    /// Played to its end.
    pub fn done(&self) -> bool {
        self.run.t >= self.beats() as f64 && self.run.wait == 0
    }

    /// Gesture time played, in beats.
    pub fn elapsed(&self) -> f64 {
        self.run.t
    }

    /// The first frame played after the wait, once: where to jump to.
    pub fn starting(&mut self) -> bool {
        let first = !self.run.started && self.run.wait == 0;
        self.run.started |= first;
        first
    }

    /// Where a sample source reads, in its frames.
    pub fn sample_pos(&self) -> f64 {
        self.run.sample_pos
    }

    /// The next output frame, or none while waiting for the grid. Allocates nothing.
    pub fn tick(&mut self) -> Option<Frame> {
        if self.run.wait > 0 {
            self.run.wait -= 1;
            return None;
        }
        let r = self.run;
        let t1 = r.t + r.beat_dt;
        let mut seg = r.seg;
        let mut offset = r.offset;
        // On to the segment `t1` falls in (the last one runs to the end, so the final frame keeps its speed);
        // a hand taking over from a coast picks the record up where it is.
        while seg + 2 < self.len && t1 >= self.points[seg + 1].at as f64 {
            let was = self.points[seg].then;
            seg += 1;
            if was != Move::Hand && self.points[seg].then == Move::Hand {
                offset = r.pos - self.points[seg].pos as f64 * r.scale;
            }
        }
        let (pos, vel) = if seg + 1 >= self.len {
            (r.pos, 0.0)
        } else {
            let (a, b) = (self.points[seg], self.points[seg + 1]);
            match a.then {
                Move::Hand => hermite(a, b, t1, r.scale, offset),
                coast => {
                    let p = self.platter;
                    let (target, secs) = match coast {
                        Move::Motor(m) if m != 0.0 => (m as f64, p.start),
                        Move::Motor(_) => (0.0, p.stop),
                        _ => (0.0, p.friction),
                    };
                    // Within about 2% of the target by `secs`: four time constants.
                    let k = (4.0 * r.seconds_dt / secs.max(1e-3) as f64).min(1.0);
                    let v = r.vel + (target - r.vel) * k;
                    (r.pos + v * r.beat_dt, v)
                }
            }
        };
        let open = self.open_at(t1 as f32);
        let gain = if open { (r.gain + r.ramp).min(1.0) } else { (r.gain - r.ramp).max(0.0) };
        let step = pos - r.pos;
        self.run = Run { t: t1, pos, vel, gain, seg, offset, ..r };
        Some(Frame { step, vel, gain })
    }

    /// Moves a sample source on by `frames`.
    pub fn advance_sample(&mut self, frames: f64) {
        self.run.sample_pos += frames;
    }

    fn open_at(&self, t: f32) -> bool {
        self.edges().iter().take_while(|e| e.0 <= t).last().is_none_or(|e| e.1)
    }
}

impl Default for ScratchGesture {
    fn default() -> Self {
        Self::new()
    }
}

/// Place and speed at `t` on the cubic between `a` and `b`, in beats.
fn hermite(a: Point, b: Point, t: f64, scale: f64, offset: f64) -> (f64, f64) {
    let h = (b.at - a.at).max(1e-6) as f64;
    let u = ((t - a.at as f64) / h).clamp(0.0, 1.0);
    let (p0, p1) = (a.pos as f64 * scale + offset, b.pos as f64 * scale + offset);
    let (m0, m1) = (a.vel as f64 * scale * h, b.vel as f64 * scale * h);
    let (u2, u3) = (u * u, u * u * u);
    let pos =
        (2.0 * u3 - 3.0 * u2 + 1.0) * p0 + (u3 - 2.0 * u2 + u) * m0 + (-2.0 * u3 + 3.0 * u2) * p1 + (u3 - u2) * m1;
    let d = (6.0 * u2 - 6.0 * u) * p0
        + (3.0 * u2 - 4.0 * u + 1.0) * m0
        + (6.0 * u - 6.0 * u2) * p1
        + (3.0 * u2 - 2.0 * u) * m1;
    (pos, d / h)
}

/// The techniques, as families of strokes and clicks. `stroke` is beats a stroke takes, `travel` beats of record
/// it covers, `n` repeats (a forward and a back stroke each).
pub mod techniques {
    use super::{Move, Point, ScratchGesture};

    /// A stroke ending still at `to`, `len` beats after `at`.
    fn stroke(g: &mut ScratchGesture, at: f32, to: f32, len: f32) {
        g.push(Point { at: at + len, pos: to, vel: 0.0, then: Move::Hand });
    }

    /// Forward and back strokes, `n` pairs, still at each turn; `shape` is the share of a pair the forward takes.
    pub fn strokes(stroke_beats: f32, travel: f32, n: u8, shape: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        let fwd = stroke_beats * 2.0 * shape.clamp(0.1, 0.9);
        let back = stroke_beats * 2.0 - fwd;
        let mut t = 0.0;
        for _ in 0..n.max(1) {
            stroke(&mut g, t, travel, fwd);
            t += fwd;
            stroke(&mut g, t, 0.0, back);
            t += back;
        }
        g
    }

    /// Two swoops a stroke pair, no fader.
    pub fn baby(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        strokes(stroke_beats, travel, n, 0.5)
    }

    /// Only the forward strokes heard.
    pub fn forward(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        directional(stroke_beats, travel, n, true)
    }

    /// Only the back strokes heard.
    pub fn backward(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        directional(stroke_beats, travel, n, false)
    }

    fn directional(stroke_beats: f32, travel: f32, n: u8, fwd: bool) -> ScratchGesture {
        let mut g = baby(stroke_beats, travel, n);
        for k in 0..n.max(1) {
            let t = k as f32 * 2.0 * stroke_beats;
            let shut = if fwd { t + stroke_beats } else { t };
            g.click(shut, stroke_beats);
        }
        g
    }

    /// A fast baby with the fader shut over each turn: two snippets, no zip.
    pub fn chirp(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        let mut g = baby(stroke_beats, travel, n);
        let shut = stroke_beats * 0.35;
        for k in 0..n.max(1) {
            let turn = (2 * k + 1) as f32 * stroke_beats;
            g.click(turn - shut, shut);
            g.click(turn + stroke_beats - shut * 0.5, shut * 0.5);
        }
        g
    }

    /// The fader opened briefly `rate` times a beat while the record runs strokes of `stroke_beats`.
    pub fn transformer(stroke_beats: f32, travel: f32, n: u8, rate: f32, duty: f32) -> ScratchGesture {
        let mut g = baby(stroke_beats, travel, n);
        let beats = g.beats();
        pulses(&mut g, 0.0, beats, rate, duty);
        g
    }

    /// Open `duty` of each of `rate` slots a beat from `from` to `to`, shut between.
    pub fn pulses(g: &mut ScratchGesture, from: f32, to: f32, rate: f32, duty: f32) {
        let slot = 1.0 / rate.max(0.5);
        g.edge(from, false);
        let mut t = from;
        while t < to {
            g.edge(t, true);
            g.edge((t + slot * duty.clamp(0.05, 0.95)).min(to), false);
            t += slot;
        }
        g.edge(to, true);
    }

    /// `clicks` short cuts spread over each stroke, forward only (`both` for the back strokes too: an orbit).
    pub fn flare(stroke_beats: f32, travel: f32, n: u8, clicks: u8, both: bool) -> ScratchGesture {
        let mut g = baby(stroke_beats, travel, n);
        let c = clicks.max(1) as f32;
        let len = (stroke_beats / (3.0 * (c + 1.0))).min(1.0 / 32.0);
        for k in 0..(2 * n.max(1)) {
            if k % 2 == 1 && !both {
                continue;
            }
            let t = k as f32 * stroke_beats;
            for j in 1..=clicks.max(1) {
                g.click(t + stroke_beats * j as f32 / (c + 1.0) - len * 0.5, len);
            }
        }
        g
    }

    /// Flares with the same clicks both ways.
    pub fn orbit(stroke_beats: f32, travel: f32, n: u8, clicks: u8) -> ScratchGesture {
        flare(stroke_beats, travel, n, clicks, true)
    }

    /// A burst of `fingers` (3 or 4) clicks inside a sixteenth at the start of each forward stroke.
    pub fn crab(stroke_beats: f32, travel: f32, n: u8, fingers: u8) -> ScratchGesture {
        burst(stroke_beats, travel, n, fingers.clamp(2, 4), 0.25)
    }

    /// Two fingers alternately: a double click on each forward stroke.
    pub fn twiddle(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        burst(stroke_beats, travel, n, 2, 0.25)
    }

    fn burst(stroke_beats: f32, travel: f32, n: u8, clicks: u8, span: f32) -> ScratchGesture {
        let mut g = baby(stroke_beats, travel, n);
        let slot = span.min(stroke_beats) / clicks as f32;
        for k in 0..n.max(1) {
            let t = k as f32 * 2.0 * stroke_beats;
            for j in 0..clicks {
                g.click(t + slot * (j as f32 + 0.5), slot * 0.5);
            }
        }
        g
    }

    /// One stroke broken in two by a pause: back, stop, back ("ah-ah").
    pub fn tear(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        let mut t = 0.0;
        for _ in 0..n.max(1) {
            let third = stroke_beats * 2.0 / 3.0;
            g.push(Point { at: t + third, pos: travel, vel: 0.0, then: Move::Hand });
            g.push(Point { at: t + 1.3 * third, pos: travel * 0.5, vel: 0.0, then: Move::Hand });
            g.push(Point { at: t + 1.6 * third, pos: travel * 0.5, vel: 0.0, then: Move::Hand });
            g.push(Point { at: t + 3.0 * third, pos: 0.0, vel: 0.0, then: Move::Hand });
            t += 3.0 * third;
        }
        g
    }

    /// Tiny fast strokes from the arm's tension, `per_beat` a beat over `beats`, `amplitude` beats of record.
    pub fn scribble(per_beat: f32, amplitude: f32, beats: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        let half = 0.5 / per_beat.max(1.0);
        let mut t = 0.0;
        let mut up = true;
        while t + half <= beats && g.points().len() < super::MAX_POINTS {
            t += half;
            g.push(Point { at: t, pos: if up { amplitude } else { 0.0 }, vel: 0.0, then: Move::Hand });
            up = !up;
        }
        g
    }

    /// A scribble with the fader clicking as fast: a machine gun.
    pub fn uzi(per_beat: f32, amplitude: f32, beats: f32) -> ScratchGesture {
        let mut g = scribble(per_beat, amplitude, beats);
        pulses(&mut g, 0.0, beats, per_beat * 2.0, 0.5);
        g
    }

    /// A short sharp forward push heard only at its start, `n` times.
    pub fn stab(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        let mut g = strokes(stroke_beats, travel, n, 0.25);
        for k in 0..n.max(1) {
            let t = k as f32 * 2.0 * stroke_beats;
            g.click(t + stroke_beats * 0.4, stroke_beats * 1.6);
        }
        g
    }

    /// A slow drag forward and back, under normal speed.
    pub fn drag(beats: f32, travel: f32) -> ScratchGesture {
        strokes(beats * 0.5, travel.min(beats * 0.45), 1, 0.5)
    }

    /// The record played on at speed with a finger bouncing on it: jitter of `depth` beats, `per_beat` a beat.
    pub fn hydroplane(beats: f32, per_beat: f32, depth: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        let step = 0.5 / per_beat.max(1.0);
        let mut t = 0.0;
        let mut k = 0;
        while t + step <= beats && g.points().len() < super::MAX_POINTS {
            t += step;
            k += 1;
            let jitter = if k % 2 == 0 { depth } else { -depth };
            g.push(Point { at: t, pos: t + jitter, vel: 1.0, then: Move::Hand });
        }
        g
    }

    /// Let go forward under the motor, then caught and pulled back to the start.
    pub fn boomerang(release_beats: f32, back_beats: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        g.points[0].then = Move::Motor(1.0);
        g.push(Point { at: release_beats, pos: 0.0, vel: 0.0, then: Move::Hand });
        g.push(Point { at: release_beats + back_beats, pos: -0.6 * release_beats, vel: 0.0, then: Move::Hand });
        g
    }

    /// A back stroke heard only in its middle, and its mirror forward.
    pub fn cloud(stroke_beats: f32, travel: f32, n: u8) -> ScratchGesture {
        let mut g = strokes(stroke_beats, -travel, n, 0.5);
        g.edge(0.0, false);
        for k in 0..(2 * n.max(1)) {
            let t = k as f32 * stroke_beats;
            g.edge(t + stroke_beats * 0.25, true);
            g.edge(t + stroke_beats * 0.75, false);
        }
        g.edge(g.beats(), true);
        g
    }

    /// Motor off, the record pushed to `speed` and left to slow by friction: a falling glide.
    pub fn tweak(speed: f32, beats: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        g.points[0] = Point { at: 0.0, pos: 0.0, vel: speed, then: Move::Free };
        g.push(Point { at: beats, pos: 0.0, vel: 0.0, then: Move::Hand });
        g
    }

    /// The record played backwards at its own speed for `beats`, as the reverse button does.
    pub fn reverse(beats: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        g.points[0].vel = -1.0;
        g.push(Point { at: beats, pos: -beats, vel: -1.0, then: Move::Hand });
        g
    }

    /// Let go from a stop, the motor bringing it up to speed.
    pub fn release(beats: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        g.points[0].then = Move::Motor(1.0);
        g.push(Point { at: beats, pos: 0.0, vel: 1.0, then: Move::Hand });
        g.slip = false;
        g
    }

    /// Thrown back at `speed` (negative) and left to coast.
    pub fn backspin(speed: f32, beats: f32) -> ScratchGesture {
        let mut g = tweak(-speed.abs(), beats);
        g.slip = false;
        g
    }

    /// The stop button: from speed to a standstill under the motor's brake.
    pub fn brake(beats: f32) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        g.points[0] = Point { at: 0.0, pos: 0.0, vel: 1.0, then: Move::Motor(0.0) };
        g.push(Point { at: beats, pos: 0.0, vel: 0.0, then: Move::Hand });
        g.slip = false;
        g
    }

    /// A phrase run forwards at speed, the fader opening on each syllable's (start, end) in beats.
    pub fn autobahn(beats: f32, syllables: &[(f32, f32)]) -> ScratchGesture {
        let mut g = ScratchGesture::new();
        g.points[0].vel = 1.0;
        g.push(Point { at: beats, pos: beats, vel: 1.0, then: Move::Hand });
        g.edge(0.0, false);
        for &(a, b) in syllables {
            g.edge(a, true).edge(b, false);
        }
        g.edge(beats, true);
        g
    }

    /// A technique by name, for a policy picking from the list: stroke beats, travel, repeats and clicks.
    pub fn by_name(name: &str, stroke_beats: f32, travel: f32, n: u8, clicks: u8) -> Option<ScratchGesture> {
        let (s, t) = (stroke_beats, travel);
        Some(match name {
            "baby" => baby(s, t, n),
            "forward" => forward(s, t, n),
            "backward" => backward(s, t, n),
            "chirp" => chirp(s, t, n),
            "transformer" => transformer(s, t, n, 4.0 * clicks.max(1) as f32, 0.4),
            "flare" => flare(s, t, n, clicks.max(1), false),
            "flare1" => flare(s, t, n, 1, false),
            "flare2" => flare(s, t, n, 2, false),
            "flare3" => flare(s, t, n, 3, false),
            "orbit" => orbit(s, t, n, clicks.max(1)),
            "crab" => crab(s, t, n, clicks.clamp(3, 4)),
            "twiddle" => twiddle(s, t, n),
            "tear" => tear(s, t, n),
            "scribble" => scribble(1.0 / s.max(0.02), t, 2.0 * s * n as f32),
            "uzi" => uzi(1.0 / s.max(0.02), t, 2.0 * s * n as f32),
            "stab" | "chop" => stab(s, t, n),
            "drag" => drag(2.0 * s, t),
            "hydroplane" => hydroplane(2.0 * s * n as f32, 8.0, t * 0.05),
            "boomerang" => boomerang(s, s),
            "cloud" => cloud(s, t, n),
            "tweak" => tweak(1.5, 2.0 * s),
            "release" => release(2.0 * s),
            "backspin" => backspin(3.0, 2.0 * s),
            "brake" => brake(2.0 * s),
            _ => return None,
        })
    }

    /// The names [`by_name`] knows.
    pub const NAMES: [&str; 25] = [
        "baby",
        "forward",
        "backward",
        "chirp",
        "transformer",
        "flare1",
        "flare2",
        "flare3",
        "orbit",
        "crab",
        "twiddle",
        "tear",
        "scribble",
        "uzi",
        "stab",
        "chop",
        "drag",
        "hydroplane",
        "boomerang",
        "cloud",
        "tweak",
        "release",
        "backspin",
        "brake",
        "flare",
    ];
}

#[cfg(test)]
mod tests {
    use super::techniques::*;
    use super::*;

    fn play(g: &mut ScratchGesture) -> Vec<Frame> {
        g.prepare(24_000.0, 0, 48_000.0, None);
        let mut out = Vec::new();
        while !g.done() {
            out.extend(g.tick());
        }
        out
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn every_technique_builds_and_plays() {
        for name in NAMES {
            let mut g = by_name(name, 0.25, 0.5, 2, 2).expect(name);
            assert!(g.beats() > 0.0, "{name}");
            let frames = play(&mut g);
            assert!(!frames.is_empty(), "{name}");
            assert!(frames.iter().all(|f| f.step.is_finite() && (0.0..=1.0).contains(&f.gain)), "{name}");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn gate_ramps_without_clicks() {
        let mut g = flare(0.25, 0.5, 2, 3, true);
        g.ramp_ms = 1.0;
        let frames = play(&mut g);
        let worst = frames.windows(2).map(|w| (w[1].gain - w[0].gain).abs()).fold(0.0, f32::max);
        // 1 ms at 48 kHz is 48 frames.
        assert!(worst <= 1.0 / 47.0, "gain jumped {worst}");
        assert!(frames.iter().any(|f| f.gain == 0.0), "the fader never shut");
        g.ramp_ms = 0.01;
        g.prepare(24_000.0, 0, 48_000.0, None);
        let step = (0..2_000).filter_map(|_| g.tick()).collect::<Vec<_>>();
        let worst = step.windows(2).map(|w| (w[1].gain - w[0].gain).abs()).fold(0.0, f32::max);
        assert!(worst <= 1.0 / 23.0, "ramp under 0.5 ms: {worst}");
    }

    #[test]
    fn baby_reads_back_through_zero() {
        let mut g = baby(0.5, 0.5, 1);
        let frames = play(&mut g);
        assert!(frames.iter().any(|f| f.vel > 0.5) && frames.iter().any(|f| f.vel < -0.5));
        let travel: f64 = frames.iter().map(|f| f.step).sum();
        assert!(travel.abs() < 1e-3, "back where it began: {travel}");
        let peak = frames
            .iter()
            .scan(0.0, |p, f| {
                *p += f.step;
                Some(*p)
            })
            .fold(0.0, f64::max);
        assert!((peak - 0.5).abs() < 1e-3, "reached {peak}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn fast_and_reverse_reads_have_a_band() {
        use crate::engine::Sinc;
        assert!(Sinc::at(3.0).is_none(), "playing keeps to 2x");
        assert!(Sinc::scratch(-3.0).is_some() && Sinc::scratch(9.0).is_some());
        assert!(Sinc::scratch(0.2).is_none(), "slow is read as a record");
    }

    #[test]
    fn motor_brings_a_release_up_to_speed() {
        let mut g = release(2.0);
        let frames = play(&mut g);
        assert!(frames[0].vel < 0.05);
        assert!(frames.last().unwrap().vel > 0.9);
    }

    #[test]
    fn quantized_start_waits() {
        let mut g = baby(0.25, 0.5, 1);
        g.prepare(24_000.0, 100, 48_000.0, None);
        assert!((0..100).all(|_| g.tick().is_none()));
        assert!(g.starting());
        assert!(g.tick().is_some());
        assert!(!g.starting());
    }

    #[test]
    fn word_fits_the_path() {
        let mut g = baby(0.25, 2.0, 1);
        g.prepare(24_000.0, 0, 48_000.0, Some(0.5));
        let mut p = 0.0f64;
        let mut peak = 0.0f64;
        while !g.done() {
            if let Some(f) = g.tick() {
                p += f.step;
                peak = peak.max(p);
            }
        }
        assert!((peak - 0.5).abs() < 1e-3, "peak {peak}");
    }
}
