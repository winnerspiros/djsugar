//! One oscillator of a voice: up to sixteen detuned copies reading a wavetable, their phase bent by a warp and
//! pushed by other oscillators.

use super::TICK;
use super::filter::Pair;
use crate::dsp::fast_sin;
use crate::instrument::wavetable::Table;

/// The most copies an oscillator stacks.
pub const LANES: usize = 16;

/// The names of the ways a cycle is bent.
pub const WARPS: [&str; 9] = ["Off", "Sync", "Pinch", "Spread", "Squeeze", "Skew", "Mirror", "Step", "Ripple"];

/// One turn of a phase kept as a whole number.
const TURN: f32 = 4_294_967_296.0;

/// What is left of a number not below nought past its whole part, without a call that keeps a loop from going four
/// at a time on older processors.
#[inline(always)]
fn part(x: f32) -> f32 {
    x - x as i32 as f32
}

/// How an oscillator's copies stand beside each other: the same for all its voices.
#[derive(Clone, Copy, Debug)]
pub struct Stack {
    pub count: usize,
    /// Each copy's place in the detuning, -1 to 1.
    place: [f32; LANES],
    /// Its gain on each side.
    gain: [[f32; 2]; LANES],
    /// The sides differ.
    pub wide: bool,
}

impl Stack {
    /// `count` copies, the outer ones at `blend` (0 to 1) of the middle's level, opened by `width` (0 to 1).
    pub fn new(count: usize, blend: f32, width: f32) -> Self {
        let count = count.clamp(1, LANES);
        let mut s = Self { count, place: [0.0; LANES], gain: [[1.0; 2]; LANES], wide: count > 1 && width > 0.0 };
        if count == 1 {
            return s;
        }
        let mut power = 0.0;
        for i in 0..count {
            let x = 2.0 * i as f32 / (count - 1) as f32 - 1.0;
            // Not evenly apart, so the copies' beating does not repeat in step.
            s.place[i] = x.signum() * x.abs().powf(1.2);
            let level = if x.abs() < 1.01 / (count - 1) as f32 { 1.0 } else { blend };
            // The pairs take turns in which side their sharp copy leans to.
            let lean = if i.min(count - 1 - i).is_multiple_of(2) { x } else { -x } * width;
            s.gain[i] = [level * (1.0 - lean).min(1.0), level * (1.0 + lean).min(1.0)];
            power += (s.gain[i][0].powi(2) + s.gain[i][1].powi(2)) * 0.5;
        }
        let even = 1.0 / power.sqrt();
        s.gain.iter_mut().flatten().for_each(|g| *g *= even);
        s
    }

    /// Each copy's place in the detuning, -1 to 1, and its gain on each side.
    pub fn copies(&self) -> impl Iterator<Item = (f32, [f32; 2])> {
        self.place.into_iter().zip(self.gain).take(self.count)
    }
}

/// What an oscillator plays for one tick.
#[derive(Clone, Copy, Debug)]
pub struct Tone<'a> {
    pub table: &'a Table,
    /// Through the table, 0 to 1, and how much of it the copies stand apart in.
    pub position: f32,
    pub scatter: f32,
    pub hz: f32,
    pub detune: f32,
    pub warp: u8,
    /// 0 to 1.
    pub bend: f32,
    /// How far other oscillators may push its phase, in turns a cycle: brightness the table must leave room for.
    pub reach: f32,
    /// Its own output pushing its phase, in turns.
    pub back: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Osc {
    phase: [u32; LANES],
    /// The last output of each copy, for [`Tone::back`].
    heard: [f32; LANES],
    /// The copies' pitches, for the detuning they were worked out at.
    ratio: [f32; LANES],
    detune: f32,
    /// Through the table at the end of the last tick, each copy's.
    position: Option<[f32; LANES]>,
}

impl Default for Osc {
    fn default() -> Self {
        Self::new()
    }
}

impl Osc {
    pub const fn new() -> Self {
        Self { phase: [0; LANES], heard: [0.0; LANES], ratio: [1.0; LANES], detune: 0.0, position: None }
    }

    /// Back to the start of a note, each copy at `start` turns plus its own `random` share.
    pub fn reset(&mut self, start: f32, mut random: impl FnMut() -> f32) {
        for p in &mut self.phase {
            *p = ((start + random()).fract() * TURN) as u32;
        }
        self.heard = [0.0; LANES];
        self.position = None;
        self.detune = f32::NAN;
    }

    /// Works out what holds for the whole tick of `n` frames, and moves the place in the table on.
    pub fn ready<'a>(&mut self, t: &Tone<'a>, stack: &Stack, n: usize, rate: f32) -> Ready<'a> {
        if self.detune != t.detune {
            self.detune = t.detune;
            for (r, p) in self.ratio.iter_mut().zip(stack.place).take(stack.count) {
                *r = (t.detune * p / 1200.0).exp2();
            }
        }
        // Above 20 kHz a harmonic may fold back, as long as it lands where nothing is heard.
        let ceiling = (rate - 20_000.0).clamp(rate * 0.5, rate * 0.6);
        let steeper = match t.warp {
            0 => 1.0,
            1 => 1.0 + 7.0 * t.bend,
            6 => 2.0 + 6.0 * t.bend,
            _ => 1.0 + 3.0 * t.bend,
        };
        let top = t.hz * (t.detune / 1200.0).exp2();
        let level = Table::level(ceiling / (top * steeper * (1.0 + t.reach)).max(1.0));
        let was = self.position.unwrap_or([f32::NAN; LANES]);
        // Copies that stood apart go on by themselves until they have met again.
        let each = stack.count > 1 && (t.scatter != 0.0 || was[1..stack.count].iter().any(|p| *p != was[0]));
        let to = |lane: usize| {
            let off = if stack.count > 1 { t.scatter * 0.5 * stack.place[lane] } else { 0.0 };
            t.position + off
        };
        let (first, at) = Place::new(t.table, level, was[0], to(0), n);
        let (mut places, mut now) = ([first; LANES], [at; LANES]);
        if each {
            for lane in 1..stack.count {
                (places[lane], now[lane]) = Place::new(t.table, level, was[lane], to(lane), n);
            }
        }
        self.position = Some(now);
        let still = places[..if each { stack.count } else { 1 }].iter().all(|p| p.still);
        let step = t.hz / rate * TURN;
        Ready { places, each, still, step, warp: Warp::new(t.warp, t.bend), back: t.back }
    }

    /// Writes the tick's `n` frames over `out`: both sides when the stack is wide, else the left alone. `push` is
    /// the phase pushed by the other oscillators, in turns.
    pub fn run(&mut self, r: &Ready<'_>, stack: &Stack, push: Option<&[f32; TICK]>, out: &mut Pair, n: usize) {
        out[0][..n].fill(0.0);
        if stack.wide {
            out[1][..n].fill(0.0);
        }
        if push.is_none() && r.back == 0.0 && r.warp.kind == 0 {
            return if r.still { self.read::<false>(r, stack, out, n) } else { self.read::<true>(r, stack, out, n) };
        }
        let still = [0.0; TICK];
        let push = push.unwrap_or(&still);
        if r.back != 0.0 {
            // A push by itself has to wait for each frame before the next.
            for (i, push) in push[..n].iter().enumerate() {
                let y = self.one(r, stack, *push, i);
                (out[0][i], out[1][i]) = (y[0], y[1]);
            }
            return;
        }
        match r.warp.kind {
            1 => self.bent::<1>(r, stack, push, out, n),
            2 => self.bent::<2>(r, stack, push, out, n),
            3 => self.bent::<3>(r, stack, push, out, n),
            4 => self.bent::<4>(r, stack, push, out, n),
            5 => self.bent::<5>(r, stack, push, out, n),
            6 => self.bent::<6>(r, stack, push, out, n),
            7 => self.bent::<7>(r, stack, push, out, n),
            8 => self.bent::<8>(r, stack, push, out, n),
            _ => self.bent::<0>(r, stack, push, out, n),
        }
    }

    /// Frame `i` of the tick alone, both sides, for oscillators that push themselves or each other in a ring.
    #[inline]
    pub fn one(&mut self, r: &Ready<'_>, stack: &Stack, push: f32, i: usize) -> [f32; 2] {
        let len = r.places[0].a.len() - 1;
        let mut out = [0.0; 2];
        let lanes = self.phase.iter_mut().zip(&mut self.heard).zip(&self.ratio).zip(&stack.gain);
        for (lane, (((phase, heard), ratio), gain)) in lanes.take(stack.count).enumerate() {
            let place = r.place(lane);
            let k = place.from + place.per * (i + 1) as f32;
            let x = r.warp.at(turned(*phase, push + *heard * r.back)) * len as f32;
            *phase = phase.wrapping_add((r.step * ratio) as u32);
            let i = (x as i32).clamp(0, len as i32 - 1) as usize;
            let f = x - i as f32;
            let (a, b) = (&place.a[i..i + 2], &place.b[i..i + 2]);
            let one = a[0] + (a[1] - a[0]) * f;
            let y = one + (b[0] + (b[1] - b[0]) * f - one) * k;
            // The mean of two outputs: one alone makes strong feedback whistle.
            *heard = 0.5 * (*heard + y);
            out[0] += y * gain[0];
            out[1] += y * gain[1];
        }
        out
    }

    /// The plain read: a straight run through the cycle.
    fn read<const MORPH: bool>(&mut self, r: &Ready<'_>, s: &Stack, out: &mut Pair, n: usize) {
        let len = r.places[0].a.len() - 1;
        let (shift, mask) = (32 - len.trailing_zeros(), (TURN as u64 / len as u64 - 1) as u32);
        let fine = len as f32 / TURN;
        for lane in 0..s.count {
            let step = (r.step * self.ratio[lane]) as u32;
            let from = self.phase[lane];
            // Gathered first and mixed after: all but the reads themselves then go four frames at a time.
            let (mut at, mut f) = ([0u32; TICK], [0.0f32; TICK]);
            for (i, (at, f)) in at[..n].iter_mut().zip(&mut f).enumerate() {
                let p = from.wrapping_add(step.wrapping_mul(i as u32));
                *at = p >> shift;
                *f = (p & mask) as i32 as f32 * fine;
            }
            r.mix::<MORPH>(lane, &at, &f, s.gain[lane], s.wide, out, n);
            self.phase[lane] = from.wrapping_add(step.wrapping_mul(n as u32));
        }
    }

    /// The read with the phase pushed by others and then bent by warp `KIND`.
    fn bent<const KIND: u8>(&mut self, r: &Ready<'_>, s: &Stack, push: &[f32; TICK], out: &mut Pair, n: usize) {
        let len = r.places[0].a.len() - 1;
        for lane in 0..s.count {
            let step = (r.step * self.ratio[lane]) as u32;
            let from = self.phase[lane];
            let (mut at, mut f) = ([0u32; TICK], [0.0f32; TICK]);
            for (i, ((at, f), push)) in at[..n].iter_mut().zip(&mut f).zip(push).enumerate() {
                let p = turned(from.wrapping_add(step.wrapping_mul(i as u32)), *push);
                let x = r.warp.by::<KIND>(p) * len as f32;
                let whole = (x as i32).clamp(0, len as i32 - 1);
                (*at, *f) = (whole as u32, x - whole as f32);
            }
            if r.still {
                r.mix::<false>(lane, &at, &f, s.gain[lane], s.wide, out, n);
            } else {
                r.mix::<true>(lane, &at, &f, s.gain[lane], s.wide, out, n);
            }
            self.phase[lane] = from.wrapping_add(step.wrapping_mul(n as u32));
        }
    }
}

/// Phase `p` pushed by `push` turns, from 0 up to 1: to a 2^24th of a turn, all a float keeps.
#[inline(always)]
fn turned(p: u32, push: f32) -> f32 {
    let moved = p.wrapping_add(((push * (TURN / 256.0)) as i32 as u32) << 8);
    (moved >> 8) as i32 as f32 * (256.0 / TURN)
}

/// How a cycle is bent: one of [`WARPS`], with what its amount comes to.
#[derive(Clone, Copy, Debug)]
struct Warp {
    kind: u8,
    c: f32,
    d: f32,
    m: f32,
}

impl Warp {
    fn new(kind: u8, amount: f32) -> Self {
        let k = amount.clamp(0.0, 1.0);
        let m = 0.5 - 0.48 * k;
        let (c, d) = match kind {
            1 => (1.0 + 7.0 * k, 0.0),
            2 => ((4.0 * k).exp2(), 0.0),
            3 => ((-4.0 * k).exp2(), 0.0),
            4 => (1.0 / (1.0 - 0.95 * k), 0.0),
            5 => (0.5 / m, 0.5 / (1.0 - m)),
            6 => (1.0 + 3.0 * k, 0.0),
            7 => ((2.0 + 126.0 * (1.0 - k).powi(3)).round(), 0.0),
            _ => (0.5 * k, 0.0),
        };
        Self { kind, c, d, m }
    }

    /// Where phase `p` is read from.
    #[inline(always)]
    fn by<const KIND: u8>(&self, p: f32) -> f32 {
        let c = self.c;
        match KIND {
            1 => part(p * c),
            2 | 3 => {
                let u = 2.0 * p - 1.0;
                0.5 + 0.5 * u / (u.abs() + (1.0 - u.abs()) * c)
            }
            4 => (p * c).min(1.0),
            5 => {
                if p < self.m {
                    p * c
                } else {
                    0.5 + (p - self.m) * self.d
                }
            }
            6 => part((1.0 - (2.0 * p - 1.0).abs()) * c),
            7 => (p * c) as i32 as f32 / c,
            // Pushed by its own sine, less than half a turn either way.
            8 => part(p + c * fast_sin(p) + 1.0),
            _ => p,
        }
    }

    #[inline]
    fn at(&self, p: f32) -> f32 {
        match self.kind {
            0 => p,
            1 => self.by::<1>(p),
            2 => self.by::<2>(p),
            3 => self.by::<3>(p),
            4 => self.by::<4>(p),
            5 => self.by::<5>(p),
            6 => self.by::<6>(p),
            7 => self.by::<7>(p),
            _ => self.by::<8>(p),
        }
    }
}

/// Where a copy reads a table for a tick: between two cycles, and how far from the first to the second it starts and
/// goes each frame.
#[derive(Clone, Copy, Debug)]
struct Place<'a> {
    a: &'a [f32],
    b: &'a [f32],
    from: f32,
    per: f32,
    /// It stays on one cycle.
    still: bool,
}

impl<'a> Place<'a> {
    /// From `was` through the table (not a number at a note's start) towards `to` in `n` frames, and where it ends:
    /// no more than a cycle a tick, so it never leaves a pair of them midway.
    fn new(table: &'a Table, level: usize, was: f32, to: f32, n: usize) -> (Self, f32) {
        let span = (table.frames() - 1) as f32;
        let to = to.clamp(0.0, 1.0) * span;
        let from = if was.is_nan() { to } else { was * span };
        let base = if to >= from { from.floor() } else { from.ceil() - 1.0 }.clamp(0.0, (span - 1.0).max(0.0));
        let to = to.clamp(base, base + 1.0).min(span);
        let end = if span > 0.0 { to / span } else { 0.0 };
        let (from, to) = (from - base, to - base);
        let at = |k: f32| table.cycle((base + k) as usize, level);
        let still = from == to && from.fract() == 0.0;
        let (a, b) = if still { (at(from), at(from)) } else { (at(0.0), at(1.0)) };
        (Self { a, b, from, per: (to - from) / n as f32, still }, end)
    }
}

/// An oscillator's tick, worked out: where it reads and its step in phase.
#[derive(Clone, Copy, Debug)]
pub struct Ready<'a> {
    places: [Place<'a>; LANES],
    /// Each copy reads at a place of its own; else all at the first's.
    each: bool,
    /// None moves through the table.
    still: bool,
    step: f32,
    warp: Warp,
    back: f32,
}

impl<'a> Ready<'a> {
    #[inline(always)]
    fn place(&self, lane: usize) -> &Place<'a> {
        &self.places[if self.each { lane } else { 0 }]
    }

    /// Adds to `out` what copy `lane` reads at `at` and `f` of the way to the next point.
    #[inline(always)]
    #[allow(clippy::too_many_arguments, reason = "inlined into the two loops that read")]
    fn mix<const MORPH: bool>(
        &self,
        lane: usize,
        at: &[u32; TICK],
        f: &[f32; TICK],
        gain: [f32; 2],
        wide: bool,
        out: &mut Pair,
        n: usize,
    ) {
        let place = self.place(lane);
        let mut y = read_all(place.a, at, f, n);
        if MORPH {
            let z = read_all(place.b, at, f, n);
            for (i, (y, z)) in y[..n].iter_mut().zip(z).enumerate() {
                *y += (z - *y) * (place.from + place.per * (i + 1) as i32 as f32);
            }
        }
        for (out, g) in out.iter_mut().zip(gain).take(if wide { 2 } else { 1 }) {
            out[..n].iter_mut().zip(&y).for_each(|(o, y)| *o += y * g);
        }
    }
}

/// `n` points of a cycle, each `f` of the way from point `at` to the next.
#[inline(always)]
fn read_all(cycle: &[f32], at: &[u32; TICK], f: &[f32; TICK], n: usize) -> [f32; TICK] {
    let (mut one, mut two) = ([0.0; TICK], [0.0; TICK]);
    for ((one, two), at) in one[..n].iter_mut().zip(&mut two).zip(at) {
        let pair = &cycle[*at as usize..][..2];
        (*one, *two) = (pair[0], pair[1]);
    }
    one.iter_mut().zip(two).zip(f).for_each(|((one, two), f)| *one += (two - *one) * f);
    one
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn play(t: Tone<'_>, stack: &Stack, ticks: usize) -> Vec<[f32; 2]> {
        let mut o = Osc::new();
        o.reset(0.0, || 0.0);
        let mut all = Vec::new();
        for _ in 0..ticks {
            let mut out: Pair = [[0.0; TICK]; 2];
            let r = o.ready(&t, stack, TICK, RATE);
            o.run(&r, stack, None, &mut out, TICK);
            all.extend((0..TICK).map(|i| [out[0][i], out[1][i]]));
        }
        all
    }

    fn tone(table: &Table, position: f32, hz: f32) -> Tone<'_> {
        Tone { table, position, scatter: 0.0, hz, detune: 0.0, warp: 0, bend: 0.0, reach: 0.0, back: 0.0 }
    }

    /// The strength of `hz` in `x`.
    fn at(x: &[[f32; 2]], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let hann = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let (s, c) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(RATE)).sin_cos();
            re += f64::from(v[0]) * c * hann;
            im += f64::from(v[0]) * s * hann;
        }
        (2.0 * re.hypot(im) / x.len() as f64) as f32
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_high_saw_has_its_harmonics_and_no_aliases() {
        // 2,637 Hz is far from any divisor of the rate: folded harmonics would land between the true ones.
        let hz = 2637.0;
        let x = play(tone(Table::basic(), 2.0 / 3.0, hz), &Stack::new(1, 1.0, 0.0), 1500);
        let first = at(&x, hz);
        assert!((first - 2.0 / std::f32::consts::PI).abs() < 0.01, "{first}");
        for h in 2..=7 {
            let want = first / h as f32;
            assert!((at(&x, hz * h as f32) / want - 1.0).abs() < 0.03, "harmonic {h}");
        }
        for h in 11..18 {
            let folded = (hz * h as f32 - RATE).abs();
            if folded < 20_000.0 && (folded / hz).fract().min(1.0 - (folded / hz).fract()) > 0.05 {
                assert!(at(&x, folded) < first * 1e-3, "harmonic {h} folds to {folded}: {}", at(&x, folded));
            }
        }
    }

    #[test]
    fn a_stack_is_as_loud_as_one_and_opens_the_sides() {
        for n in 1..=LANES {
            let s = Stack::new(n, 0.7, 1.0);
            let power: f32 = s.gain[..n].iter().map(|g| (g[0] * g[0] + g[1] * g[1]) * 0.5).sum();
            assert!((power - 1.0).abs() < 1e-3, "{n}: {power}");
            let (l, r) = s.gain[..n].iter().fold((0.0, 0.0), |(l, r), g| (l + g[0], r + g[1]));
            assert!((l - r).abs() < 0.01, "{n} copies lean: {l} {r}");
            assert_eq!(s.wide, n > 1);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_warp_leaves_the_wave_alone_at_zero_and_bounded_at_full() {
        let one = Stack::new(1, 1.0, 0.0);
        let plain = play(tone(Table::basic(), 0.0, 220.0), &one, 20);
        for warp in 1..WARPS.len() as u8 {
            let t = Tone { warp, ..tone(Table::basic(), 0.0, 220.0) };
            let off = play(t, &one, 20);
            let far = off.iter().zip(&plain).fold(0.0f32, |m, (a, b)| m.max((a[0] - b[0]).abs()));
            // A mirror always reads there and back; steps are never quite a sine.
            assert!(far < 0.06 || warp == 6, "{}: {far}", WARPS[usize::from(warp)]);
            let full = play(Tone { bend: 1.0, ..t }, &one, 200);
            let far = full.iter().zip(play(t, &one, 200)).fold(0.0f32, |m, (a, b)| m.max((a[0] - b[0]).abs()));
            assert!(far > 0.2 && full.iter().all(|v| v[0].abs() < 1.1), "{}: {far}", WARPS[usize::from(warp)]);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn scattered_copies_read_the_table_apart_and_meet_again_without_a_step() {
        // Two copies, left and right, about the middle of sine to square.
        let two = Stack::new(2, 1.0, 1.0);
        let table = Table::basic();
        let t = Tone { scatter: 1.0, ..tone(table, 0.5, 100.0) };
        let alone = |position: f32| play(tone(table, position, 100.0), &Stack::new(1, 1.0, 0.0), 40);
        let (x, sine, square) = (play(t, &two, 40), alone(0.0), alone(1.0));
        let g = two.gain[0][0];
        for (i, x) in x.iter().enumerate() {
            assert!((x[0] - sine[i][0] * g).abs() < 1e-3 && (x[1] - square[i][0] * g).abs() < 1e-3, "{i}: {x:?}");
        }
        let mut o = Osc::new();
        o.reset(0.0, || 0.0);
        let (mut last, mut jump) = (0.0f32, 0.0f32);
        // Sine to triangle, so any step in the sound stands out; back together from the ninth tick on.
        for tick in 0..40 {
            let mut out: Pair = [[0.0; TICK]; 2];
            let scatter = if tick < 9 { 1.0 / 3.0 } else { 0.0 };
            let r = o.ready(&Tone { scatter, ..tone(table, 1.0 / 6.0, 100.0) }, &two, TICK, RATE);
            o.run(&r, &two, None, &mut out, TICK);
            for v in out[1] {
                jump = jump.max((v - last).abs());
                last = v;
            }
        }
        assert!(jump < 0.03, "{jump}");
        assert_eq!(o.position.map(|p| p[1]), o.position.map(|p| p[0]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_place_in_a_table_glides_without_a_step() {
        let table = Table::basic();
        let one = Stack::new(1, 1.0, 0.0);
        let mut o = Osc::new();
        o.reset(0.0, || 0.0);
        let (mut last, mut jump) = (0.0f32, 0.0f32);
        for tick in 0..60 {
            let mut out: Pair = [[0.0; TICK]; 2];
            // Sine to triangle and back, at once.
            let position = if (tick / 7) % 2 == 0 { 0.0 } else { 1.0 / 3.0 };
            let r = o.ready(&tone(table, position, 100.0), &one, TICK, RATE);
            o.run(&r, &one, None, &mut out, TICK);
            for v in out[0] {
                jump = jump.max((v - last).abs());
                last = v;
            }
        }
        assert!(jump < 0.03, "{jump}");
    }
}
