//! One oscillator of a voice: up to sixteen detuned copies reading a wavetable, their phase bent by a warp and
//! pushed by other oscillators.

use std::f32::consts::TAU;

use super::TICK;
use super::filter::Pair;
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
}

/// What an oscillator plays for one tick.
#[derive(Clone, Copy, Debug)]
pub struct Tone<'a> {
    pub table: &'a Table,
    /// Through the table, 0 to 1.
    pub position: f32,
    pub hz: f32,
    pub detune: f32,
    pub warp: u8,
    /// 0 to 1.
    pub bend: f32,
    /// Phase pushed by the other oscillators, in turns.
    pub push: Option<&'a [f32; TICK]>,
    /// How far that may reach, in turns a cycle: brightness the table must leave room for.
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
    /// Through the table at the end of the last tick.
    position: Option<f32>,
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

    /// Writes `n` frames over `out`: both sides when the stack is wide, else the left alone.
    pub fn run(&mut self, t: &Tone<'_>, stack: &Stack, out: &mut Pair, n: usize, rate: f32) {
        out[0][..n].fill(0.0);
        if stack.wide {
            out[1][..n].fill(0.0);
        }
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
        // The place in the table glides, no more than a frame a tick, so it never leaves a pair of frames midway.
        let span = (t.table.frames() - 1) as f32;
        let to = t.position.clamp(0.0, 1.0) * span;
        let from = self.position.map_or(to, |p| p * span);
        let base = if to >= from { from.floor() } else { from.ceil() - 1.0 }.clamp(0.0, (span - 1.0).max(0.0));
        let to = to.clamp(base, base + 1.0).min(span);
        self.position = Some(if span > 0.0 { to / span } else { 0.0 });
        let (from, to) = (from - base, to - base);
        let at = |k: f32| t.table.cycle((base + k) as usize, level);
        let still = from == to && from.fract() == 0.0;
        let (a, b) = if still { (at(from), at(from)) } else { (at(0.0), at(1.0)) };
        let wave = Wave { a, b, from, per: (to - from) / n as f32 };
        let step = t.hz / rate * TURN;
        if t.push.is_none() && t.back == 0.0 && t.warp == 0 {
            match (still, stack.wide) {
                (true, false) => self.read::<false, false>(&wave, stack, step, out, n),
                (true, true) => self.read::<false, true>(&wave, stack, step, out, n),
                (false, false) => self.read::<true, false>(&wave, stack, step, out, n),
                (false, true) => self.read::<true, true>(&wave, stack, step, out, n),
            }
            return;
        }
        let k = t.bend.clamp(0.0, 1.0);
        match t.warp {
            1 => self.pushed(&wave, t, stack, step, out, n, |p| part(p * (1.0 + 7.0 * k))),
            2 | 3 => {
                let c = (if t.warp == 2 { 4.0 * k } else { -4.0 * k }).exp2();
                self.pushed(&wave, t, stack, step, out, n, |p| {
                    let u = 2.0 * p - 1.0;
                    0.5 + 0.5 * u / (u.abs() + (1.0 - u.abs()) * c)
                });
            }
            4 => {
                let c = 1.0 / (1.0 - 0.95 * k);
                self.pushed(&wave, t, stack, step, out, n, |p| (p * c).min(1.0));
            }
            5 => {
                let m = 0.5 - 0.48 * k;
                let (c, d) = (0.5 / m, 0.5 / (1.0 - m));
                self.pushed(&wave, t, stack, step, out, n, |p| if p < m { p * c } else { 0.5 + (p - m) * d });
            }
            6 => self.pushed(&wave, t, stack, step, out, n, |p| part((1.0 - (2.0 * p - 1.0).abs()) * (1.0 + 3.0 * k))),
            7 => {
                let steps = (2.0 + 126.0 * (1.0 - k).powi(3)).round();
                self.pushed(&wave, t, stack, step, out, n, |p| (p * steps) as i32 as f32 / steps);
            }
            8 => self.pushed(&wave, t, stack, step, out, n, |p| {
                let q = p + 0.5 * k * (TAU * p).sin();
                if q < 0.0 {
                    q + 1.0
                } else if q >= 1.0 {
                    q - 1.0
                } else {
                    q
                }
            }),
            _ => self.pushed(&wave, t, stack, step, out, n, |p| p),
        }
    }

    /// The plain read: a straight run through the cycle.
    fn read<const MORPH: bool, const WIDE: bool>(
        &mut self,
        w: &Wave<'_>,
        s: &Stack,
        step: f32,
        out: &mut Pair,
        n: usize,
    ) {
        let len = w.a.len() - 1;
        let (shift, mask) = (32 - len.trailing_zeros(), (TURN as u64 / len as u64 - 1) as u32);
        let fine = len as f32 / TURN;
        let (a, b) = (&w.a[..=len], &w.b[..=len]);
        let [left, right] = out;
        for lane in 0..s.count {
            let step = (step * self.ratio[lane]) as u32;
            let [gl, gr] = s.gain[lane];
            let from = self.phase[lane];
            // Gathered first and mixed after: all but the reads themselves then go four frames at a time.
            let (mut at, mut f) = ([0u32; TICK], [0.0f32; TICK]);
            for (i, (at, f)) in at[..n].iter_mut().zip(&mut f).enumerate() {
                let p = from.wrapping_add(step.wrapping_mul(i as u32));
                *at = p >> shift;
                *f = (p & mask) as i32 as f32 * fine;
            }
            let mut y = read_all(a, &at, &f, n);
            if MORPH {
                let z = read_all(b, &at, &f, n);
                for (i, (y, z)) in y[..n].iter_mut().zip(z).enumerate() {
                    *y += (z - *y) * (w.from + w.per * (i + 1) as i32 as f32);
                }
            }
            left[..n].iter_mut().zip(&y).for_each(|(l, y)| *l += y * gl);
            if WIDE {
                right[..n].iter_mut().zip(&y).for_each(|(r, y)| *r += y * gr);
            }
            self.phase[lane] = from.wrapping_add(step.wrapping_mul(n as u32));
        }
    }

    /// The read with the phase pushed by others or by itself and then bent by `warp`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments, reason = "one call per warp, spelled out so each is its own tight loop")]
    fn pushed(
        &mut self,
        w: &Wave<'_>,
        t: &Tone<'_>,
        s: &Stack,
        step: f32,
        out: &mut Pair,
        n: usize,
        warp: impl Fn(f32) -> f32,
    ) {
        // Only a push by itself has to wait for each frame before the next.
        if t.back == 0.0 {
            self.bent::<false>(w, t, s, step, out, n, warp);
        } else {
            self.bent::<true>(w, t, s, step, out, n, warp);
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments, reason = "as above")]
    fn bent<const BACK: bool>(
        &mut self,
        w: &Wave<'_>,
        t: &Tone<'_>,
        s: &Stack,
        step: f32,
        out: &mut Pair,
        n: usize,
        warp: impl Fn(f32) -> f32,
    ) {
        let len = w.a.len() - 1;
        let still = [0.0; TICK];
        let push = t.push.unwrap_or(&still);
        let [left, right] = out;
        for lane in 0..s.count {
            let step = (step * self.ratio[lane]) as u32;
            let [gl, gr] = s.gain[lane];
            let from = self.phase[lane];
            let place = |i: usize, push: f32| {
                let p = from.wrapping_add(step.wrapping_mul(i as u32));
                // To a 2^24th of a turn, all a float keeps.
                let moved = p.wrapping_add(((push * (TURN / 256.0)) as i32 as u32) << 8);
                warp((moved >> 8) as i32 as f32 * (256.0 / TURN)) * len as f32
            };
            let mut y = [0.0f32; TICK];
            if BACK {
                let mut heard = self.heard[lane];
                for (i, (y, push)) in y[..n].iter_mut().zip(push).enumerate() {
                    let x = place(i, push + heard * t.back);
                    let i0 = (x as usize).min(len - 1);
                    let (f, k) = (x - i0 as f32, w.from + w.per * (i + 1) as f32);
                    let (a, b) = (&w.a[i0..i0 + 2], &w.b[i0..i0 + 2]);
                    let one = a[0] + (a[1] - a[0]) * f;
                    *y = one + (b[0] + (b[1] - b[0]) * f - one) * k;
                    // The mean of two outputs: one alone makes strong feedback whistle.
                    heard = 0.5 * (heard + *y);
                }
                self.heard[lane] = heard;
            } else {
                let (mut at, mut f) = ([0u32; TICK], [0.0f32; TICK]);
                for (i, ((at, f), push)) in at[..n].iter_mut().zip(&mut f).zip(push).enumerate() {
                    let x = place(i, *push);
                    let whole = (x as i32).clamp(0, len as i32 - 1);
                    (*at, *f) = (whole as u32, x - whole as f32);
                }
                y = read_all(w.a, &at, &f, n);
                if w.from != 0.0 || w.per != 0.0 {
                    let z = read_all(w.b, &at, &f, n);
                    for (i, (y, z)) in y[..n].iter_mut().zip(z).enumerate() {
                        *y += (z - *y) * (w.from + w.per * (i + 1) as i32 as f32);
                    }
                }
            }
            left[..n].iter_mut().zip(&y).for_each(|(l, y)| *l += y * gl);
            if s.wide {
                right[..n].iter_mut().zip(&y).for_each(|(r, y)| *r += y * gr);
            }
            self.phase[lane] = from.wrapping_add(step.wrapping_mul(n as u32));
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

/// The two cycles a tick reads between, and how far from the first to the second it goes.
struct Wave<'a> {
    a: &'a [f32],
    b: &'a [f32],
    from: f32,
    per: f32,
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
            o.run(&t, stack, &mut out, TICK, RATE);
            all.extend((0..TICK).map(|i| [out[0][i], out[1][i]]));
        }
        all
    }

    fn tone(table: &Table, position: f32, hz: f32) -> Tone<'_> {
        Tone { table, position, hz, detune: 0.0, warp: 0, bend: 0.0, push: None, reach: 0.0, back: 0.0 }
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
            o.run(&tone(table, position, 100.0), &one, &mut out, TICK, RATE);
            for v in out[0] {
                jump = jump.max((v - last).abs());
                last = v;
            }
        }
        assert!(jump < 0.03, "{jump}");
    }
}
