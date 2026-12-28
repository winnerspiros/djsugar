//! A thumb given to Flow answered. A like squashes and springs back with a ring and rays;
//! a dislike shakes and greys the page a moment. Emoji of one mood fan up (a like) or tumble down and bounce
//! (a dislike); likes in a row throw more, and a held like is love: a big emoji pops in the middle.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, rgb};

use super::glass::{WHITE, mix};
use crate::sugar::fade;

/// The most emoji on the screen: taps of one thumb in a row add to those still there, so a spam piles up.
pub const MOST: usize = 420;
/// What love throws at once.
const LOVE_N: usize = 32;
/// A held thumb's level: 1 for a tap, 2 from `LEVELS[0]` seconds, 3 from `LEVELS[1]`; the thumb grows to the last.
pub const LEVELS: [f32; 2] = [0.8, 1.6];
/// Per level: the emoji's size and count, and their weight, against a tap's.
const GROW: [(f32, f32, f32); 3] = [(1.0, 1.0, 1.0), (1.5, 1.4, 1.25), (2.1, 1.8, 1.6)];
/// How big a thumb held to the full grows, and how long a let-off one takes to shrink back.
const HELD_MOST: f32 = 1.9;
const SHRINK: f32 = 0.18;
/// How long an emoji can last from its tap: by then each has settled and faded or left.
pub const LASTS: f32 = 8.0;
/// How long the button's own answer and love's pop in the middle last.
const POP: f32 = 1.5;
/// The most of the player's shapes the emoji land on.
pub const WALLS: usize = 12;
/// Emoji of a mood kept for one burst; cells past them hold the streak's and love's own.
const PICKS: usize = 6;
const STREAK_CELL: usize = 14;
const LOVE_CELL: usize = 15;
/// The picture the emoji are drawn from: 4 by 4 cells, 64 pixels each.
const CELL: usize = 64;
const SHEET: usize = 4 * CELL;
const KEY: u64 = 0xC4EE_5EE7_0000_0001;
/// Taps of one kind this close together make a streak.
const STREAK_GAP: f32 = 45.0;
/// Pixels a second squared: a dislike's emoji are heavier and drop harder.
const GRAVITY: f32 = 1500.0;
const HEAVY: f32 = 2300.0;
/// Air drag a second, bounce kept on a hit (light, heavy), sliding lost to friction, and the step of the sim.
const DRAG: f32 = 0.35;
const BOUNCE: [f32; 2] = [0.45, 0.12];
const FRICTION: f32 = 0.45;
const STEP: f32 = 1.0 / 240.0;
const STILL: f32 = 3.5;

pub const WARM: u32 = rgb(0xff8a4c);
pub const COOL: u32 = rgb(0x8fa8c8);
/// What love pops in the middle: heart eyes, smiling with hearts, a sparkling heart, a red heart.
const LOVE: [char; 4] = ['\u{1F60D}', '\u{1F970}', '\u{1F496}', '\u{2764}'];

/// The colour a thumb answers in.
pub fn accent(up: bool) -> u32 {
    if up { WARM } else { COOL }
}

#[derive(Clone, Copy, Debug, Default)]
struct Bit {
    cell: u8,
    angle: f32,
    speed: f32,
    size: f32,
    delay: f32,
    wobble: f32,
    phase: f32,
    flown: bool,
    gone: bool,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    turn: f32,
    spin: f32,
    /// Seconds it has lain still on something, then how far it has faded out, 0 to 1.
    rest: f32,
    out: f32,
    squash: f32,
    held: bool,
}

impl Bit {
    fn r(&self) -> f32 {
        self.size * 0.4
    }
}

/// The pool of emoji, made once and kept on the heap: inline, its tens of KB would ride every move of `State`.
#[derive(Debug)]
struct Pool(Box<[Bit]>);

impl Default for Pool {
    fn default() -> Self {
        Self(vec![Bit::default(); MOST].into_boxed_slice())
    }
}

impl std::ops::Deref for Pool {
    type Target = [Bit];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Pool {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// The emoji moods of `res/reactions.json`, each a list of code points.
pub struct Moods {
    pub like: Vec<Vec<char>>,
    pub dislike: Vec<Vec<char>>,
}

pub fn moods() -> &'static Moods {
    static MOODS: OnceLock<Moods> = OnceLock::new();
    MOODS.get_or_init(|| {
        let doc: serde_json::Value =
            serde_json::from_str(include_str!("../../../../res/reactions.json")).unwrap_or_default();
        let side = |name: &str| -> Vec<Vec<char>> {
            doc[name].as_object().map_or_else(Vec::new, |m| {
                m.values()
                    .map(|v| {
                        let hex = v.as_array().map_or(&[][..], Vec::as_slice);
                        hex.iter().filter_map(|h| char::from_u32(u32::from_str_radix(h.as_str()?, 16).ok()?)).collect()
                    })
                    .filter(|m: &Vec<char>| !m.is_empty())
                    .collect()
            })
        };
        Moods { like: side("like"), dislike: side("dislike") }
    })
}

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

/// Two emoji of the pool at once, `i` first.
fn pair(bits: &mut [Bit], i: usize, j: usize) -> (&mut Bit, &mut Bit) {
    if i < j {
        let (h, t) = bits.split_at_mut(j);
        (&mut h[i], &mut t[0])
    } else {
        let (h, t) = bits.split_at_mut(i);
        (&mut t[0], &mut h[j])
    }
}

/// The emoji's picture, made once a tap; kept to send again should the covers have pushed it out.
#[derive(Default)]
struct Sheet {
    rgba: Vec<u8>,
    made: bool,
}

impl std::fmt::Debug for Sheet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sheet({})", self.made)
    }
}

#[derive(Debug, Default)]
pub struct Cheer {
    at: Option<Instant>,
    up: bool,
    love: bool,
    calm: bool,
    streak: u32,
    bits: Pool,
    n: usize,
    cells: [char; 16],
    /// How many of the mood's picks the font has: with none, dots of colour fly instead.
    have: usize,
    sheet: Sheet,
    /// Where the buttons were last drawn, up first, and how far the sim has run.
    from: [(f32, f32); 2],
    ran: f32,
    alive: usize,
    level: u8,
    /// The thumb held down and since when; one let off without a burst, its size then and when.
    hold: Option<(bool, Instant)>,
    shrink: Option<(bool, f32, Instant)>,
    /// The flying emoji by their x, kept between steps so the sort stays cheap.
    order: Vec<u16>,
}

/// The level a thumb held `secs` gives: 1, 2 or 3.
pub fn level(secs: f32) -> u8 {
    1 + LEVELS.iter().filter(|&&l| secs >= l).count() as u8
}

/// How big a thumb held `secs` is drawn: growing smoothly to the full, with a pulse that quickens.
fn held_size(secs: f32) -> f32 {
    let k = ease_out(secs / LEVELS[1]);
    let pulse = (TAU * secs * (2.0 + 4.0 * k)).sin() * 0.04 * k;
    1.0 + (HELD_MOST - 1.0) * k + pulse
}

fn ease_out(k: f32) -> f32 {
    1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3)
}

/// A spring let go from `from` toward 1 at speed `v0`: `w` its stiffness (radians a second), `z` its damping.
fn spring(t: f32, from: f32, v0: f32, w: f32, z: f32) -> f32 {
    let wd = w * (1.0 - z * z).sqrt();
    let a = from - 1.0;
    1.0 + (-z * w * t).exp() * (a * (wd * t).cos() + (v0 + z * w * a) / wd * (wd * t).sin())
}

/// The button's size `t` seconds after a tap: pressed in, then sprung past and back (a like rings on longer).
pub fn scale(up: bool, t: f32) -> f32 {
    const PRESS: f32 = 0.07;
    let (deep, v0, z) = if up { (0.85, 12.0, 0.5) } else { (0.9, 2.0, 0.8) };
    if t < PRESS {
        return 1.0 - (1.0 - deep) * ease_out(t / PRESS);
    }
    if t > PRESS + 0.42 { 1.0 } else { spring(t - PRESS, deep, v0, 22.0, z) }
}

/// How far a disliked button is shaken sideways.
pub fn shake(t: f32) -> f32 {
    if t < 0.45 { 2.4 * (TAU * 11.0 * t).sin() * (-6.0 * t).exp() } else { 0.0 }
}

/// How much of the answer's colour the mark has taken.
fn fill(t: f32) -> f32 {
    (t / 0.1).min(1.0).min(((1.3 - t) / 0.4).clamp(0.0, 1.0))
}

/// Pushes circle `(x, y, r)` out of `w`: the way out as a unit normal and how deep it was, or None if apart.
fn hit(w: &Rect, x: f32, y: f32, r: f32) -> Option<(f32, f32, f32)> {
    let (nx, ny) = (x.clamp(w.x, w.x + w.w), y.clamp(w.y, w.y + w.h));
    let (dx, dy) = (x - nx, y - ny);
    let d = dx.hypot(dy);
    if d > 1e-4 {
        return (d < r).then_some((dx / d, dy / d, r - d));
    }
    // The middle is inside: out by the nearest side.
    let sides = [(x - w.x, -1.0, 0.0), (w.x + w.w - x, 1.0, 0.0), (y - w.y, 0.0, -1.0), (w.y + w.h - y, 0.0, 1.0)];
    let (k, ux, uy) = sides.into_iter().fold((f32::MAX, 0.0, 0.0), |m, s| if s.0 < m.0 { s } else { m });
    Some((ux, uy, k + r))
}

/// Takes the part of `b`'s speed into the normal away, bounced back by `e`, slowed along the face by friction.
fn bounce(b: &mut Bit, (nx, ny): (f32, f32), e: f32) {
    let vn = b.vx * nx + b.vy * ny;
    if vn >= 0.0 {
        return;
    }
    let (tx, ty) = (-ny, nx);
    let vt = b.vx * tx + b.vy * ty;
    let vt = vt - vt.clamp(-FRICTION * (1.0 + e) * -vn, FRICTION * (1.0 + e) * -vn);
    let vn = if -vn < 40.0 { 0.0 } else { -vn * e };
    (b.vx, b.vy) = (nx * vn + tx * vt, ny * vn + ty * vt);
    b.spin += (vt / b.r() - b.spin) * 0.3;
    b.squash = b.squash.max((-vn / 3000.0).min(0.2));
}

fn cut(cell: usize) -> [u16; 4] {
    [(cell % 4 * CELL) as u16, (cell / 4 * CELL) as u16, CELL as u16, CELL as u16]
}

impl Cheer {
    /// A thumb (`up`) given, `love` when a like was held. Taps of one kind in a row grow a streak.
    /// The emoji are as big, many and heavy as `level` (1 to 3), how long it was held, says.
    pub fn start(&mut self, up: bool, love: bool, calm: bool, seed: u64, level: u8) {
        self.level = level.clamp(1, 3);
        let (grow, more, _) = GROW[usize::from(self.level - 1)];
        let now = crate::clock::now();
        let close = self.at.is_some_and(|t| now.saturating_duration_since(t).as_secs_f32() < STREAK_GAP);
        let keep = close && self.up == up && !calm && self.age().is_some();
        self.streak = if close && self.up == up { self.streak + 1 } else { 1 };
        (self.at, self.up, self.love, self.calm) = (Some(now), up, love && up, calm);
        let mut d = Dice(seed);
        let moods = if up { &moods().like } else { &moods().dislike };
        let mood = moods.get(d.below(moods.len())).map_or(&[][..], Vec::as_slice);
        // A pile keeps its mood: the sheet's pictures are the ones already lying there.
        if !keep {
            self.have = 0;
        }
        for _ in 0..if keep { 0 } else { 40 } {
            let Some(&c) = mood.get(d.below(mood.len())) else { break };
            if self.have < PICKS && !self.cells[..self.have].contains(&c) && crate::emoji::has(c) {
                self.cells[self.have] = c;
                self.have += 1;
            }
        }
        self.cells[STREAK_CELL] = if self.streak >= 5 { '\u{1F3C6}' } else { '\u{1F525}' };
        self.cells[LOVE_CELL] = LOVE[d.below(LOVE.len())];
        let streak = self.streak.min(5) as usize - 1;
        let add = match (calm, self.love, up) {
            (true, ..) => 0,
            (_, true, _) => LOVE_N,
            (_, _, true) => 8 + 2 * streak + d.below(3),
            _ => 8 + d.below(3),
        };
        let add = ((add as f32 * more) as usize).min(MOST);
        let held = if keep { self.keep() } else { 0 };
        // A full pool lets its oldest go for the new throw.
        let drop = (held + add).saturating_sub(MOST);
        self.bits.copy_within(drop..held, 0);
        let base = held - drop;
        self.n = base + add;
        let n = add as f32;
        for (i, b) in self.bits[base..self.n].iter_mut().enumerate() {
            let k = (i as f32 + 0.5) / n;
            let (fan, speed) = if up { (1.1, d.range(650.0, 1050.0)) } else { (0.9, d.range(180.0, 320.0)) };
            *b = Bit {
                cell: d.below(self.have.max(1)) as u8,
                angle: (k * 2.0 - 1.0) * fan + d.range(-0.15, 0.15),
                speed: speed * (1.0 + 0.05 * streak as f32 + 0.2 * f32::from(self.love)),
                size: grow * if up { d.range(22.0, 34.0) } else { d.range(24.0, 32.0) },
                delay: d.range(0.0, 0.06),
                wobble: d.range(4.0, 9.0),
                phase: d.range(0.0, TAU),
                spin: d.range(-6.0, 6.0) * if up { 1.0 } else { 0.5 },
                ..Bit::default()
            };
        }
        (self.ran, self.alive) = (0.0, self.n);
        self.sheet.made = false;
    }

    /// Packs the emoji still there to the pool's front, oldest first, their clocks moved to a tap now; how many.
    fn keep(&mut self) -> usize {
        let ran = self.ran;
        let mut w = 0;
        for i in 0..self.n {
            let mut b = self.bits[i];
            if b.gone {
                continue;
            }
            (b.delay, b.phase) = (b.delay - ran, b.phase + b.wobble * ran);
            self.bits[w] = b;
            w += 1;
        }
        w
    }

    /// A finger down on the `up` thumb: it grows while held.
    pub fn hold(&mut self, up: bool, calm: bool) {
        (self.hold, self.shrink, self.calm) = (Some((up, crate::clock::now())), None, calm);
    }

    /// The thumb held and for how long.
    pub fn holding(&self) -> Option<(bool, f32)> {
        self.hold.map(|(up, at)| (up, crate::clock::elapsed(at).as_secs_f32()))
    }

    /// The finger slid off: no burst, the thumb shrinks back.
    pub fn leave(&mut self) {
        if let Some((up, secs)) = self.holding() {
            (self.hold, self.shrink) = (None, Some((up, held_size(secs), crate::clock::now())));
        }
    }

    /// The finger lifted on the thumb: which and the level its hold gave, for the burst and Flow.
    pub fn let_go(&mut self) -> Option<(bool, u8)> {
        let (up, secs) = self.holding()?;
        self.hold = None;
        Some((up, level(secs)))
    }

    /// Seconds since the tap, while it still shows.
    pub fn age(&self) -> Option<f32> {
        self.at.map(|t| crate::clock::elapsed(t).as_secs_f32()).filter(|&t| t < LASTS)
    }

    pub fn moving(&self) -> bool {
        self.hold.is_some()
            || self.shrink.is_some_and(|s| crate::clock::elapsed(s.2).as_secs_f32() < SHRINK)
            || self.age().is_some_and(|t| t < POP || self.alive > 0)
    }

    /// Where the buttons are, up first, for the emoji to fly from.
    pub fn aim(&mut self, from: [(f32, f32); 2]) {
        self.from = from;
    }

    /// Which thumb was given last.
    pub fn thumb(&self) -> bool {
        self.up
    }

    /// The `up` button's size, share of the answer's colour, and sideways shake at `t`.
    pub fn button(&self, up: bool, t: Option<f32>) -> (f32, f32, f32) {
        // Held: grown, filled with the answer's colour; reduce motion only fills.
        if let Some((_, secs)) = self.holding().filter(|h| h.0 == up) {
            let fill = (secs / LEVELS[1]).min(1.0);
            return (if self.calm { 1.0 } else { held_size(secs) }, fill, 0.0);
        }
        if let Some((_, from, at)) = self.shrink.filter(|s| s.0 == up) {
            let k = crate::clock::elapsed(at).as_secs_f32() / SHRINK;
            if k < 1.0 {
                return (from + (1.0 - from) * ease_out(k), 1.0 - k, 0.0);
            }
        }
        match t {
            Some(t) if up == self.up && self.calm => (1.0, fill(t), 0.0),
            Some(t) if up == self.up => (scale(up, t), fill(t), if up { 0.0 } else { shake(t) }),
            _ => (1.0, 0.0, 0.0),
        }
    }

    /// A soft glow of the answer's colour under the thumb held, growing with it.
    pub fn under_held(&self, p: &mut Painter, (cx, cy): (f32, f32), up: bool) {
        let Some((_, secs)) = self.holding().filter(|h| h.0 == up) else { return };
        let k = ease_out(secs / LEVELS[1]);
        p.disc(cx, cy, 10.0 + 14.0 * k, fade(accent(up), (40.0 + 90.0 * k) as u32), fade(accent(up), 0));
    }

    /// What lies under the button given: rays turning out from it and a soft glow, for a like.
    pub fn under(&self, p: &mut Painter, t: f32, (cx, cy): (f32, f32)) {
        if self.calm || !self.up || t > 0.7 {
            return;
        }
        let k = 1.0 - t / 0.7;
        let more = (self.streak.min(5) - 1) as f32;
        p.disc(cx, cy, 13.0 + 4.0 * more, fade(WARM, (k * (100.0 + 8.0 * more)) as u32), fade(WARM, 0));
        let len = 9.0 + 16.0 * ease_out(t / 0.35);
        for i in 0..8 {
            let th = i as f32 * TAU / 8.0 + 0.6 * t;
            let (s, c) = th.sin_cos();
            let base = |w: f32| (cx + c * 6.0 - s * w, cy + s * 6.0 + c * w);
            p.tri([base(1.4), base(-1.4), (cx + c * len, cy + s * len)], 0.0, fade(WARM, (k * 112.0) as u32));
        }
    }

    /// Everything over the page: the ring, the dislike's grey flash, the emoji and love's pop. `page` is the
    /// whole screen the emoji fall down; `walls` are the player's shapes they land on.
    pub fn over(&mut self, p: &mut Painter, t: f32, page: Rect, walls: &[Rect]) {
        if self.calm {
            return;
        }
        let from = self.from;
        let (cx, cy) = from[usize::from(!self.up)];
        self.page(p, t, page);
        let q = ((t - 0.03) / 0.45).clamp(0.0, 1.0);
        if q < 1.0 {
            // Kept inside the button's own half of the gap so it never crosses the other thumb.
            let room = 0.5 * (from[1].0 - from[0].0).abs() - 0.5;
            let r = room * (0.7 + 0.3 * ease_out(q));
            let strength = if self.up { 170.0 } else { 110.0 };
            p.arc(
                cx,
                cy,
                r,
                1.4 * (1.0 - q) + 0.4,
                0.0,
                1.0,
                fade(accent(self.up), (strength * (1.0 - q).powi(2)) as u32),
            );
        }
        self.step(t, page, walls);
        self.emoji(p, t, (cx, cy), page);
    }

    /// Runs the emoji on to `t` in fixed steps: thrown from the button, falling, bouncing off `walls` and each
    /// other, lying still a moment and then fading.
    fn step(&mut self, t: f32, page: Rect, walls: &[Rect]) {
        let walls = &walls[..walls.len().min(WALLS)];
        let (g, e) = if self.up { (GRAVITY, BOUNCE[0]) } else { (HEAVY, BOUNCE[1]) };
        let g = g * GROW[usize::from(self.level.clamp(1, 3) - 1)].2;
        let (cx, cy) = self.from[usize::from(!self.up)];
        let mut steps = 0;
        while self.ran + STEP <= t && steps < 60 {
            (self.ran, steps) = (self.ran + STEP, steps + 1);
            let now = self.ran;
            for b in &mut self.bits[..self.n] {
                if b.gone || now < b.delay {
                    continue;
                }
                if !b.flown {
                    (b.flown, b.x, b.y) = (true, cx, cy);
                    (b.vx, b.vy) = (b.angle.sin() * b.speed, -b.angle.cos() * b.speed);
                }
                let still = b.held && b.vx.hypot(b.vy) < 30.0;
                b.rest = if still { b.rest + STEP } else { (b.rest - 2.0 * STEP).max(0.0) };
                if still {
                    b.spin *= 0.9;
                }
                if b.rest > STILL || b.out > 0.0 || now - b.delay > LASTS - 0.45 {
                    b.out += STEP / 0.35;
                }
                let fading = b.out > 0.0;
                b.vy += g * STEP;
                if !b.held {
                    b.vx += (b.wobble * now + b.phase).sin() * 90.0 * STEP;
                }
                b.held = false;
                let k = 1.0 - DRAG * STEP;
                (b.vx, b.vy) = (b.vx * k, b.vy * k);
                (b.x, b.y, b.turn) = (b.x + b.vx * STEP, b.y + b.vy * STEP, b.turn + b.spin * STEP);
                b.squash *= 0.94;
                // A dislike's emoji sinks through what it lay on as it fades; a like's shrinks where it is.
                if fading && !self.up {
                    (b.vx, b.vy, b.spin) = (0.0, 40.0, 0.0);
                } else {
                    let r = b.r();
                    let bottom = Rect::new(page.x - 50.0, page.y + page.h, page.w + 100.0, 50.0);
                    let left = Rect::new(page.x - 50.0, page.y - 2000.0, 50.0, page.h + 2000.0);
                    let right = Rect { x: page.x + page.w, ..left };
                    // The player's shapes catch only what falls onto their tops, so a throw rises through them.
                    let (x, falling, was) = (b.x, b.vy >= 0.0, b.y - b.vy * STEP);
                    let tops =
                        walls.iter().filter(|w| falling && was + r <= w.y + 1.0 && (w.x..w.x + w.w).contains(&x));
                    for w in tops.chain([&bottom, &left, &right]) {
                        if let Some((nx, ny, deep)) = hit(w, b.x, b.y, r) {
                            (b.x, b.y) = (b.x + nx * deep, b.y + ny * deep);
                            bounce(b, (nx, ny), e);
                            b.held |= ny < -0.6;
                        }
                    }
                }
                b.gone = b.out >= 1.0 || b.y - b.r() > page.y + page.h + 40.0;
            }
            self.collide(e);
        }
        self.alive = self.bits[..self.n].iter().filter(|b| !b.gone).count();
    }

    /// Emoji push each other apart where they overlap, the heavier lower one holding up the one on it.
    /// Swept along x: only those whose spans meet are paired, so a full pool stays cheap.
    fn collide(&mut self, e: f32) {
        let up = self.up;
        let live = |b: &Bit| b.flown && !b.gone && (b.out == 0.0 || up);
        self.order.clear();
        self.order.extend((0..self.n as u16).filter(|&i| live(&self.bits[i as usize])));
        let bits = &mut self.bits.0[..self.n];
        self.order.sort_unstable_by(|&i, &j| bits[i as usize].x.total_cmp(&bits[j as usize].x));
        let widest = self.order.iter().map(|&i| bits[i as usize].r()).fold(0.0, f32::max);
        for (k, &i) in self.order.iter().enumerate() {
            for &j in &self.order[k + 1..] {
                let (a, b) = pair(bits, i as usize, j as usize);
                let (dx, dy, min) = (b.x - a.x, b.y - a.y, a.r() + b.r());
                if dx >= a.r() + widest {
                    break;
                }
                if dx >= min || dy.abs() >= min {
                    continue;
                }
                let d = dx.hypot(dy);
                if d >= min || d < 1e-4 {
                    continue;
                }
                let (nx, ny) = (dx / d, dy / d);
                let (ma, mb) = (a.r() * a.r(), b.r() * b.r());
                let (ka, kb) = (mb / (ma + mb), ma / (ma + mb));
                let deep = min - d;
                (a.x, a.y, b.x, b.y) =
                    (a.x - nx * deep * ka, a.y - ny * deep * ka, b.x + nx * deep * kb, b.y + ny * deep * kb);
                let vn = (b.vx - a.vx) * nx + (b.vy - a.vy) * ny;
                if vn < 0.0 {
                    let j = -(1.0 + e * 0.5) * vn;
                    (a.vx, a.vy) = (a.vx - nx * j * ka, a.vy - ny * j * ka);
                    (b.vx, b.vy) = (b.vx + nx * j * kb, b.vy + ny * j * kb);
                }
                // The one on top rests on the other.
                if ny > 0.6 {
                    a.held = true;
                } else if ny < -0.6 {
                    b.held = true;
                }
            }
        }
    }

    /// A dislike dims the page a moment.
    fn page(&self, p: &mut Painter, t: f32, r: Rect) {
        if !self.up && t < 0.3 {
            let k = (PI * t / 0.3).sin();
            p.rect(r.x, r.y, r.w, r.h, 0.0, fade(rgb(0x0a0a10), (k * 34.0) as u32));
        }
    }

    fn emoji(&mut self, p: &mut Painter, t: f32, (cx, cy): (f32, f32), page: Rect) {
        if self.have > 0 && !self.sheet.made {
            self.sheet.rgba.clear();
            self.sheet.rgba.resize(SHEET * SHEET * 4, 0);
            for cell in (0..self.have).chain([STREAK_CELL, LOVE_CELL]) {
                let at = (cell % 4 * CELL, cell / 4 * CELL);
                crate::emoji::paint(self.cells[cell], CELL as u32, &mut self.sheet.rgba, SHEET, at);
            }
            p.pictures.set(KEY, SHEET, SHEET, &self.sheet.rgba);
            self.sheet.made = true;
        }
        for b in self.bits[..self.n].iter().filter(|b| b.flown && !b.gone) {
            let pop = spring(t - b.delay, 0.0, 0.0, 26.0, 0.45);
            let left = 1.0 - b.out * b.out * (3.0 - 2.0 * b.out);
            let s = b.size * pop * if self.up { 0.4 + 0.6 * left } else { 1.0 };
            let tint = fade(WHITE, (left * 255.0) as u32);
            if self.have == 0 {
                let r = s * 0.3;
                p.rect(b.x - r, b.y - r, r * 2.0, r * 2.0, r, fade(accent(self.up), (left * 255.0) as u32));
                continue;
            }
            let (w, h) = (s * (1.0 + b.squash), s * (1.0 - b.squash));
            self.picture(p, usize::from(b.cell), (b.x - w * 0.5, b.y + s * 0.5 - h, w, h), b.turn, tint);
        }
        if self.love {
            self.shockwave(p, t, page);
        }
        if self.have == 0 {
            return;
        }
        if self.up && self.streak >= 3 && t < 1.2 {
            let s = 22.0 * spring(t, 0.0, 0.0, 20.0, 0.45);
            let a = ((1.2 - t) / 0.3).clamp(0.0, 1.0);
            let y = cy - 30.0 - 12.0 * ease_out(t / 1.2);
            self.picture(p, STREAK_CELL, (cx - s * 0.5, y - s * 0.5, s, s), 0.0, fade(WHITE, (a * 255.0) as u32));
        }
        if self.love {
            let (mx, my) = (page.x + page.w * 0.5, page.y + page.h * 0.42);
            let s = 84.0 * spring(t, 0.0, 0.0, 18.0, 0.4);
            let a = ((POP - t) / 0.4).clamp(0.0, 1.0);
            self.picture(p, LOVE_CELL, (mx - s * 0.5, my - s * 0.5, s, s), 0.0, fade(WHITE, (a * 255.0) as u32));
        }
    }

    /// Love's wave from the page's middle: a soft halo that opens and a thin ring riding its edge.
    fn shockwave(&self, p: &mut Painter, t: f32, page: Rect) {
        let (mx, my) = (page.x + page.w * 0.5, page.y + page.h * 0.42);
        let q = (t / 0.75).clamp(0.0, 1.0);
        if q < 1.0 {
            let r = 24.0 + page.w.min(page.h) * 0.45 * ease_out(q);
            p.disc(mx, my, r, fade(WARM, (60.0 * (1.0 - q)) as u32), fade(WARM, 0));
            p.arc(mx, my, r * 0.8, 1.2, 0.0, 1.0, fade(mix(WARM, WHITE, 0.3), (90.0 * (1.0 - q).powi(2)) as u32));
        }
    }

    /// One emoji of the sheet; sent again should the covers have pushed it out.
    fn picture(&self, p: &mut Painter, cell: usize, at: (f32, f32, f32, f32), turn: f32, tint: u32) {
        if !p.picture_cut(KEY, cut(cell), at, turn, tint) {
            p.pictures.set(KEY, SHEET, SHEET, &self.sheet.rgba);
            p.picture_cut(KEY, cut(cell), at, turn, tint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_like_presses_in_springs_past_and_settles() {
        assert_eq!(scale(true, 0.0), 1.0);
        assert!((scale(true, 0.07) - 0.85).abs() < 0.01);
        let peak = (0..60).map(|i| scale(true, 0.07 + i as f32 * 0.005)).fold(0.0, f32::max);
        assert!((1.2..1.3).contains(&peak), "overshoots to {peak}");
        assert!((scale(true, 0.42) - 1.0).abs() < 0.01, "settled by 420 ms");
        assert_eq!(scale(true, 0.6), 1.0);
        let most = (0..100).map(|i| scale(false, i as f32 * 0.005)).fold(0.0, f32::max);
        assert!(most < 1.02, "a dislike barely springs: {most}");
        assert_eq!(shake(0.5), 0.0);
    }

    const PAGE: Rect = Rect { x: 0.0, y: 0.0, w: 400.0, h: 900.0 };

    /// A burst thrown from the middle of the page and run at 60 frames a second up to `end`.
    fn run(up: bool, walls: &[Rect], end: f32, mut each: impl FnMut(&Cheer, f32)) -> Cheer {
        let mut c = Cheer::default();
        c.start(up, false, false, 7, 1);
        c.aim([(190.0, 500.0), (210.0, 500.0)]);
        for i in 1..=(end * 60.0) as u32 {
            let t = i as f32 / 60.0;
            c.step(t, PAGE, walls);
            each(&c, t);
        }
        c
    }

    #[test]
    fn gravity_takes_every_emoji_down_to_the_screen_foot() {
        let mut lowest = [0.0f32; MOST];
        let c = run(true, &[], 2.0, |c, _| {
            for (l, b) in lowest.iter_mut().zip(&c.bits[..c.n]) {
                *l = l.max(b.y + b.r());
            }
        });
        let down = lowest[..c.n].iter().filter(|&&y| y > PAGE.h - 6.0).count();
        assert!(down * 4 >= c.n * 3, "{down} of {} reached the foot, the rest lie on them: {lowest:?}", c.n);
        assert!(c.bits[..c.n].iter().all(|b| b.y + b.r() <= PAGE.h + 0.5 || b.out > 0.0), "none falls through");
    }

    #[test]
    fn a_spam_piles_up_and_lies_a_while_before_it_fades() {
        let mut c = Cheer::default();
        c.aim([(190.0, 500.0), (210.0, 500.0)]);
        let mut t0 = 0.0f32;
        // Ten taps 0.3 s apart, each restarting the answer's clock as a tap does.
        for tap in 0..10u64 {
            c.start(true, false, false, 70 + tap, 1);
            for i in 1..=18 {
                c.step(i as f32 / 60.0, PAGE, &[]);
            }
            t0 += 0.3;
        }
        assert!(c.alive >= 80, "the pile holds {} of {MOST} after {t0:.1} s", c.alive);
        for i in 19..=150 {
            c.step(i as f32 / 60.0, PAGE, &[]);
        }
        assert!(c.alive >= 40, "lying still 2 s more, {} are left", c.alive);
        for i in 151..=(LASTS * 60.0) as usize {
            c.step(i as f32 / 60.0, PAGE, &[]);
        }
        assert_eq!(c.alive, 0, "all gone by {LASTS} s after the last tap");
    }

    #[test]
    fn a_hold_gives_three_levels_bigger_bursts_and_a_slide_off_cancels() {
        assert_eq!([level(0.1), level(0.9), level(1.7), level(9.0)], [1, 2, 3, 3]);
        assert!(held_size(0.4) < held_size(1.0) && held_size(1.0) < held_size(LEVELS[1]) + 0.05);
        let mut sizes = [0.0; 3];
        let mut counts = [0; 3];
        for l in 1..=3u8 {
            let mut c = Cheer::default();
            c.start(false, false, false, 5, l);
            let i = usize::from(l - 1);
            counts[i] = c.n;
            sizes[i] = c.bits[..c.n].iter().map(|b| b.size).sum::<f32>() / c.n as f32;
        }
        assert!(sizes[0] * 1.3 < sizes[1] && sizes[1] * 1.3 < sizes[2], "sizes tell the level: {sizes:?}");
        assert!(counts[0] < counts[1] && counts[1] < counts[2], "{counts:?}");
        let mut c = Cheer::default();
        c.hold(true, false);
        assert!(c.moving() && c.holding().is_some());
        c.leave();
        assert_eq!(c.let_go(), None, "a slide off gives no thumb");
        assert!(c.age().is_none(), "and no burst");
        c.hold(false, false);
        assert_eq!(c.let_go(), Some((false, 1)), "a quick lift is a tap");
    }

    #[test]
    fn a_dislike_lands_on_a_shape_and_lies_on_its_top() {
        let shelf = Rect::new(100.0, 560.0, 200.0, 30.0);
        let mut on = 0;
        run(false, &[shelf], 1.0, |c, t| {
            if (0.9..0.92).contains(&t) {
                on = c.bits[..c.n]
                    .iter()
                    .filter(|b| b.held && (b.y + b.r() - shelf.y).abs() < 1.5 && b.vx.hypot(b.vy) < 30.0)
                    .count();
            }
        });
        assert!(on >= 2, "only {on} lie on the shelf");
    }

    #[test]
    fn every_emoji_is_gone_by_the_end_and_a_tap_fills_the_same_pool() {
        let mut c = run(true, &[Rect::new(50.0, 700.0, 300.0, 40.0)], LASTS, |_, _| ());
        assert!((8..=MOST).contains(&c.n));
        assert_eq!(c.alive, 0, "all faded by {LASTS} s");
        let pool = c.bits.as_ptr();
        c.start(true, false, false, 8, 1);
        let first = c.n;
        c.start(true, false, false, 9, 1);
        assert_eq!((c.streak, c.alive), (3, c.n));
        assert!(c.n >= first + 12, "a tap adds to the pile and a streak throws more: {first} then {}", c.n);
        assert_eq!(pool, c.bits.as_ptr(), "the pool is used again, not made anew");
        for k in 0..MOST as u64 / 8 {
            c.start(true, true, false, 11 + k, 1);
        }
        assert_eq!(c.n, MOST, "a spam fills the pool, the oldest let go");
        c.start(false, false, false, 30, 1);
        assert!(c.n <= 10, "the other thumb starts its own: {}", c.n);
        c.start(true, false, true, 12, 1);
        assert_eq!(c.n, 0, "reduce motion throws nothing");
        assert_eq!(c.button(true, Some(0.1)).0, 1.0);
    }

    #[test]
    fn the_moods_are_wide() {
        let m = moods();
        let count = |s: &[Vec<char>]| s.iter().flatten().collect::<std::collections::HashSet<_>>().len();
        assert!(m.like.len() >= 6 && m.dislike.len() >= 6);
        assert!(count(&m.like) >= 100 && count(&m.dislike) >= 70);
    }

    /// Prints each emoji of the moods that this system's emoji font has no picture of.
    #[test]
    #[ignore = "reads the system's emoji font"]
    fn emoji_the_font_lacks() {
        let m = moods();
        let lacks: Vec<String> = m
            .like
            .iter()
            .chain(&m.dislike)
            .flatten()
            .filter(|&&c| !crate::emoji::has(c))
            .map(|&c| format!("{:X}", u32::from(c)))
            .collect();
        println!("lacks {} of {}: {lacks:?}", lacks.len(), m.like.iter().chain(&m.dislike).flatten().count());
    }

    /// Frames of a like, a streak of five, a dislike and love over a phone's player, written to /tmp/cheer-frames.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn frames() {
        let (w, h, scale) = (400.0, 860.0, 1.5);
        std::fs::create_dir_all("/tmp/cheer-frames").unwrap();
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut r = sugar_ui::Renderer::offscreen((w * scale) as u32, (h * scale) as u32).expect("a software GPU");
        let walls = [
            Rect::new(30.0, 90.0, 340.0, 340.0),
            Rect::new(30.0, 462.0, 280.0, 26.0),
            Rect::new(30.0, 540.0, 340.0, 4.0),
            Rect::new(164.0, 640.0, 72.0, 72.0),
            Rect::new(55.0, 650.0, 54.0, 54.0),
            Rect::new(291.0, 650.0, 54.0, 54.0),
            Rect::new(30.0, 736.0, 340.0, 52.0),
        ];
        let from = [(w * 0.5 - 10.0, 600.0), (w * 0.5 + 10.0, 600.0)];
        for (name, up, love, taps) in [
            ("like", true, false, 1),
            ("streak", true, false, 5),
            ("dislike", false, false, 1),
            ("love", true, true, 1),
        ] {
            let mut c = Cheer::default();
            for n in 0..taps {
                c.start(up, love, false, 40 + n, 1);
            }
            c.aim(from);
            for i in 1..=150 {
                let t = i as f32 / 60.0;
                p.begin(scale);
                p.rect(0.0, 0.0, w, h, 0.0, rgb(0x1a1626));
                for b in &walls {
                    p.rect(b.x, b.y, b.w, b.h, 8.0_f32.min(b.h * 0.5), rgb(0x2c2640));
                }
                let (k, f, dx) = c.button(up, Some(t));
                c.under(&mut p, t, from[usize::from(!up)]);
                for (n, m) in
                    [super::super::glass::Mark::ThumbUp, super::super::glass::Mark::ThumbDown].into_iter().enumerate()
                {
                    let mine = (n == 0) == up;
                    let (k, f, dx) = if mine { (k, f, dx) } else { (1.0, 0.0, 0.0) };
                    let colour = mix(rgb(0xd8d0ff), accent(n == 0), f);
                    super::super::glass::mark(&mut p, m, (from[n].0 + dx, from[n].1), 4.5 * k, colour);
                }
                c.over(&mut p, t, Rect::new(0.0, 0.0, w, h), &walls);
                if ![18, 48, 90, 150].contains(&i) {
                    continue;
                }
                let ground = p.ground();
                r.render(&mut p, ground);
                r.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for b in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[b[2], b[1], b[0]]);
                        }
                    }
                    std::fs::write(format!("/tmp/cheer-frames/{name}-{:04}.ppm", i * 1000 / 60), out).unwrap();
                });
            }
        }
    }
}
