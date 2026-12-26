//! A thumb given to Flow answered. A like squashes and springs back with a ring, rays and a glow at the page's foot;
//! a dislike shakes and greys the page a moment. Emoji of one mood fan up (a like) or tumble down and bounce
//! (a dislike); likes in a row throw more, and a held like is love: a big emoji pops in the middle.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::glass::{WHITE, mix};
use crate::sugar::fade;

/// The most emoji one burst throws: the pool is this big and each tap fills it again.
pub const MOST: usize = 24;
/// How long an answer lasts, love's pop in the middle the longest.
pub const LASTS: f32 = 1.5;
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
const GRAVITY: f32 = 340.0;

pub const WARM: u32 = rgb(0xff8a4c);
pub const COOL: u32 = rgb(0x8fa8c8);
/// The words' pill: a dark glass behind them and a soft shadow under it.
const PILL: u32 = rgb(0x14111e);
/// What love pops in the middle: heart eyes, smiling with hearts, a sparkling heart, a red heart.
const LOVE: [char; 4] = ['\u{1F60D}', '\u{1F970}', '\u{1F496}', '\u{2764}'];

/// The colour a thumb answers in.
pub fn accent(up: bool) -> u32 {
    if up { WARM } else { COOL }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Path {
    #[default]
    Fly,
    Spiral,
    Fall,
}

#[derive(Clone, Copy, Debug, Default)]
struct Bit {
    cell: u8,
    path: Path,
    angle: f32,
    speed: f32,
    size: f32,
    /// 1 near, down to 0.55 far: far ones are smaller, fainter and hazier.
    depth: f32,
    life: f32,
    delay: f32,
    wobble: f32,
    phase: f32,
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
    bits: [Bit; MOST],
    n: usize,
    cells: [char; 16],
    /// How many of the mood's picks the font has: with none, dots of colour fly instead.
    have: usize,
    sheet: Sheet,
    label: String,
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

/// Where a bit is `t` seconds after the tap, from the button: offset, size and strength; None before and after.
fn place(b: &Bit, t: f32) -> Option<(f32, f32, f32, f32)> {
    let a = t - b.delay;
    if !(0.0..b.life).contains(&a) {
        return None;
    }
    let (x, y) = match b.path {
        Path::Fly => (b.angle.sin() * b.speed * a, -b.angle.cos() * b.speed * a + 0.5 * GRAVITY * a * a),
        Path::Spiral => {
            let (r, th) = (6.0 + 30.0 * a, b.angle + 7.0 * a);
            (r * th.cos(), r * th.sin() * 0.45 - b.speed * 0.55 * a)
        }
        Path::Fall => fall(b, a),
    };
    let x = x + (b.wobble * a + b.phase).sin() * 3.0 * b.depth;
    let pop = spring(a, 0.0, 0.0, 26.0, 0.45);
    let k = ((a - 0.6 * b.life) / (0.4 * b.life)).clamp(0.0, 1.0);
    let left = 1.0 - k * k * (3.0 - 2.0 * k);
    Some((x, y, b.size * pop * (0.75 + 0.25 * left), left * (0.45 + 0.55 * b.depth)))
}

/// A dislike's bit: a small hop, down to a floor below the button, one low bounce, then sinking away.
fn fall(b: &Bit, a: f32) -> (f32, f32) {
    const G: f32 = 520.0;
    let (vx, vy) = (b.angle.sin() * 60.0, -b.speed * 0.45);
    let floor = 14.0 + 24.0 * b.depth;
    let hit = (-vy + (vy * vy + 2.0 * G * floor).sqrt()) / G;
    let back = 0.3 * (vy + G * hit);
    let up = 2.0 * back / G;
    let x = vx * a.min(hit + up);
    if a < hit {
        (x, vy * a + 0.5 * G * a * a)
    } else if a < hit + up {
        let u = a - hit;
        (x, floor - back * u + 0.5 * G * u * u)
    } else {
        (x, floor + 14.0 * (a - hit - up))
    }
}

fn cut(cell: usize) -> [u16; 4] {
    [(cell % 4 * CELL + 1) as u16, (cell / 4 * CELL + 1) as u16, (CELL - 2) as u16, (CELL - 2) as u16]
}

impl Cheer {
    /// A thumb (`up`) given, `love` when a like was held. Taps of one kind in a row grow a streak.
    pub fn start(&mut self, up: bool, love: bool, calm: bool, seed: u64) {
        let now = crate::clock::now();
        let close = self.at.is_some_and(|t| now.saturating_duration_since(t).as_secs_f32() < STREAK_GAP);
        self.streak = if close && self.up == up { self.streak + 1 } else { 1 };
        (self.at, self.up, self.love, self.calm) = (Some(now), up, love && up, calm);
        let mut d = Dice(seed);
        let moods = if up { &moods().like } else { &moods().dislike };
        let mood = moods.get(d.below(moods.len())).map_or(&[][..], Vec::as_slice);
        self.have = 0;
        for _ in 0..40 {
            let Some(&c) = mood.get(d.below(mood.len())) else { break };
            if self.have < PICKS && !self.cells[..self.have].contains(&c) && crate::emoji::has(c) {
                self.cells[self.have] = c;
                self.have += 1;
            }
        }
        self.cells[STREAK_CELL] = if self.streak >= 5 { '\u{1F3C6}' } else { '\u{1F451}' };
        self.cells[LOVE_CELL] = LOVE[d.below(LOVE.len())];
        let streak = self.streak.min(5) as usize - 1;
        self.n = match (calm, self.love, up) {
            (true, ..) => 0,
            (_, true, _) => MOST,
            (_, _, true) => 8 + 2 * streak + d.below(3),
            _ => 8 + d.below(3),
        };
        let n = self.n as f32;
        for (i, b) in self.bits[..self.n].iter_mut().enumerate() {
            let k = (i as f32 + 0.5) / n;
            let depth = d.range(0.55, 1.0);
            let path = match (up, d.next() < 0.3) {
                (false, _) => Path::Fall,
                (true, true) => Path::Spiral,
                (true, false) => Path::Fly,
            };
            *b = Bit {
                cell: d.below(self.have.max(1)) as u8,
                path,
                angle: if path == Path::Spiral {
                    d.range(0.0, TAU)
                } else {
                    (k * 2.0 - 1.0) * 1.3 + d.range(-0.15, 0.15)
                },
                speed: d.range(150.0, 260.0)
                    * (0.7 + 0.3 * depth)
                    * (1.0 + 0.05 * streak as f32 + 0.3 * f32::from(self.love)),
                size: d.range(15.0, 24.0) * depth,
                depth,
                life: d.range(0.8, 1.15),
                delay: d.range(0.0, 0.05),
                wobble: d.range(4.0, 9.0),
                phase: d.range(0.0, TAU),
            };
        }
        self.bits[..self.n].sort_unstable_by(|a, b| a.depth.total_cmp(&b.depth));
        self.sheet.made = false;
        self.label = match (self.love, up, self.streak) {
            (true, ..) => "love this".into(),
            (_, true, s) if s >= 3 => format!("more like this  x{s}"),
            (_, true, _) => "more like this".into(),
            _ => "less like this".into(),
        };
    }

    /// Seconds since the tap, while it still shows.
    pub fn age(&self) -> Option<f32> {
        self.at.map(|t| crate::clock::elapsed(t).as_secs_f32()).filter(|&t| t < LASTS)
    }

    pub fn moving(&self) -> bool {
        self.age().is_some()
    }

    /// Which thumb was given last.
    pub fn thumb(&self) -> bool {
        self.up
    }

    /// The `up` button's size, share of the answer's colour, and sideways shake at `t`.
    pub fn button(&self, up: bool, t: Option<f32>) -> (f32, f32, f32) {
        match t {
            Some(t) if up == self.up && self.calm => (1.0, fill(t), 0.0),
            Some(t) if up == self.up => (scale(up, t), fill(t), if up { 0.0 } else { shake(t) }),
            _ => (1.0, 0.0, 0.0),
        }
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

    /// Everything over the page: the ring, the page's glow or grey flash, the emoji, love's pop and the words.
    /// `from` is where each button is, up first; `page` is the player's.
    pub fn over(&mut self, p: &mut Painter, t: f32, from: [(f32, f32); 2], page: Rect) {
        let (cx, cy) = from[usize::from(!self.up)];
        let colour = accent(self.up);
        if !self.calm {
            self.page(p, t, page);
            let q = ((t - 0.03) / 0.45).clamp(0.0, 1.0);
            if q < 1.0 {
                // Kept inside the button's own half of the gap so it never crosses the other thumb.
                let room = 0.5 * (from[1].0 - from[0].0).abs() - 0.5;
                let r = room * (0.7 + 0.3 * ease_out(q));
                let strength = if self.up { 170.0 } else { 110.0 };
                p.arc(cx, cy, r, 1.4 * (1.0 - q) + 0.4, 0.0, 1.0, fade(colour, (strength * (1.0 - q).powi(2)) as u32));
            }
            self.emoji(p, t, (cx, cy), page);
        }
        let a = (t / 0.12).min(1.0).min(((LASTS - 0.1 - t) / 0.5).clamp(0.0, 1.0));
        let st = Style::new(10.5, Weight::Semibold, fade(mix(colour, WHITE, 0.55), (a * 255.0) as u32));
        let rise = if self.calm { 0.0 } else { 8.0 * ease_out(t / LASTS) };
        let w = p.text_width(st, &self.label);
        let mid = (from[0].0 + from[1].0) * 0.5;
        let lift = if self.calm {
            20.0
        } else if !self.up {
            40.0
        } else if self.love {
            92.0
        } else {
            84.0
        };
        let (x, base) = ((mid - w * 0.5).clamp(page.x + 8.0, page.x + page.w - w - 8.0), cy - lift - rise);
        let (px, py, pw, ph) = (x - 8.0, base - 12.5, w + 16.0, 17.0);
        p.glow(px, py + 2.0, pw, ph, ph * 0.5, 6.0, fade(rgb(0x000000), (a * 110.0) as u32));
        p.rect(px, py, pw, ph, ph * 0.5, fade(PILL, (a * 200.0) as u32));
        p.rim(0.6, fade(colour, (a * 70.0) as u32));
        p.text(x, base, st, &self.label);
    }

    /// A like lights the page's foot a moment; a dislike dims the page with a cool line under it.
    fn page(&self, p: &mut Painter, t: f32, r: Rect) {
        if self.up && t < 0.8 {
            let k = (PI * t / 0.8).sin() * (1.0 + 0.15 * (self.streak.min(5) - 1) as f32);
            p.glow(r.x + r.w * 0.15, r.y + r.h - 1.5, r.w * 0.7, 1.5, 0.75, 26.0, fade(WARM, (k * 48.0) as u32));
            p.glow(r.x + r.w * 0.3, r.y + r.h - 1.0, r.w * 0.4, 1.0, 0.5, 10.0, fade(WARM, (k * 40.0) as u32));
        } else if !self.up && t < 0.3 {
            let k = (PI * t / 0.3).sin();
            p.glow(r.x, r.y + r.h - 1.5, r.w, 1.5, 0.75, 22.0, fade(COOL, (k * 36.0) as u32));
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
        for b in &self.bits[..self.n] {
            let Some((x, y, s, a)) = place(b, t) else { continue };
            let (x, y) = (cx + x, cy + y);
            if self.have == 0 {
                let r = s * 0.22;
                p.rect(x - r, y - r, r * 2.0, r * 2.0, r, fade(accent(self.up), (a * 255.0) as u32));
                continue;
            }
            let tint = fade(mix(WHITE, rgb(0x9a9aae), (1.0 - b.depth) * 0.9), (a * 255.0) as u32);
            self.picture(p, usize::from(b.cell), (x - s * 0.5, y - s * 0.5, s, s), tint);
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
            self.picture(p, STREAK_CELL, (cx - s * 0.5, y - s * 0.5, s, s), fade(WHITE, (a * 255.0) as u32));
        }
        if self.love {
            let (mx, my) = (page.x + page.w * 0.5, page.y + page.h * 0.42);
            let s = 84.0 * spring(t, 0.0, 0.0, 18.0, 0.4);
            let a = ((LASTS - t) / 0.4).clamp(0.0, 1.0);
            self.picture(p, LOVE_CELL, (mx - s * 0.5, my - s * 0.5, s, s), fade(WHITE, (a * 255.0) as u32));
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
    fn picture(&self, p: &mut Painter, cell: usize, at: (f32, f32, f32, f32), tint: u32) {
        if !p.picture_cut(KEY, cut(cell), at, tint) {
            p.pictures.set(KEY, SHEET, SHEET, &self.sheet.rgba);
            p.picture_cut(KEY, cut(cell), at, tint);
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

    #[test]
    fn every_bit_is_gone_when_the_answer_ends_and_a_tap_fills_the_same_pool() {
        let mut c = Cheer::default();
        c.start(true, false, false, 7);
        let first = c.n;
        assert!((8..=MOST).contains(&first));
        assert!(c.bits[..c.n].iter().any(|b| place(b, 0.3).is_some()));
        assert!(c.bits[..c.n].iter().all(|b| place(b, LASTS).is_none() && place(b, -0.01).is_none()));
        let pool = c.bits.as_ptr();
        c.start(true, false, false, 8);
        c.start(true, false, false, 9);
        assert_eq!(c.streak, 3);
        assert!(c.n >= 12, "a streak throws more");
        assert_eq!(pool, c.bits.as_ptr(), "the pool is used again, not made anew");
        c.start(false, false, false, 10);
        assert_eq!((c.streak, c.label.as_str()), (1, "less like this"));
        assert!(c.bits[..c.n].iter().all(|b| b.path == Path::Fall));
        c.start(true, true, false, 11);
        assert_eq!((c.n, c.label.as_str()), (MOST, "love this"));
        c.start(true, false, true, 12);
        assert_eq!(c.n, 0, "reduce motion throws nothing");
        assert_eq!(c.button(true, Some(0.1)).0, 1.0);
    }

    #[test]
    fn a_dislike_lands_bounces_once_and_sinks() {
        let b = Bit { angle: 0.0, speed: 160.0, depth: 1.0, life: 1.0, ..Bit::default() };
        let ys: Vec<f32> = (0..100).map(|i| fall(&b, i as f32 * 0.01).1).collect();
        assert!(ys[3] < 0.0, "it hops first");
        assert!(ys[..40].iter().all(|&y| y <= 38.01), "it bounces off the floor before sinking");
        assert!(ys[99] > 38.0, "and ends below the floor, sinking");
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

    /// Frames of a like, a streak of five, a dislike and love, written to /tmp/cheer-frames.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn frames() {
        let (w, h, scale) = (360.0, 300.0, 2.0);
        std::fs::create_dir_all("/tmp/cheer-frames").unwrap();
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut r = sugar_ui::Renderer::offscreen((w * scale) as u32, (h * scale) as u32).expect("a software GPU");
        for (name, up, love, taps) in [
            ("like", true, false, 1),
            ("streak", true, false, 5),
            ("dislike", false, false, 1),
            ("love", true, true, 1),
        ] {
            let mut c = Cheer::default();
            for n in 0..taps {
                c.start(up, love, false, 40 + n);
            }
            for t in [0.04, 0.1, 0.2, 0.35, 0.6, 0.9, 1.2] {
                p.begin(scale);
                let page = Rect::new(0.0, 0.0, w, h);
                p.rect(0.0, 0.0, w, h, 0.0, rgb(0x1a1626));
                let from = [(w * 0.5 - 10.0, h * 0.75), (w * 0.5 + 10.0, h * 0.75)];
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
                c.over(&mut p, t, from, page);
                let ground = p.ground();
                r.render(&mut p, ground);
                r.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for b in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[b[2], b[1], b[0]]);
                        }
                    }
                    std::fs::write(format!("/tmp/cheer-frames/{name}-{:04}.ppm", (t * 1000.0) as u32), out).unwrap();
                });
            }
        }
    }
}
