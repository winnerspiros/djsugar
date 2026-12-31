//! Create's design system, "candy on licorice": plum-black grounds that step up in light, one pink accent, and
//! sprinkle colours only where the music is. Its spacing, sizes, radii, type, colours and motion are here; its marks
//! are in `style_icons`, its controls in `style_controls`, what a roll, rack or song is drawn with in `style_canvas`.

use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_ui::{Style, Weight, rgb};

pub use super::style_controls::*;
pub use super::style_icons::{Icon, icon};
use crate::state::{State, Target};

/// The spacing scale: every gap and inset is one of these.
pub const S1: f32 = 4.0;
pub const S2: f32 = 8.0;
pub const S3: f32 = 12.0;
pub const S4: f32 = 16.0;
pub const S5: f32 = 24.0;

/// A touch target's least side.
pub const TOUCH: f32 = 48.0;
/// The transport bar, and the view switcher's and tools' rows.
pub const BAR: f32 = 60.0;
pub const SWITCHER: f32 = 48.0;

/// Corner radii: small parts (steps, notes, clips), controls, and panels.
pub const R1: f32 = 4.0;
pub const R2: f32 = 8.0;
pub const R3: f32 = 12.0;

/// The grounds from deepest to highest: wells, the view, panels, controls, a control under a finger.
pub const INK0: u32 = rgb(0x09080b);
pub const INK1: u32 = rgb(0x120f14);
pub const INK2: u32 = rgb(0x1a171d);
pub const INK3: u32 = rgb(0x27232c);
pub const INK4: u32 = rgb(0x38333f);
/// Lines: a panel's edge, and a soft divider inside one.
pub const LINE: u32 = rgb(0x39343f);
pub const LINE_SOFT: u32 = rgb(0x242028);
/// Text: main, secondary, faint; the faintest still reads at 4.5 to 1 on a panel.
pub const TEXT: u32 = rgb(0xf4f1f6);
pub const TEXT2: u32 = rgb(0xb2acba);
pub const TEXT3: u32 = rgb(0x8a8394);

/// One colour per role. SUGAR is DJ Sugar's pink: what is chosen, and the one thing to press.
pub const SUGAR: u32 = crate::theme::ACCENT;
pub const ON_ACCENT: u32 = rgb(0x1d0713);
pub const PLAY: u32 = rgb(0x45e0a0);
pub const REC: u32 = rgb(0xff5247);
pub const NOTE: u32 = rgb(0xb092fe);
pub const AUDIO: u32 = rgb(0x6ab3fd);
pub const AUTO: u32 = rgb(0xf8d64c);
/// The drums' and the low end's own colours in lists of sounds.
pub const DRUMS: u32 = rgb(0xffa54b);
pub const LOWS: u32 = rgb(0x48ded3);
/// A level in the safe, hot and over ranges.
pub const LEVELS: [u32; 3] = [PLAY, AUTO, REC];

/// The type ramp: scales and captions, a control's label, small print, body text, a title, and the big counter.
pub const CAPTION: Style = Style::new(10.0, Weight::Semibold, TEXT3);
pub const LABEL: Style = Style::new(11.5, Weight::Semibold, TEXT2);
pub const SMALL: Style = Style::new(10.5, Weight::Regular, TEXT2);
pub const BODY: Style = Style::new(13.0, Weight::Regular, TEXT);
pub const TITLE: Style = Style::new(15.0, Weight::Semibold, TEXT);
pub const NUMBER: Style = Style::new(22.0, Weight::Semibold, TEXT);

/// How long a press, a section sliding in and a panel opening take: a handful of frames at 120 Hz.
pub const PRESS: Duration = Duration::from_millis(90);
pub const SLIDE: Duration = Duration::from_millis(180);
pub const OPEN: Duration = Duration::from_millis(160);

/// How far through `dur` it is since `at`, eased out: quick to start, settling into place.
pub fn ease(at: Instant, dur: Duration) -> f32 {
    let t = (crate::clock::elapsed(at).as_secs_f32() / dur.as_secs_f32()).min(1.0);
    1.0 - (1.0 - t).powi(3)
}

/// How far `t` is pushed in: easing down under a finger, easing back once let go.
pub fn pushed(s: &State, t: Target) -> f32 {
    match s.held_since(t) {
        Some(at) => ease(at, PRESS),
        None => s.let_go.as_ref().filter(|g| g.0 == t).map_or(0.0, |g| 1.0 - ease(g.1, PRESS)),
    }
}

/// How lit `t` is, 0 to 1: a little under a pointer, all the way under a finger.
pub fn lift(s: &State, t: Target) -> f32 {
    let over = if s.lit(t) && !s.pressed(t) { 0.45 } else { 0.0 };
    pushed(s, t).max(over)
}

/// `r` grown about its middle until each side is at least [`TOUCH`].
pub fn touch(r: Rect) -> Rect {
    let (w, h) = (r.w.max(TOUCH), r.h.max(TOUCH));
    Rect::new(r.x - (w - r.w) * 0.5, r.y - (h - r.h) * 0.5, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_grows_to_the_least_side_about_the_middle() {
        let r = touch(Rect::new(10.0, 10.0, 20.0, 60.0));
        assert_eq!((r.x, r.y, r.w, r.h), (-4.0, 10.0, 48.0, 60.0));
    }

    /// Every word can be read where it stands: 4.5 to 1 against the ground under it.
    #[test]
    fn words_stand_out_from_their_grounds() {
        let light = |c: u32| {
            let [r, g, b, _] = c.to_le_bytes().map(|v| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let ratio = |a: u32, b: u32| {
            let (a, b) = (light(a), light(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for ground in [INK0, INK1, INK2] {
            for ink in [TEXT, TEXT2, TEXT3] {
                assert!(ratio(ink, ground) >= 4.5, "{ink:x} on {ground:x}: {}", ratio(ink, ground));
            }
        }
        assert!(ratio(TEXT2, INK3) >= 4.5);
        for i in 0..8 {
            let hue = super::super::style_canvas::hue(i);
            assert!(ratio(ON_ACCENT, hue) >= 7.0, "a name on a clip's own colour {i}: {}", ratio(ON_ACCENT, hue));
        }
        assert!(ratio(ON_ACCENT, SUGAR) >= 4.5);
    }
}
