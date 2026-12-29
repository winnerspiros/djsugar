//! Which thumb the song playing holds on Flow, and how strongly, kept on the buttons: a ring, a filled glow, a
//! breathing halo for levels 1 to 3, with pips counting it. A press ripples and fills the pips one by one, a word
//! ("Like · 2") rises and fades over the pair, and a thumb taken back drains away.

use std::time::Instant;

use sugar_ui::Painter;

use super::glass::{WHITE, mix};
use crate::sugar::fade;

/// How long the ripple of a press runs, each pip takes to fill, and a let-off level takes to drain.
const RIPPLE: f32 = 0.45;
const PIP: f32 = 0.07;
const DRAIN: f32 = 0.32;
/// How long the mark takes to grow or shrink to its new level's size.
const RESIZE: f32 = 0.28;
/// How long the word over the buttons shows, and how long a level 3 halo breathes before it holds still.
const WORD: f32 = 1.6;
const BREATHE: f32 = 4.0;

/// The words shown, made once: like 1 to 3, dislike 1 to 3, then taken back.
const WORDS: [&str; 8] = [
    "Like \u{b7} 1",
    "Like \u{b7} 2",
    "Like \u{b7} 3",
    "Dislike \u{b7} 1",
    "Dislike \u{b7} 2",
    "Dislike \u{b7} 3",
    "Like taken back",
    "Dislike taken back",
];

/// A like's green and a dislike's red, at full strength: a level takes as much of it as its `tint`.
pub fn hue(up: bool) -> u32 {
    if up { sugar_ui::rgb(0x2fd46a) } else { sugar_ui::rgb(0xff3b4a) }
}

/// How a level is drawn: the glow's reach and strength, the ring's width and strength, how much of the
/// thumb's colour the mark takes and its size against plain, and whether its halo breathes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub glow: (f32, u32),
    pub ring: (f32, u32),
    pub tint: f32,
    pub size: f32,
    pub halo: bool,
}

/// The look of `level`, 0 for none.
pub const fn look(level: u8) -> Look {
    match level {
        0 => Look { glow: (0.0, 0), ring: (0.0, 0), tint: 0.0, size: 1.0, halo: false },
        1 => Look { glow: (9.0, 40), ring: (1.1, 190), tint: 0.4, size: 1.14, halo: false },
        2 => Look { glow: (13.0, 100), ring: (1.8, 230), tint: 0.85, size: 1.3, halo: false },
        _ => Look { glow: (17.0, 150), ring: (2.3, 255), tint: 1.0, size: 1.46, halo: true },
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rating {
    /// The thumb held (up or down) and its level, and the song it was given to.
    now: Option<(bool, u8)>,
    song: u64,
    /// When it last changed, and what it was before: drained away on its own button.
    at: Option<Instant>,
    was: Option<(bool, u8)>,
    /// What it held just before the last change, whichever it was: the mark resizes from there.
    before: Option<(bool, u8)>,
    /// The word shown over the buttons, an index of `WORDS`.
    word: Option<u8>,
}

impl Rating {
    /// The level the `up` thumb holds for `song`: 0 to 3.
    pub fn level(&self, up: bool, song: u64) -> u8 {
        match self.now {
            Some((u, l)) if u == up && self.song == song => l,
            _ => 0,
        }
    }

    /// A tap on the `up` thumb: the first gives level 1, each again one more, and one past 3 takes it back.
    /// What it holds now is returned, 0 for none.
    pub fn tap(&mut self, up: bool, song: u64) -> u8 {
        let next = (self.level(up, song) + 1) % 4;
        self.set(up, next, song);
        next
    }

    /// Sets the `up` thumb to `level` (0 takes it back); the other thumb lets go.
    pub fn set(&mut self, up: bool, level: u8, song: u64) {
        let level = level.min(3);
        let before = self.now.filter(|_| self.song == song);
        self.was = before.filter(|&(u, l)| u != up || l > level);
        self.before = before;
        self.now = (level > 0).then_some((up, level));
        self.song = song;
        self.at = Some(crate::clock::now());
        let side = if up { 0 } else { 1 };
        self.word = Some(if level == 0 { 6 + side } else { side * 3 + level - 1 });
    }

    fn age(&self) -> f32 {
        self.at.map_or(f32::MAX, |t| crate::clock::elapsed(t).as_secs_f32())
    }

    /// Whether something of it still moves, for the frame clock: a level 3 halo breathes a while, then holds.
    pub fn moving(&self, calm: bool) -> bool {
        let t = self.age();
        let breathing = !calm && self.now.is_some_and(|n| n.1 == 3) && t < BREATHE;
        t < WORD || breathing
    }

    /// The mark's colour and size for the `up` thumb, against `lit`, its plain colour. The size is the
    /// level's, eased over from the last level's after a tap; reduce motion (`calm`) steps it at once.
    pub fn mark(&self, up: bool, song: u64, lit: u32, calm: bool) -> (u32, f32) {
        let tone = |level: u8| {
            let l = look(level);
            let c = mix(lit, hue(up), l.tint);
            (if l.halo { mix(c, WHITE, 0.12) } else { c }, l.size)
        };
        let (c, size) = tone(self.level(up, song));
        let (was, from) = tone(self.before.filter(|b| b.0 == up && self.song == song).map_or(0, |b| b.1));
        let k = if calm { 1.0 } else { ease_out(self.age() / RESIZE) };
        (mix(was, c, k), from + (size - from) * k)
    }

    /// What goes under the `up` thumb at `(cx, cy)`: its glow, ring, halo, the press's ripple and the pips
    /// below; a level let off drains. `calm` (reduce motion) keeps colours and pips but nothing moves.
    pub fn under(&self, p: &mut Painter, up: bool, song: u64, (cx, cy): (f32, f32), calm: bool) {
        let t = self.age();
        let level = self.level(up, song);
        let colour = hue(up);
        let mine = self.now.is_some_and(|n| n.0 == up) && self.song == song;
        // What was given before, drained away: shrinking and fading.
        if let Some((u, l)) = self.was.filter(|w| w.0 == up && self.song == song)
            && t < DRAIN
            && !calm
        {
            let k = 1.0 - t / DRAIN;
            let was = look(l);
            p.disc(cx, cy, was.glow.0 * k, fade(hue(u), (was.glow.1 as f32 * k) as u32), fade(hue(u), 0));
            p.arc(cx, cy, 9.0 * (0.6 + 0.4 * k), was.ring.0, 0.0, 1.0, fade(hue(u), (was.ring.1 as f32 * k) as u32));
        }
        if level > 0 {
            let l = look(level);
            // Each level grows in over its press; the halo breathes, then holds at its middle.
            let grow = if calm || !mine { 1.0 } else { ease_out(t / 0.18) };
            let breath = if l.halo && !calm && t < BREATHE { (t * std::f32::consts::TAU * 1.2).sin() } else { 0.0 };
            if l.halo {
                let r = 13.0 + 2.0 * breath;
                p.disc(cx, cy, r * grow, fade(colour, (70.0 + 30.0 * breath) as u32), fade(colour, 0));
                p.arc(cx, cy, 11.5 + 1.2 * breath, 1.0, 0.0, 1.0, fade(colour, (110.0 + 50.0 * breath) as u32));
            }
            p.disc(cx, cy, l.glow.0 * grow, fade(colour, l.glow.1), fade(colour, 0));
            p.arc(cx, cy, 8.5, l.ring.0, 0.0, grow, fade(colour, l.ring.1));
        }
        // The ripple of the press on the button pressed.
        if self.at.is_some() && t < RIPPLE && !calm && (mine || self.was.is_some_and(|w| w.0 == up)) && level > 0 {
            let k = t / RIPPLE;
            p.arc(
                cx,
                cy,
                9.0 + 12.0 * ease_out(k),
                1.4 * (1.0 - k) + 0.3,
                0.0,
                1.0,
                fade(colour, (200.0 * (1.0 - k)) as u32),
            );
        }
        // Three pips under: as many filled as the level, filling one after another on a press.
        let pip = self.pip(up, song);
        let drained = self.was.filter(|w| w.0 == up && self.song == song && t < DRAIN).map_or(0, |w| w.1);
        for i in 0..3u8 {
            let x = cx - 4.0 + 4.0 * f32::from(i);
            let y = cy + 10.0;
            let on = i < level;
            let fill = if !on {
                if i < drained && !calm { 1.0 - t / DRAIN } else { 0.0 }
            } else if calm || !mine {
                1.0
            } else {
                ((t - PIP * f32::from(i)) / PIP).clamp(0.0, 1.0)
            };
            p.rect(x - 1.0, y - 1.0, 2.0, 2.0, 1.0, fade(WHITE, 46));
            if fill > 0.0 {
                let r = 1.0 + 0.35 * fill * (1.0 - fill) * 4.0 * f32::from(u8::from(!calm));
                p.rect(x - r, y - r, r * 2.0, r * 2.0, r, fade(pip, (255.0 * fill) as u32));
            }
        }
    }

    /// The colour of the `up` thumb's lit pips: its green or red, stronger with each level.
    pub fn pip(&self, up: bool, song: u64) -> u32 {
        let level = self.level(up, song).max(self.was.filter(|w| w.0 == up).map_or(0, |w| w.1));
        mix(sugar_ui::rgb(0xd8d0ff), hue(up), 0.35 + 0.65 * look(level).tint)
    }

    /// The word over the pair of buttons centred on `cx`, its foot at `y`: rising in, then fading.
    pub fn word(&self, p: &mut Painter, (cx, y): (f32, f32), calm: bool) {
        let Some(w) = self.word else { return };
        let t = self.age();
        if t >= WORD {
            return;
        }
        let a = (t / 0.12).min(1.0).min((WORD - t) / 0.5).clamp(0.0, 1.0);
        let rise = if calm { 0.0 } else { 4.0 * (1.0 - ease_out(t / 0.3)) };
        let up = w < 3 || w == 6;
        let text = WORDS[usize::from(w)];
        let st =
            sugar_ui::Style::new(10.0, sugar_ui::Weight::Semibold, fade(mix(WHITE, hue(up), 0.45), (255.0 * a) as u32));
        let tw = p.text_width(st, text);
        p.rect(
            cx - tw * 0.5 - 6.0,
            y - 11.0 + rise,
            tw + 12.0,
            15.0,
            7.5,
            fade(sugar_ui::rgb(0x120e1c), (150.0 * a) as u32),
        );
        p.text(cx - tw * 0.5, y + rise, st, text);
    }
}

fn ease_out(k: f32) -> f32 {
    1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taps_step_through_the_three_levels_and_back_to_none() {
        let mut r = Rating::default();
        assert_eq!(r.level(true, 1), 0);
        assert_eq!(r.tap(true, 1), 1);
        assert_eq!(r.tap(true, 1), 2);
        assert_eq!(r.tap(true, 1), 3);
        assert_eq!((r.level(true, 1), r.level(false, 1)), (3, 0));
        assert_eq!(r.tap(true, 1), 0, "one past 3 takes it back");
        assert_eq!(r.level(true, 1), 0);
        assert_eq!(r.was, Some((true, 3)), "what was taken back drains");
        assert_eq!(WORDS[usize::from(r.word.unwrap())], "Like taken back");
    }

    #[test]
    fn each_level_is_set_and_named() {
        for up in [true, false] {
            for l in 1..=3 {
                let mut r = Rating::default();
                r.set(up, l, 9);
                assert_eq!(r.level(up, 9), l);
                assert_eq!(r.level(!up, 9), 0);
                let word = WORDS[usize::from(r.word.unwrap())];
                assert_eq!(word, format!("{} \u{b7} {l}", if up { "Like" } else { "Dislike" }));
            }
        }
    }

    #[test]
    fn switching_thumbs_lets_the_other_go_and_a_new_song_starts_clean() {
        let mut r = Rating::default();
        r.set(true, 2, 5);
        assert_eq!(r.tap(false, 5), 1);
        assert_eq!((r.level(true, 5), r.level(false, 5)), (0, 1));
        assert_eq!(r.was, Some((true, 2)), "the like drains on its own button");
        assert_eq!(r.level(false, 6), 0, "another song holds nothing");
        assert_eq!(r.tap(false, 6), 1, "and its first tap is level 1");
        r.set(false, 3, 6);
        r.set(false, 2, 6);
        assert_eq!((r.level(false, 6), r.was), (2, Some((false, 3))));
    }

    #[test]
    fn three_taps_grow_the_mark_and_it_stays_after_the_finger_lifts() {
        let mut r = Rating::default();
        let mut last = r.mark(true, 1, 0, false).1;
        for want in 1..=3u8 {
            assert_eq!(r.tap(true, 1), want);
            r.at = r.at.map(|t| t - std::time::Duration::from_millis(14));
            let early = r.mark(true, 1, 0, false).1;
            assert!(early > last - 1e-4 && early < look(want).size, "it eases up: {early}");
            r.at = r.at.map(|t| t - std::time::Duration::from_secs(2));
            let mut sizes = Vec::new();
            for f in 0..600u64 {
                r.at = r.at.map(|t| t - std::time::Duration::from_millis(f % 2 * 16));
                sizes.push(r.mark(true, 1, 0, false).1);
            }
            assert!(sizes.iter().all(|&k| (k - look(want).size).abs() < 1e-4), "level {want} holds its size");
            assert!(sizes[0] > last, "each level bigger than the last");
            assert_eq!(r.level(true, 1), want, "and the level stays");
            last = sizes[0];
        }
        assert_eq!(r.mark(true, 1, 0, true).1, look(3).size, "reduce motion steps at once");
        assert!([0, 1, 2, 3].map(|l| look(l).size).windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn like_is_green_dislike_red_and_each_level_stronger() {
        // Colours are stored byte-swapped (`sugar_ui::rgb`): red is the low byte.
        let rgb = |c: u32| ((c & 255) as i32, (c >> 8 & 255) as i32, (c >> 16 & 255) as i32);
        let lit = sugar_ui::rgb(0xd8d0ff);
        for up in [true, false] {
            let mut r = Rating::default();
            let mut last = (0, 0);
            for l in 1..=3u8 {
                r.set(up, l, 1);
                r.at = r.at.map(|t| t - std::time::Duration::from_secs(5));
                for c in [r.mark(up, 1, lit, false).0, r.pip(up, 1)] {
                    let (cr, cg, cb) = rgb(c);
                    let lead = if up { cg - cr.max(cb) } else { cr - cg.max(cb) };
                    assert!(lead > 0, "level {l} of {up} wears its colour: {cr} {cg} {cb}");
                }
                let lead = |c: u32| {
                    let (cr, cg, cb) = rgb(c);
                    if up { cg - cr.max(cb) } else { cr - cg.max(cb) }
                };
                let now = (lead(r.mark(up, 1, lit, false).0), lead(r.pip(up, 1)));
                assert!(now.0 > last.0 && now.1 > last.1, "level {l} stronger: {now:?} {last:?}");
                last = now;
            }
        }
        let mut r = Rating::default();
        assert_eq!(r.mark(true, 1, lit, false).0, lit, "unrated stays plain");
        r.set(true, 3, 1);
        r.at = r.at.map(|t| t - std::time::Duration::from_secs(5));
        r.set(false, 1, 1);
        r.at = r.at.map(|t| t - std::time::Duration::from_millis(30));
        let (cr, cg, _) = rgb(r.mark(true, 1, lit, false).0);
        assert!(cg > cr, "a like switched off fades from its green");
    }

    #[test]
    fn the_three_levels_and_none_look_different() {
        let looks = [0, 1, 2, 3].map(look);
        for i in 0..4 {
            for j in i + 1..4 {
                assert_ne!(looks[i], looks[j]);
            }
        }
        assert!(looks.windows(2).all(|w| w[0].glow.1 < w[1].glow.1 && w[0].tint < w[1].tint), "each level stronger");
        assert!(looks[3].halo && !looks[2].halo);
    }

    /// Draws one thumb at `level` long after its press, and gives the frame's fingerprint.
    fn drawn(p: &mut Painter, up: bool, level: u8) -> u64 {
        let mut r = Rating::default();
        if level > 0 {
            r.set(up, level, 1);
        }
        r.at = r.at.map(|_| crate::clock::now() - std::time::Duration::from_secs(10));
        p.begin(1.0);
        r.under(p, up, 1, (50.0, 50.0), true);
        let (c, k) = r.mark(up, 1, sugar_ui::rgb(0xd8d0ff), true);
        super::super::glass::mark(p, super::super::glass::Mark::ThumbUp, (50.0, 50.0), 4.5 * k, c);
        p.fingerprint(0)
    }

    #[test]
    fn every_level_draws_its_own_picture_in_the_frame_budget() {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        for up in [true, false] {
            let prints = [0, 1, 2, 3].map(|l| drawn(&mut p, up, l));
            for i in 0..4 {
                for j in i + 1..4 {
                    assert_ne!(prints[i], prints[j], "levels {i} and {j} look alike");
                }
            }
        }
        // Both buttons with a press, the drain and the word in flight: well under an eighth of a 120 Hz frame.
        let mut r = Rating::default();
        r.set(true, 2, 1);
        r.set(false, 3, 1);
        let start = Instant::now();
        for _ in 0..200 {
            p.begin(1.0);
            r.under(&mut p, true, 1, (40.0, 50.0), false);
            r.under(&mut p, false, 1, (60.0, 50.0), false);
            r.word(&mut p, (50.0, 30.0), false);
        }
        let each = start.elapsed().as_secs_f64() / 200.0;
        assert!(each < 0.001, "{:.0} µs a frame", each * 1e6);
    }

    /// The six levels and none, written to /tmp/rating.ppm to look at.
    #[test]
    #[ignore = "writes a picture to look at"]
    fn picture() {
        let (w, h, scale) = (360.0, 120.0, 3.0);
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut gpu = sugar_ui::Renderer::offscreen((w * scale) as u32, (h * scale) as u32).expect("a software GPU");
        p.begin(scale);
        p.rect(0.0, 0.0, w, h, 0.0, sugar_ui::rgb(0x1a1626));
        for (n, (up, l)) in
            [(true, 0), (true, 1), (true, 2), (true, 3), (false, 1), (false, 2), (false, 3)].into_iter().enumerate()
        {
            let mut r = Rating::default();
            if l > 0 {
                r.set(up, l, 1);
                r.at = r.at.map(|_| crate::clock::now() - std::time::Duration::from_secs(10));
            }
            let c = (30.0 + 50.0 * n as f32, 60.0);
            r.under(&mut p, up, 1, c, true);
            let (col, k) = r.mark(up, 1, sugar_ui::rgb(0xd8d0ff), true);
            let m = if up { super::super::glass::Mark::ThumbUp } else { super::super::glass::Mark::ThumbDown };
            super::super::glass::mark(&mut p, m, c, 4.5 * k, col);
        }
        let mut r = Rating::default();
        r.set(true, 2, 1);
        r.at = r.at.map(|_| crate::clock::now() - std::time::Duration::from_millis(200));
        r.word(&mut p, (180.0, 25.0), true);
        let ground = p.ground();
        gpu.render(&mut p, ground);
        gpu.read(|px| {
            let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
            for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                for b in row[..px.width as usize * 4].chunks(4) {
                    out.extend_from_slice(&[b[2], b[1], b[0]]);
                }
            }
            std::fs::write("/tmp/rating.ppm", out).unwrap();
        });
    }
}
