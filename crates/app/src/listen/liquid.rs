//! Bubbles of glass adrift behind the player's pages, near and far, drifting nearer and further back. With music
//! they rise, small ones faster, and burst at the top or when their time is up, a large one sooner. They join at
//! the same depth, give way to a finger, split under a fast one, and answer to the phone's lean and shakes.

use sugar_layout::Rect;

/// The most bubbles there are, and how many drift in by themselves.
const MOST: usize = 14;
const KEPT: usize = 9;
/// The smallest a bubble is cut to, and the largest two grow to as one.
const SMALL: f32 = 13.0;
const LARGE: f32 = 58.0;
/// How fast a finger has to go through a bubble to cut it, in points a second.
const CUT: f32 = 620.0;
/// How long the bubbles go on by themselves after the last thing that stirred them.
const AWAKE: f32 = 12.0;
/// How long they drift on calmly once the music stops, in seconds, before they rest.
const CALM: f32 = 60.0;

#[derive(Clone, Copy, Debug)]
pub struct Bubble {
    pub at: (f32, f32),
    vel: (f32, f32),
    pub r: f32,
    /// The size it is growing to, and where it is in its own rocking.
    full: f32,
    turn: f32,
    /// How near: 1 at the glass, 0 far behind it. Far ones are smaller, slower and fainter.
    pub z: f32,
    /// How fast and how far it rocks as it rises.
    rock: (f32, f32),
    /// Its wobble: where in the swing, and how much it is out of round. A knock sets it going; it rings down.
    pub wob: f32,
    pub squash: f32,
    /// A finger held on the page is blowing it up.
    fed: bool,
    /// How long it has been there and how long it lasts, in seconds: a large one's skin gives sooner.
    age: f32,
    life: f32,
    /// How fast it goes for its size, and how fast it drifts nearer (or, below nought, further back).
    pace: f32,
    sink: f32,
}

/// How large a bubble of a size is drawn `z` deep.
fn seen_at(z: f32) -> f32 {
    0.55 + 0.45 * z
}

/// A finger held where a bubble is to be blown: which, where it came down, for how long, and the size it bursts at.
type Puff = (u64, (f32, f32), f32, f32);

/// A finger down: which, where, how fast it goes, and when it was last seen.
type Finger = (u64, (f32, f32), (f32, f32), std::time::Duration);

#[derive(Debug, Default)]
pub struct Liquid {
    pub bubbles: Vec<Bubble>,
    /// The fingers down: which, where, and how fast each goes.
    fingers: Vec<Finger>,
    /// Which way is down for the phone, a full pull being 1.
    pub lean: (f32, f32),
    /// How hard the phone was just jerked, across and along, in pulls of gravity; taken up by the next step.
    pub shake: (f32, f32),
    /// The water itself, set swinging by a jerk: how far it has gone from rest, and how fast it goes.
    slosh: ((f32, f32), (f32, f32)),
    /// The way it has been held lately: only a turn away from that stirs the bubbles.
    rest: (f32, f32),
    /// The lean the bubbles last answered to, and whether the first of them have drifted in.
    leant: (f32, f32),
    begun: bool,
    dice: u32,
    /// Seconds left before the bubbles come to rest.
    awake: f32,
    began: Option<std::time::Instant>,
    /// Seconds since the music last played while they were seen: they drift calmly for `CALM` of them.
    idle: f32,
    /// A clock of their own that runs while they move, for the lights behind them to drift and swell by.
    pub clock: f32,
    /// The bubbles in the order drawn, kept so that drawing asks for no memory.
    shown: Vec<Bubble>,
    /// The song's bass and how near its last beat is, each in 0..1, and the beat as it was a frame ago.
    pub music: (f32, f32),
    beat_was: f32,
    /// Bubbles just burst: where, how large, and how long ago in seconds.
    pub pops: Vec<((f32, f32), f32, f32)>,
    /// The bubble being blown by a held finger, and whether the finger just lifted blew one.
    puff: Option<Puff>,
    blew: bool,
}

/// How long a burst bubble's ring of spray is seen.
pub const POP: f32 = 0.28;

/// The heat, from the engine's 0 to 4, at which the bubbles and lights rest unless something stirs them.
pub const HOT: u8 = 3;

/// How far light `n` behind the page has drifted from its place at `clock`, as shares of the page, and how much
/// it has swelled. Each goes at its own pace, none a multiple of another's, so they are never in step.
pub fn sway(n: usize, clock: f32) -> ((f32, f32), f32) {
    let k = [(0.071, 0.053, 0.089), (0.061, 0.083, 0.047), (0.057, 0.067, 0.079)][n % 3];
    let t = clock * std::f32::consts::TAU;
    let at = ((t * k.0 + n as f32).sin() * 0.06, (t * k.1 + 2.0 * n as f32).cos() * 0.05);
    (at, 1.0 + (t * k.2 + 0.7 * n as f32).sin() * 0.09)
}

impl Liquid {
    fn throw(&mut self) -> f32 {
        // Xorshift: any order of bubbles will do, as long as it is not the same each time.
        let mut x = if self.dice == 0 { 0x9e37_79b9 } else { self.dice };
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.dice = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    fn now(&mut self) -> std::time::Duration {
        self.began.get_or_insert_with(std::time::Instant::now).elapsed()
    }

    /// A finger comes down or moves, at a place on the page.
    pub fn finger(&mut self, id: u64, at: (f32, f32)) {
        let now = self.now();
        self.awake = AWAKE;
        match self.fingers.iter_mut().find(|f| f.0 == id) {
            Some(f) => {
                let dt = (now - f.3).as_secs_f32().clamp(0.002, 0.1);
                let fresh = ((at.0 - f.1.0) / dt, (at.1 - f.1.1) / dt);
                f.2 = ((f.2.0 + fresh.0) * 0.5, (f.2.1 + fresh.1) * 0.5);
                f.1 = at;
                f.3 = now;
            }
            None => self.fingers.push((id, at, (0.0, 0.0), now)),
        }
    }

    pub fn lift(&mut self, id: u64) {
        self.fingers.retain(|f| f.0 != id);
        if self.puff.is_some_and(|p| p.0 == id) {
            self.puff = None;
            // Let go, the blown one is a bubble as any other, set ringing.
            for bub in self.bubbles.iter_mut().filter(|b| b.fed) {
                (bub.fed, bub.squash, self.blew) = (false, 0.2, true);
            }
        }
    }

    /// A finger comes down on the bare page: held there, it blows a bubble that grows until it bursts.
    pub fn puff(&mut self, id: u64, at: (f32, f32)) {
        let burst = 0.55 + self.throw() * 0.45;
        self.puff = Some((id, at, 0.0, burst));
        self.blew = false;
    }

    /// A new bubble where the page was tapped, near the glass; the oldest goes when there are too many.
    pub fn blow(&mut self, at: (f32, f32)) {
        if std::mem::take(&mut self.blew) {
            return;
        }
        if self.bubbles.len() >= MOST {
            self.bubbles.remove(0);
        }
        let b = self.made(at, 1.0);
        self.bubbles.push(b);
        self.awake = AWAKE;
    }

    /// A bubble just blown at `at`, `z` deep: its size, and how it rocks, left to the dice.
    fn made(&mut self, at: (f32, f32), z: f32) -> Bubble {
        let full = (12.0 + self.throw().powi(2) * 26.0) * seen_at(z);
        let life = (34.0 - full * 0.5).max(9.0) * (0.7 + self.throw() * 0.7);
        let (speed, sink) = (0.7 + self.throw() * 0.6, (self.throw() - 0.5) * 0.09);
        let (turn, pace, reach) = (self.throw() * 6.3, 0.6 + self.throw() * 1.2, 6.0 + self.throw() * 16.0);
        Bubble {
            at,
            vel: (0.0, -30.0),
            r: 2.0,
            full,
            turn,
            z,
            rock: (pace * 11.0 / full.sqrt(), reach),
            wob: turn,
            squash: 0.06,
            fed: false,
            age: 0.0,
            life,
            pace: speed,
            sink,
        }
    }

    /// Whether something stirred them: a finger, a turn or a jerk of the phone. That wants every frame.
    pub fn moving(&self) -> bool {
        self.awake > 0.0 || !self.fingers.is_empty()
    }

    /// Whether they still wander by themselves, slowly: with music, and for a minute after it stops.
    pub fn drifting(&self) -> bool {
        self.idle < CALM
    }

    /// A frame of going on, within `b`. While `lively`, the bubbles wander by themselves.
    pub fn step(&mut self, dt: f32, b: Rect, lively: bool) {
        if b.w < 40.0 || b.h < 40.0 {
            return;
        }
        if !self.begun {
            // Opened with nothing played yet, they start at rest: the calm drift is for after music.
            self.idle = CALM;
        }
        while !self.begun && self.bubbles.len() < KEPT {
            let at = (b.x + self.throw() * b.w, b.y + (0.25 + self.throw() * 0.6) * b.h);
            let z = self.throw();
            // The first ones are there from the start.
            let mut first = self.made(at, z);
            (first.r, first.vel) = (first.full, (0.0, 0.0));
            // Not all blown at once, they do not all burst at once.
            first.age = self.throw() * first.life * 0.6;
            self.bubbles.push(first);
        }
        self.begun = true;
        // Jerked, the phone moves and the water, left behind, goes the other way, then swings back and forth
        // until it settles. A jerk too small to feel stirs nothing.
        let shake = std::mem::take(&mut self.shake);
        if shake.0.hypot(shake.1) > 0.12 {
            self.slosh.1 = (self.slosh.1.0 - shake.0 * 260.0, self.slosh.1.1 - shake.1 * 260.0);
        }
        if self.slosh.1.0.hypot(self.slosh.1.1) > 3.0 {
            self.awake = self.awake.max(1.0);
        }
        // Held still the phone stirs nothing; turned, it does.
        if (self.lean.0 - self.leant.0).hypot(self.lean.1 - self.leant.1) > 0.06 {
            self.leant = self.lean;
            self.awake = AWAKE;
        }
        if !lively && !self.moving() && !self.drifting() {
            return;
        }
        self.awake = (self.awake - dt).max(0.0);
        let dt = dt.min(0.05);
        self.idle = if lively { 0.0 } else { (self.idle + dt).min(CALM) };
        // Unstirred and with no music, the calm drift slows as the minute runs out.
        let calm = 0.55 * (1.0 - self.idle / CALM);
        self.clock += dt * if lively { 1.0 } else { 0.4 + calm };
        let now = self.now();
        // A finger that has stopped is no longer going anywhere.
        for f in &mut self.fingers {
            if (now - f.3).as_millis() > 80 {
                f.2 = (0.0, 0.0);
            }
        }
        let ease = 1.0 - (-dt / 2.5).exp();
        self.rest =
            (self.rest.0 + (self.lean.0 - self.rest.0) * ease, self.rest.1 + (self.lean.1 - self.rest.1) * ease);
        let turn = (self.lean.0 - self.rest.0, self.lean.1 - self.rest.1);
        // The water swings about once a second, losing most of its swing each time.
        let (gone, going) = &mut self.slosh;
        for (at, vel) in [(&mut gone.0, &mut going.0), (&mut gone.1, &mut going.1)] {
            *vel += (-*at * 42.0 - *vel * 2.6) * dt;
            *at += *vel * dt;
        }
        let flow = self.slosh.1;
        let mut cut = None;
        // Up is away from the way the phone is held down, upright when it lies flat.
        let up = match self.lean.0.hypot(self.lean.1) {
            l if l > 0.2 => (-self.lean.0 / l, -self.lean.1 / l),
            _ => (0.0, -1.0),
        };
        // Each beat thumps the water: the bubbles shiver with it and are nudged on their way up, by as much
        // as there is bass.
        let kick = if lively && self.music.1 > 0.75 && self.beat_was <= 0.75 { self.music.0.max(0.25) } else { 0.0 };
        self.beat_was = self.music.1;
        let mut burst = Vec::new();
        let blown = self.breath(dt, b);
        for (n, bub) in self.bubbles.iter_mut().enumerate() {
            if bub.fed {
                let Some((at, most)) = blown else { continue };
                // Blown, it swells the faster the bigger it is, shivering harder the nearer it is to bursting.
                bub.full += (26.0 + bub.full * 0.5) * dt;
                bub.r += (bub.full - bub.r) * (1.0 - (-dt * 6.0).exp());
                // It hangs over the finger, where it can be seen.
                (bub.at, bub.vel) = ((at.0, at.1 - bub.r - 34.0), (0.0, 0.0));
                bub.wob += dt * 95.0 / bub.full.sqrt();
                bub.squash = 0.02 + 0.07 * (bub.full / most).powi(3);
                if bub.full >= most {
                    burst.push(n);
                }
                continue;
            }
            if kick > 0.0 {
                let near = 0.5 + 0.5 * bub.z;
                bub.squash = (bub.squash + kick * 0.035 * near).min(0.1);
                bub.vel.0 += up.0 * kick * 6.0 * near;
                bub.vel.1 += up.1 * kick * 6.0 * near;
            }
            // It drifts nearer or further back, turning at the glass and at the far end, and is seen larger or
            // smaller for it; its time up, its skin gives.
            let was_at = seen_at(bub.z);
            bub.z += bub.sink * dt;
            if !(0.0..=1.0).contains(&bub.z) {
                (bub.z, bub.sink) = (bub.z.clamp(0.0, 1.0), -bub.sink);
            }
            bub.full *= seen_at(bub.z) / was_at;
            bub.age += dt;
            if bub.age > bub.life {
                burst.push(n);
                continue;
            }
            bub.r += (bub.full - bub.r) * (1.0 - (-dt * 6.0).exp());
            bub.turn += dt * bub.rock.0;
            let depth = 0.35 + 0.65 * bub.z;
            let mut pull = (-turn.0 * 360.0 * depth, -turn.1 * 360.0 * depth);
            // The water carries it along, a small one sooner than a large, which lags and is drawn out by it.
            let light = (40.0 / bub.full).sqrt().min(2.0) * depth;
            pull.0 += flow.0 * 6.0 * light;
            pull.1 += flow.1 * 6.0 * light;
            if lively {
                // Rising, each at a pace of its own, a large one slower than a small: it has more water to part.
                // It rocks across the way up.
                let rise = (46.0 - bub.full * 0.75).max(9.0) * depth * bub.pace;
                let side = bub.turn.sin() * bub.rock.1 * bub.rock.0;
                let want = (up.0 * rise - up.1 * side, up.1 * rise + up.0 * side);
                pull.0 += (want.0 - bub.vel.0) * 1.5;
                pull.1 += (want.1 - bub.vel.1) * 1.5;
                // Slow currents in the water bear it off its line, each place and moment its own way.
                pull.0 += (bub.at.1 * 0.012 + bub.turn * 0.37).sin() * 11.0 * depth;
                pull.1 += (bub.at.0 * 0.014 - bub.turn * 0.29).cos() * 7.0 * depth;
                let ahead = (bub.at.0 - b.x - b.w * 0.5) * up.0 + (bub.at.1 - b.y - b.h * 0.5) * up.1;
                let half = (b.w * up.0).abs().max((b.h * up.1).abs()) * 0.5;
                if ahead > half - bub.r * 0.95 {
                    burst.push(n);
                }
            } else {
                // With no music the currents alone bear it about, dying away as the water comes to rest.
                let still = (self.awake.min(2.0) * 0.5).max(calm) * depth;
                pull.0 += (bub.at.1 * 0.012 + bub.turn * 0.37).sin() * 18.0 * still;
                pull.1 += (bub.at.0 * 0.014 - bub.turn * 0.29).cos() * 14.0 * still;
            }
            for f in &self.fingers {
                let (dx, dy) = (bub.at.0 - f.1.0, bub.at.1 - f.1.1);
                let far = dx.hypot(dy).max(0.5);
                let speed = f.2.0.hypot(f.2.1);
                if far < bub.r * 0.75 && speed > CUT && bub.full >= SMALL * 1.5 {
                    cut = Some((n, f.2));
                } else if far < bub.r + 44.0 {
                    let near = 1.0 - far / (bub.r + 44.0);
                    pull.0 += dx / far * near * 500.0 + f.2.0 * near * 1.1;
                    pull.1 += dy / far * near * 500.0 + f.2.1 * near * 1.1;
                }
            }
            let was = bub.vel;
            bub.vel.0 = (bub.vel.0 + pull.0 * dt) * (-dt * 1.5).exp();
            bub.vel.1 = (bub.vel.1 + pull.1 * dt) * (-dt * 1.5).exp();
            // A knock sets it wobbling, small ones quicker; a rising one keeps a little sway of its own.
            let knock = (bub.vel.0 - was.0).hypot(bub.vel.1 - was.1) / dt.max(1e-3);
            // Its skin is tight: a wobble rings down in a second or so, large ones a little longer.
            let rest = if lively { 0.004 + self.music.0 * 0.012 } else { 0.0 };
            bub.squash = (bub.squash + knock * 1.2e-5).min(0.1).max(rest) * (-dt * 190.0 / bub.full.max(20.0)).exp();
            bub.wob += dt * 95.0 / bub.full.sqrt();
            bub.at.0 += bub.vel.0 * dt;
            bub.at.1 += bub.vel.1 * dt;
            // The page's edges are walls: one hit fast bounces off, losing some speed, and flattens against it.
            for (at, vel, low, high) in
                [(&mut bub.at.0, &mut bub.vel.0, b.x, b.x + b.w), (&mut bub.at.1, &mut bub.vel.1, b.y, b.y + b.h)]
            {
                let (low, high) = (low + bub.r * 0.85, high - bub.r * 0.85);
                let into = if *at < low && *vel < 0.0 {
                    *at = low;
                    -*vel
                } else if *at > high && *vel > 0.0 {
                    *at = high;
                    *vel
                } else {
                    0.0
                };
                if into > 0.0 {
                    *vel = -*vel * 0.4;
                    bub.squash = (bub.squash + into * 4e-4).min(0.14);
                }
            }
        }
        // Burst, each is blown again at the foot somewhere along it, at another depth.
        self.pops.retain_mut(|pop| {
            pop.2 += dt;
            pop.2 < POP
        });
        for n in burst {
            let gone = self.bubbles[n];
            if gone.fed {
                self.puff = None;
            }
            self.pops.push((gone.at, gone.r, 0.0));
            let along = self.throw() - 0.5;
            let foot = (b.x + b.w * 0.5 - up.0 * b.w * 0.45, b.y + b.h * 0.5 - up.1 * b.h * 0.45);
            let at = (foot.0 - up.1 * along * b.w * 0.9, foot.1 + up.0 * along * b.h * 0.9);
            let z = self.throw();
            self.bubbles[n] = self.made(at, z);
            self.bubbles[n].vel = (0.0, 0.0);
        }
        if let Some((n, way)) = cut {
            self.cut(n, way);
        }
        self.meet(dt);
    }

    /// A held finger's breath: after a moment still, a bubble is begun under it. Where the one being blown is
    /// held, and the size it bursts at.
    fn breath(&mut self, dt: f32, b: Rect) -> Option<((f32, f32), f32)> {
        let (id, start, held, burst) = self.puff.as_mut()?;
        let at = self.fingers.iter().find(|f| f.0 == *id)?.1;
        *held += dt;
        let (start, held, most) = (*start, *held, *burst * b.w.min(b.h) * 0.42);
        if !self.bubbles.iter().any(|b| b.fed) {
            // A finger that has gone off is scrolling the page, not blowing.
            if (at.0 - start.0).hypot(at.1 - start.1) > 12.0 {
                self.puff = None;
                return None;
            }
            if held < 0.22 {
                return None;
            }
            if self.bubbles.len() >= MOST {
                self.bubbles.remove(0);
            }
            let mut fresh = self.made(at, 1.0);
            (fresh.full, fresh.fed) = (24.0, true);
            self.bubbles.push(fresh);
        }
        self.awake = AWAKE;
        Some((at, most))
    }

    /// Cuts bubble `n` in two across the `way` a finger went through it: the same glass, in two halves that part.
    fn cut(&mut self, n: usize, way: (f32, f32)) {
        let speed = way.0.hypot(way.1).max(1.0);
        let across = (-way.1 / speed, way.0 / speed);
        let whole = self.bubbles[n];
        let half = (whole.full * std::f32::consts::FRAC_1_SQRT_2).max(SMALL);
        let turn = self.throw() * 6.3;
        for (side, turn) in [(1.0, whole.turn), (-1.0, turn)] {
            // Cut, each half rings hard.
            let whole = Bubble { squash: 0.22, ..whole };
            let piece = Bubble {
                at: (whole.at.0 + across.0 * half * 0.7 * side, whole.at.1 + across.1 * half * 0.7 * side),
                vel: (across.0 * 150.0 * side + way.0 * 0.08, across.1 * 150.0 * side + way.1 * 0.08),
                r: half,
                full: half,
                turn,
                ..whole
            };
            if side > 0.0 {
                self.bubbles[n] = piece;
            } else if self.bubbles.len() < MOST {
                self.bubbles.push(piece);
            } else {
                self.bubbles[n].full = whole.full;
            }
        }
    }

    /// Bubbles that touch draw each other in; two that have sunk well into each other become one.
    fn meet(&mut self, dt: f32) {
        let mut one = None;
        for a in 0..self.bubbles.len() {
            for b in a + 1..self.bubbles.len() {
                let (p, q) = (self.bubbles[a], self.bubbles[b]);
                if p.fed || q.fed {
                    continue;
                }
                let (dx, dy) = (q.at.0 - p.at.0, q.at.1 - p.at.1);
                let far = dx.hypot(dy).max(0.5);
                let reach = p.r + q.r;
                let parting =
                    (q.vel.0 - p.vel.0) * dx + (q.vel.1 - p.vel.1) * dy > 90.0 * far || (p.z - q.z).abs() > 0.25;
                // Same depth, overlapping and closing fast, or too big together to join: they bounce apart, each
                // sent back as much as the other outweighs it, and both flatten where they hit.
                let closing = -((q.vel.0 - p.vel.0) * dx + (q.vel.1 - p.vel.1) * dy) / far;
                let same = (p.z - q.z).abs() <= 0.25;
                if same && far < reach * 0.9 && closing > 0.0 && (closing > 140.0 || p.full.hypot(q.full) > LARGE) {
                    let (n0, n1) = (dx / far, dy / far);
                    let (mp, mq) = (p.r * p.r, q.r * q.r);
                    let give = closing * 1.25 / (mp + mq);
                    self.bubbles[a].vel.0 -= n0 * give * mq;
                    self.bubbles[a].vel.1 -= n1 * give * mq;
                    self.bubbles[b].vel.0 += n0 * give * mp;
                    self.bubbles[b].vel.1 += n1 * give * mp;
                    let push = (reach * 0.9 - far) * 0.5;
                    self.bubbles[a].at.0 -= n0 * push;
                    self.bubbles[a].at.1 -= n1 * push;
                    self.bubbles[b].at.0 += n0 * push;
                    self.bubbles[b].at.1 += n1 * push;
                    for n in [a, b] {
                        self.bubbles[n].squash = (self.bubbles[n].squash + closing * 3e-4).min(0.14);
                    }
                    continue;
                }
                if far < reach * 0.62 && !parting && p.full.hypot(q.full) <= LARGE {
                    one = Some((a, b));
                } else if far < reach * 1.25 && !parting {
                    let draw = (1.0 - far / (reach * 1.25)) * 160.0 * dt / far;
                    self.bubbles[a].vel.0 += dx * draw;
                    self.bubbles[a].vel.1 += dy * draw;
                    self.bubbles[b].vel.0 -= dx * draw;
                    self.bubbles[b].vel.1 -= dy * draw;
                }
            }
        }
        if let Some((a, b)) = one {
            let q = self.bubbles.remove(b);
            let p = &mut self.bubbles[a];
            let (wp, wq) = (p.full * p.full, q.full * q.full);
            let all = wp + wq;
            p.at = ((p.at.0 * wp + q.at.0 * wq) / all, (p.at.1 * wp + q.at.1 * wq) / all);
            p.vel = ((p.vel.0 * wp + q.vel.0 * wq) / all, (p.vel.1 * wp + q.vel.1 * wq) / all);
            p.full = all.sqrt().min(LARGE);
        }
    }

    /// The bubbles as they are drawn: the far ones first, for the near ones to pass in front.
    pub fn drawn(&mut self) -> &[Bubble] {
        self.shown.clear();
        self.shown.extend_from_slice(&self.bubbles);
        self.shown.sort_unstable_by(|a, b| a.z.total_cmp(&b.z));
        &self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool() -> (Liquid, Rect) {
        let mut l = Liquid::default();
        let b = Rect::new(0.0, 0.0, 400.0, 800.0);
        l.step(0.016, b, true);
        (l, b)
    }

    #[test]
    fn bubbles_drift_in_and_stay_on_the_page() {
        let (mut l, b) = pool();
        assert_eq!(l.bubbles.len(), KEPT);
        let height = |l: &Liquid| l.bubbles.iter().map(|b| b.at.1 * b.full * b.full).sum::<f32>();
        let before = height(&l);
        l.lean = (0.0, 1.0);
        for _ in 0..30 {
            l.step(0.016, b, false);
        }
        assert!(height(&l) < before, "stood upright, the bubbles rise");
        for _ in 0..3000 {
            l.step(0.016, b, true);
        }
        assert!(!l.bubbles.is_empty());
        for bub in &l.bubbles {
            assert!(bub.at.0 > -bub.r && bub.at.0 < b.w + bub.r && bub.at.1 > -bub.r && bub.at.1 < b.h + bub.r);
        }
    }

    #[test]
    fn a_fast_finger_cuts_a_bubble_and_the_glass_is_kept() {
        let (mut l, _) = pool();
        l.bubbles.truncate(1);
        l.bubbles[0].at = (200.0, 400.0);
        l.bubbles[0].full = 40.0;
        l.bubbles[0].r = 40.0;
        l.cut(0, (900.0, 0.0));
        assert_eq!(l.bubbles.len(), 2);
        let glass: f32 = l.bubbles.iter().map(|b| b.full * b.full).sum();
        assert!((glass - 1600.0).abs() < 1.0);
        assert!(l.bubbles[0].at.1 != l.bubbles[1].at.1, "the halves part across the cut");
    }

    #[test]
    fn two_that_sink_into_each_other_become_one() {
        let (mut l, _) = pool();
        l.bubbles.truncate(2);
        for (n, x) in [(0, 200.0), (1, 210.0)] {
            l.bubbles[n].at = (x, 400.0);
            l.bubbles[n].vel = (0.0, 0.0);
            l.bubbles[n].full = 20.0;
            l.bubbles[n].r = 20.0;
        }
        l.meet(0.016);
        assert_eq!(l.bubbles.len(), 1);
        assert!((l.bubbles[0].full - 800f32.sqrt()).abs() < 0.01);
    }

    #[test]
    fn a_held_finger_blows_a_bubble_until_it_bursts() {
        let (mut l, b) = pool();
        l.bubbles.clear();
        l.finger(1, (200.0, 400.0));
        l.puff(1, (200.0, 400.0));
        let mut most = 0f32;
        for _ in 0..1200 {
            l.step(0.016, b, false);
            l.finger(1, (200.0, 400.0));
            most = most.max(l.bubbles.iter().filter(|b| b.fed).map(|b| b.r).fold(0.0, f32::max));
        }
        assert!(most > LARGE, "it grows past what two joined come to: {most}");
        assert!(most <= 400.0 * 0.42);
        assert!(l.puff.is_none() && l.bubbles.iter().all(|b| !b.fed), "it has burst");
    }

    #[test]
    fn left_alone_they_come_to_rest() {
        let (mut l, b) = pool();
        l.finger(1, (10.0, 10.0));
        l.lift(1);
        assert!(l.moving());
        for _ in 0..900 {
            l.step(0.016, b, false);
        }
        assert!(!l.moving());
    }

    #[test]
    fn opened_before_any_music_they_rest() {
        let (mut l, b) = (Liquid::default(), Rect::new(0.0, 0.0, 400.0, 800.0));
        l.step(0.016, b, false);
        assert!(!l.moving() && !l.drifting(), "a page opened in silence is still, so it is not drawn on");
    }

    #[test]
    fn with_the_music_stopped_they_drift_calmly_for_a_minute_then_rest() {
        let (mut l, b) = pool();
        for _ in 0..60 {
            l.step(0.016, b, true);
        }
        let was: Vec<_> = l.bubbles.iter().map(|b| b.at).collect();
        for _ in 0..125 {
            l.step(0.016, b, false);
        }
        assert!(!l.moving() && l.drifting(), "untouched, they still wander");
        let gone = l.bubbles.iter().zip(&was).map(|(b, w)| (b.at.0 - w.0).hypot(b.at.1 - w.1)).fold(0.0, f32::max);
        assert!(gone > 1.0, "and are seen to: {gone}");
        for _ in 0..61 * 20 {
            l.step(0.05, b, false);
        }
        assert!(!l.drifting(), "a minute on they rest");
        assert!(super::sway(0, 3.0) != super::sway(1, 3.0), "the lights go each their own way");
        let (at, clock) = (l.bubbles[0].at, l.clock);
        l.step(0.05, b, false);
        assert_eq!((l.bubbles[0].at, l.clock), (at, clock), "and nothing moves");
    }
}
