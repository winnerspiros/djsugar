//! How two music videos are laid together through a mix, as a VJ would: the treatment of each transition is
//! picked from the plan and the clips, and every hit (flash, zoom, glitch, colour) follows what the DJ does to
//! the sound, on its beats.

use crate::flow::Kind;
use crate::flow::fx::Family;
use sugar_ui::Vj;

/// The Video blend style setting: every look, fades only, or the videos left as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Auto,
    Clean,
    Off,
}

impl Style {
    pub fn of(n: u8) -> Self {
        match n {
            1 => Self::Clean,
            2 => Self::Off,
            _ => Self::Auto,
        }
    }
}

/// How a transition lays the next video over the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Treatment {
    Fade,
    Luma,
    Add,
    Screen,
    Multiply,
    Wipe,
    Radial,
    Diagonal,
    Bars,
    Split,
    Pip,
    Cut,
}

impl Treatment {
    const ALL: [Self; 12] = [
        Self::Fade,
        Self::Luma,
        Self::Add,
        Self::Screen,
        Self::Multiply,
        Self::Wipe,
        Self::Radial,
        Self::Diagonal,
        Self::Bars,
        Self::Split,
        Self::Pip,
        Self::Cut,
    ];

    fn mode(self) -> u8 {
        match self {
            Self::Fade | Self::Cut => sugar_ui::VJ_FADE,
            Self::Luma => sugar_ui::VJ_LUMA,
            Self::Add => sugar_ui::VJ_ADD,
            Self::Screen => sugar_ui::VJ_SCREEN,
            Self::Multiply => sugar_ui::VJ_MULTIPLY,
            Self::Wipe => sugar_ui::VJ_WIPE,
            Self::Radial => sugar_ui::VJ_RADIAL,
            Self::Diagonal => sugar_ui::VJ_DIAGONAL,
            Self::Bars => sugar_ui::VJ_BARS,
            Self::Split => sugar_ui::VJ_SPLIT,
            Self::Pip => sugar_ui::VJ_PIP,
        }
    }
}

/// How a clip looks, from a few of its frames' pixels: mean brightness and how much it changes, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub bright: f32,
    pub motion: f32,
}

impl Default for Clip {
    fn default() -> Self {
        Self { bright: 0.4, motion: 0.3 }
    }
}

/// A coarse grid of a frame's brightness, to tell a clip's light and motion from cheaply.
pub const GRID: usize = 48;

/// The brightness of `GRID` points spread over a frame's brightness plane; none for a frame kept on the GPU.
pub fn sample(luma: &[u8], stride: usize, (w, h): (usize, usize), deep: bool, out: &mut [u8; GRID]) -> bool {
    let step = if deep { 2 } else { 1 };
    if w < 8 || h < 8 || luma.len() < stride * h {
        return false;
    }
    for (n, o) in out.iter_mut().enumerate() {
        let (x, y) = ((n % 8) * w / 8 + w / 16, (n / 8) * h / 6 + h / 12);
        // The high byte of a 16-bit sample, little-endian, is its top bits.
        *o = luma.get(y * stride + x * step + step - 1).copied().unwrap_or(0);
    }
    true
}

impl Clip {
    /// Moves the clip's measure on by a new grid after `was`.
    pub fn seen(&mut self, grid: &[u8; GRID], was: &[u8; GRID]) {
        let mean = grid.iter().map(|&v| f32::from(v)).sum::<f32>() / (GRID as f32 * 255.0);
        let moved = grid.iter().zip(was).map(|(&a, &b)| f32::from(a.abs_diff(b))).sum::<f32>() / (GRID as f32 * 64.0);
        self.bright += (mean - self.bright) * 0.1;
        self.motion += (moved.min(1.0) - self.motion) * 0.1;
    }
}

/// What a mix does to the sound now, as the video should follow it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hear {
    /// How much of the next song is let through, 0 to 1; none with no mix on.
    pub share: Option<f32>,
    /// The Flow plan's kind and bars, if a plan runs the mix.
    pub kind: Option<Kind>,
    pub bars: f64,
    /// Beats into the song heard most, from its grid; none without one.
    pub beat: Option<f64>,
    /// The filter swept, 0 open to 1 all the way either way.
    pub filter: f32,
    /// The echo or reverb sent, 0 to 1.
    pub echo: f32,
    /// A loop roll in beats, 0 none.
    pub roll: f64,
    pub scratch: bool,
    /// A brake or spinback stops the outgoing song.
    pub brake: bool,
    /// The effect families Flow plays now and how much of each, 0 to 1; layered moves combine their looks.
    pub look: [Option<(Family, f32)>; crate::flow::compose::LOOKS],
    /// How loud the music hits now, 0 to 1.
    pub peak: f32,
}

/// Bars a mix must run before a split or a small picture suits it.
const LONG: f64 = 16.0;
/// Flashes kept to at most this many a second, whatever the music, for photosensitive eyes.
pub const FLASHES: usize = 3;

/// The features a treatment is scored on: what the plan does and what the two clips look like.
fn features(kind: Option<Kind>, bars: f64, a: Clip, b: Clip) -> [f32; 7] {
    let cut = matches!(kind, Some(Kind::DropCut | Kind::PowerCut | Kind::Brake | Kind::Spinback | Kind::RollBuild));
    let long = (bars / LONG).min(2.0) as f32 * 0.5;
    let fx = matches!(kind, Some(Kind::FilterExit | Kind::EchoOut | Kind::LoopBridge));
    let drums = matches!(kind, Some(Kind::DrumBridge | Kind::LongBlend | Kind::VocalHandoff));
    [
        f32::from(u8::from(cut)),
        long,
        f32::from(u8::from(fx)),
        f32::from(u8::from(drums)),
        b.bright - a.bright,
        (a.motion + b.motion) * 0.5,
        1.0 - (a.bright + b.bright),
    ]
}

/// Each treatment's weight on each feature: candidates to learn on, starting from what suits by eye.
fn weights(t: Treatment) -> [f32; 7] {
    match t {
        Treatment::Fade => [-1.0, 0.1, 0.1, 0.2, 0.0, -0.2, 0.0],
        Treatment::Cut => [2.0, -1.0, -0.5, -0.5, 0.0, 0.2, 0.0],
        Treatment::Luma => [-0.6, 0.3, 0.2, 0.1, 0.8, 0.0, 0.2],
        Treatment::Add => [-0.5, 0.2, 0.3, 0.1, 0.0, 0.5, 0.4],
        Treatment::Screen => [-0.5, 0.2, 0.2, 0.2, 0.0, 0.3, 0.6],
        Treatment::Multiply => [-0.8, 0.1, 0.4, 0.0, -0.4, -0.2, -0.6],
        Treatment::Wipe => [-0.2, -0.1, 0.0, 0.3, 0.0, 0.4, 0.0],
        Treatment::Radial => [-0.2, 0.0, 0.3, 0.1, 0.2, 0.3, 0.0],
        Treatment::Diagonal => [-0.2, -0.1, 0.0, 0.3, 0.0, 0.3, 0.0],
        Treatment::Bars => [0.3, -0.2, 0.0, 0.4, 0.0, 0.5, 0.0],
        Treatment::Split => [-1.0, 0.9, -0.2, 0.4, 0.0, 0.0, 0.0],
        Treatment::Pip => [-1.0, 0.8, 0.0, 0.3, 0.0, -0.2, 0.0],
    }
}

/// The treatment for a transition: the best scored, with the pair's seed breaking near ties so sets vary.
pub fn pick(kind: Option<Kind>, bars: f64, a: Clip, b: Clip, seed: u64) -> Treatment {
    let f = features(kind, bars, a, b);
    let long = bars >= LONG;
    let mut best = (Treatment::Fade, f32::MIN);
    for (n, t) in Treatment::ALL.into_iter().enumerate() {
        if matches!(t, Treatment::Split | Treatment::Pip) && !long {
            continue;
        }
        let jitter = ((seed.rotate_left(n as u32 * 5) >> 40) & 0xff) as f32 / 255.0 * 0.35;
        let score = weights(t).iter().zip(f).map(|(w, x)| w * x).sum::<f32>() + jitter;
        if score > best.1 {
            best = (t, score);
        }
    }
    best.0
}

/// Lays the videos through mixes and keeps the hits within what eyes can take.
#[derive(Debug)]
pub struct Director {
    /// The treatment of the mix under way, and the pair it was picked for.
    now: Option<(u64, Treatment)>,
    /// When the last flashes went off, in seconds, newest last.
    flashes: Vec<f64>,
    /// The beat a flash or kick was last struck on, so each beat strikes once.
    struck: i64,
    /// Seconds of the flash and the hit last struck, and its seed.
    hit: (f64, f64, u8),
    /// Whether the next song was let through more than half at the last look, to see the cut.
    over: bool,
    /// The loudness heard, eased, to tell a kick from the level under it.
    level: f32,
}

impl Default for Director {
    fn default() -> Self {
        let never = f64::NEG_INFINITY;
        Self { now: None, flashes: Vec::new(), struck: i64::MIN, hit: (never, never, 0), over: false, level: 0.0 }
    }
}

impl Director {
    /// Forgets the mix's treatment, for the next to pick its own.
    pub fn done(&mut self) {
        self.now = None;
    }

    fn flash_allowed(&mut self, at: f64) -> bool {
        self.flashes.retain(|&t| at - t < 1.0);
        let spaced = self.flashes.last().is_none_or(|&t| at - t >= 1.0 / FLASHES as f64);
        if self.flashes.len() < FLASHES && spaced {
            self.flashes.push(at);
            return true;
        }
        false
    }

    /// The look of the video at `at` seconds for what is heard, the clips as `clips` (last, next) and the pair's
    /// `seed`; none leaves the video drawn as it always was.
    pub fn look(&mut self, h: &Hear, style: Style, calm: bool, clips: [Clip; 2], seed: u64, at: f64) -> Option<Vj> {
        if style == Style::Off {
            self.done();
            return None;
        }
        let mut vj = Vj { mode: sugar_ui::VJ_ALONE, ..Vj::default() };
        let beat = h.beat.unwrap_or(at * 2.0);
        let phase = beat.rem_euclid(1.0) as f32;
        let n = beat.floor() as i64;
        let kick = h.peak - self.level;
        self.level += (h.peak - self.level) * 0.05;
        if let Some(share) = h.share {
            let t = match self.now {
                Some((s, t)) if s == seed => t,
                _ => {
                    let t = if style == Style::Clean {
                        Treatment::Fade
                    } else {
                        pick(h.kind, h.bars, clips[0], clips[1], seed)
                    };
                    crate::log::note(&format!("video flow: {t:?} for this mix"));
                    self.now = Some((seed, t));
                    t
                }
            };
            vj.mode = t.mode();
            let share = share.clamp(0.0, 1.0);
            vj.amount = match t {
                // Cuts land whole on the beat the sound does.
                Treatment::Cut => f32::from(u8::from(share >= 0.5)),
                // The bars turn over one a beat, so the picture keeps time.
                Treatment::Bars => ((share * 8.0).floor() / 8.0).max(if share > 0.99 { 1.0 } else { 0.0 }),
                _ => share,
            };
            let over = share >= 0.5;
            if over
                && !self.over
                && style == Style::Auto
                && !calm
                && (t == Treatment::Cut || h.kind.is_some_and(|k| k == Kind::DropCut))
                && self.flash_allowed(at)
            {
                self.hit.0 = at;
            }
            self.over = over;
        } else {
            self.done();
            self.over = false;
        }
        if style == Style::Clean {
            return Some(vj);
        }
        // Colour turns with the filter swept, trails with the echo, glitches with rolls and scratches.
        vj.hue = (h.filter * 0.35).clamp(0.0, 0.5);
        vj.ghost = h.echo.clamp(0.0, 1.0);
        if h.scratch || h.roll > 0.0 {
            vj.glitch = if h.scratch { 0.8 } else { (1.0 / h.roll.max(0.125)).min(4.0) as f32 * 0.2 };
            vj.seed = ((beat * 4.0).floor() as i64 & 3) as u8;
        }
        // An effect's look: a wash or echo ghosts, a sweep turns the colour, a crush or stutter glitches.
        for &(f, v) in h.look.iter().flatten() {
            let v = v.clamp(0.0, 1.0);
            match f {
                Family::Wash | Family::Delay => vj.ghost = vj.ghost.max(v),
                Family::Swirl | Family::Motion | Family::Pitch => vj.hue = vj.hue.max(v * 0.5),
                Family::Crush | Family::Chop | Family::Stutter | Family::Noise => {
                    vj.glitch = vj.glitch.max(v * 0.6);
                    vj.seed = ((beat * 4.0).floor() as i64 & 3) as u8;
                }
                Family::Stop => vj.ghost = vj.ghost.max(0.5),
            }
        }
        if calm {
            return Some(vj);
        }
        // A hard hit on a beat pushes the picture in, a little, and fades back over the beat.
        if n != self.struck && phase < 0.25 && kick > 0.12 {
            self.struck = n;
            self.hit.1 = at;
            self.hit.2 = (n & 3) as u8;
        }
        let since = (at - self.hit.1) as f32;
        if since < 0.4 {
            let k = (1.0 - since / 0.4).powi(2);
            vj.zoom = k * 0.5;
            vj.shake = if h.brake { 0.0 } else { k * 0.3 };
            vj.seed = vj.seed.max(self.hit.2);
        }
        let flashed = (at - self.hit.0) as f32;
        if flashed < 0.25 {
            vj.flash = (1.0 - flashed / 0.25) * 0.8;
        }
        Some(vj)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(share: f32) -> Hear {
        Hear { share: Some(share), kind: Some(Kind::DropCut), bars: 8.0, beat: Some(0.0), ..Hear::default() }
    }

    #[test]
    fn flashes_never_come_more_than_three_a_second() {
        let mut d = Director::default();
        let mut n = 0;
        for k in 0..200 {
            let at = f64::from(k) * 0.01;
            if d.flash_allowed(at) {
                n += 1;
            }
        }
        assert!(n <= 2 * FLASHES, "{n} flashes in two seconds");
        let at: Vec<f64> = d.flashes.clone();
        assert!(at.windows(2).all(|w| w[1] - w[0] >= 1.0 / 3.0 - 1e-9), "spaced: {at:?}");
    }

    #[test]
    fn a_drop_cut_cuts_on_the_beat_and_flashes_once_but_not_with_reduce_motion() {
        let mut d = Director::default();
        let seed = 7;
        let before = d.look(&mix(0.0), Style::Auto, false, [Clip::default(); 2], seed, 0.0).unwrap();
        assert_eq!(before.amount, 0.0);
        let after = d.look(&mix(1.0), Style::Auto, false, [Clip::default(); 2], seed, 0.1).unwrap();
        assert!(after.flash > 0.5, "the drop flashes: {after:?}");
        let mut calm = Director::default();
        calm.look(&mix(0.0), Style::Auto, true, [Clip::default(); 2], seed, 0.0);
        let c = calm.look(&mix(1.0), Style::Auto, true, [Clip::default(); 2], seed, 0.1).unwrap();
        assert!(c.flash == 0.0 && c.shake == 0.0 && c.zoom == 0.0, "Reduce motion: no hits, {c:?}");
    }

    #[test]
    fn clean_fades_only_and_off_leaves_the_video_alone() {
        let mut d = Director::default();
        let h = Hear { filter: 1.0, echo: 1.0, scratch: true, ..mix(0.4) };
        let v = d.look(&h, Style::Clean, false, [Clip::default(); 2], 1, 0.0).unwrap();
        assert_eq!((v.mode, v.hue, v.glitch, v.flash), (sugar_ui::VJ_FADE, 0.0, 0.0, 0.0));
        assert!(d.look(&h, Style::Off, false, [Clip::default(); 2], 1, 0.0).is_none());
    }

    #[test]
    fn splits_and_small_pictures_only_for_long_blends_and_cuts_for_cut_plans() {
        let c = Clip::default();
        for seed in 1..64u64 {
            let short = pick(Some(Kind::LongBlend), 8.0, c, c, seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            assert!(!matches!(short, Treatment::Split | Treatment::Pip), "{short:?}");
            assert_eq!(pick(Some(Kind::DropCut), 4.0, c, c, seed), Treatment::Cut);
        }
    }

    #[test]
    fn a_clip_measure_follows_its_light_and_motion() {
        let mut c = Clip::default();
        let (dark, bright) = ([0u8; GRID], [255u8; GRID]);
        for n in 0..60 {
            c.seen(if n % 2 == 0 { &bright } else { &dark }, if n % 2 == 0 { &dark } else { &bright });
        }
        assert!(c.motion > 0.9, "{c:?}");
        let mut g = [0u8; GRID];
        assert!(sample(&[200; 64 * 36], 64, (64, 36), false, &mut g) && g.iter().all(|&v| v == 200));
    }
}
