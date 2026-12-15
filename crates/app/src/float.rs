//! Windows floating over the decks, opened by holding a button: XY pad, microphone, pad studio. Moved by the title
//! bar, sized by the corner grip, a little see-through; they stay open while the rest is played. Settings are the
//! engine's controls read back each frame, so a controller turning them shows here too.

use djsugar_engine::pad_seq::{FIRST_SLOT, GROUP as SEQ, PADS};
use djsugar_engine::{AVAILABLE_EFFECTS, MIC_FX_UNIT, effect_group, effect_unit_group};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::state::{State, Target};
use crate::sugar::{button, fade, hit};
use crate::theme::{self, ACCENT, BORDER, DIM, FAINT, RAISED, TEXT, WELL};

const MIC: &str = "[Microphone]";
const MASTER: &str = "[Master]";
const TITLE: f32 = 30.0;
const VIOLET: u32 = rgb(0xb04cff);
const GREEN: u32 = rgb(0x30d158);
const RED: u32 = rgb(0xff453a);
const AMBER: u32 = rgb(0xffb340);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Win {
    Xy,
    Mic,
    Pads,
}

impl Win {
    fn title(self) -> &'static str {
        match self {
            Win::Xy => "XY PAD",
            Win::Mic => "MICROPHONE",
            Win::Pads => "PAD STUDIO",
        }
    }

    fn tint(self) -> u32 {
        match self {
            Win::Xy => ACCENT,
            Win::Mic => GREEN,
            Win::Pads => AMBER,
        }
    }

    /// The size it would like; a small screen gets what fits.
    fn size(self) -> (f32, f32) {
        match self {
            Win::Xy => (560.0, 380.0),
            Win::Mic => (380.0, 540.0),
            Win::Pads => (640.0, 470.0),
        }
    }
}

/// The open windows, the last on top, each with its top left corner; and each one's size, once it was sized.
#[derive(Default)]
pub struct Wins {
    open: Vec<(Win, (f32, f32))>,
    sizes: Vec<(Win, (f32, f32))>,
}

impl Wins {
    pub fn shown(&self, w: Win) -> bool {
        self.open.iter().any(|o| o.0 == w)
    }

    /// Opens `w` near where it was asked for, or brings it to the top when it is open.
    pub fn open(&mut self, w: Win, near: (f32, f32)) {
        if self.shown(w) {
            return self.raise(w);
        }
        let (ww, _) = self.size(w);
        self.open.push((w, (near.0 - ww * 0.5, near.1 + 24.0)));
    }

    pub fn close(&mut self, w: Win) {
        self.open.retain(|o| o.0 != w);
    }

    /// Closes the top one, for Back; false with none open.
    pub fn close_top(&mut self) -> bool {
        self.open.pop().is_some()
    }

    pub fn raise(&mut self, w: Win) {
        if let Some(i) = self.open.iter().position(|o| o.0 == w) {
            let o = self.open.remove(i);
            self.open.push(o);
        }
    }

    /// Its size: as the user left it, or the one it would like.
    pub fn size(&self, w: Win) -> (f32, f32) {
        self.sizes.iter().find(|o| o.0 == w).map_or(w.size(), |o| o.1)
    }

    /// Sizes `w` by a drag of its corner, from about half its own size to the screen.
    pub fn grow(&mut self, w: Win, (dx, dy): (f32, f32)) {
        let (ww, wh) = self.size(w);
        let (bw, bh) = w.size();
        let to = ((ww + dx).clamp(bw * 0.6, 4000.0), (wh + dy).clamp(bh * 0.6, 4000.0));
        self.sizes.retain(|o| o.0 != w);
        self.sizes.push((w, to));
    }

    pub fn nudge(&mut self, w: Win, (dx, dy): (f32, f32)) {
        if let Some(o) = self.open.iter_mut().find(|o| o.0 == w) {
            o.1 = (o.1.0 + dx, o.1.1 + dy);
        }
    }
}

/// A slider in a window: what it sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slide {
    MicVolume,
    MicGain,
    /// The voice effects' dry/wet.
    FxMix,
    /// A voice effect's main knob.
    FxAmount(u8),
    DuckDepth,
    DuckSense,
    DuckHold,
    DuckBack,
    StudioBpm,
    StudioSwing,
    /// The selected pad's level.
    PadLevel,
}

/// The effects offered for the voice, as `loaded_effect` numbers (1-based in the engine's list).
const VOICE_FX: [u8; 12] = [32, 1, 2, 16, 25, 14, 4, 6, 5, 13, 22, 3];
const AUTOTUNE: u8 = 32;
const KEYS: [&str; 13] = ["Any", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const SCALES: [&str; 4] = ["Major", "Minor", "Maj Penta", "Min Penta"];

/// The pad studio's own state: which pad is picked, what each pad holds and what the grid shows.
pub struct Studio {
    pub selected: usize,
    /// Each pad's sound, as a place among all sounds (see `State::sample`).
    pub sounds: [usize; PADS],
    /// Showing the step grid of the selected pad instead of the pads.
    pub steps: bool,
    /// The pad a voice is being recorded onto.
    pub voice: Option<usize>,
}

impl Default for Studio {
    fn default() -> Self {
        Self { selected: 0, sounds: [0; PADS], steps: false, voice: None }
    }
}

/// The built-in sounds the studio's pads start with: a kit, then a few hits and voices.
pub const KIT: [&str; PADS] = [
    "kick.ogg",
    "snare.ogg",
    "clap.ogg",
    "hi-hat.ogg",
    "rimshot.ogg",
    "shaker.ogg",
    "snap.ogg",
    "crash.ogg",
    "sub-drop-808.ogg",
    "deep-bass.ogg",
    "bass-impact.ogg",
    "snare-roll.ogg",
    "hardstyle-kick.ogg",
    "cymbal.ogg",
    "yeah.ogg",
    "oh-yeah.ogg",
];

/// Every open window, over the rest; called after the pages and before the menus.
pub fn windows(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let open: Vec<(Win, (f32, f32))> = s.wins.open.clone();
    for (win, (x, y)) in open {
        let (ww, wh) = s.wins.size(win);
        let (ww, wh) = (ww.min(w - 12.0), wh.min(h - 12.0));
        // Kept on screen, at least its title bar.
        let (x, y) = (x.clamp(6.0, (w - ww - 6.0).max(6.0)), y.clamp(6.0, (h - wh - 6.0).max(6.0)));
        if let Some(o) = s.wins.open.iter_mut().find(|o| o.0 == win) {
            o.1 = (x, y);
        }
        let r = Rect::new(x, y, ww, wh);
        p.layer();
        // A little see-through: what plays behind shows, faintly.
        p.glow(r.x, r.y + 8.0, r.w, r.h, 14.0, 24.0, fade(rgb(0x000000), 0x70));
        p.outlined(r.x, r.y, r.w, r.h, 14.0, fade(theme::PANEL, 0xf5), 1.0, BORDER);
        p.rect(r.x + 14.0, r.y, r.w - 28.0, 2.0, 1.0, win.tint());
        // The whole card takes touches, so nothing under it is played through it.
        hit(s, r, Target::Win(win));
        let bar = Rect::new(r.x, r.y, r.w - TITLE - 6.0, TITLE + 4.0);
        hit(s, bar, Target::WinMove(win));
        p.text(r.x + 14.0, r.y + 22.0, Style::new(12.0, Weight::Bold, TEXT), win.title());
        // Grip dots, so the bar reads as something to hold.
        for i in 0..3 {
            p.rect(r.x + r.w * 0.5 - 12.0 + i as f32 * 10.0, r.y + 8.0, 5.0, 2.0, 1.0, FAINT);
        }
        let close = Rect::new(r.x + r.w - TITLE - 4.0, r.y + 4.0, TITLE - 4.0, TITLE - 4.0);
        let fill = if s.pressed(Target::WinClose(win)) { theme::PRESSED } else { RAISED };
        p.rect(close.x, close.y, close.w, close.h, 6.0, fill);
        let (cx, cy, k) = (close.x + close.w * 0.5, close.y + close.h * 0.5, 5.0);
        p.line((cx - k, cy - k), (cx + k, cy + k), 1.8, DIM);
        p.line((cx - k, cy + k), (cx + k, cy - k), 1.8, DIM);
        hit(s, close, Target::WinClose(win));
        let body = Rect::new(r.x + 12.0, r.y + TITLE + 8.0, r.w - 24.0, r.h - TITLE - 20.0);
        match win {
            Win::Xy => crate::sugar::xy_window(p, s, body),
            Win::Mic => mic(p, s, body),
            Win::Pads => studio(p, s, body),
        }
        // The corner grip, over the body: three short strokes.
        let g = 22.0;
        let grip = Rect::new(r.x + r.w - g, r.y + r.h - g, g, g);
        let c = if s.pressed(Target::WinSize(win)) { win.tint() } else { FAINT };
        for k in 1..4 {
            let o = k as f32 * 5.0;
            p.line((grip.x + g - 4.0 - o, grip.y + g - 4.0), (grip.x + g - 4.0, grip.y + g - 4.0 - o), 1.5, c);
        }
        hit(s, grip, Target::WinSize(win));
    }
}

/// The microphone's glyph: a capsule in a cradle on a stem.
pub fn mic_glyph(p: &mut Painter, cx: f32, cy: f32, size: f32, colour: u32) {
    let (w, h) = (size * 0.36, size * 0.56);
    p.rect(cx - w * 0.5, cy - size * 0.5, w, h, w * 0.5, colour);
    let r = size * 0.3;
    p.arc(cx, cy - size * 0.5 + h * 0.55, r, (size * 0.08).max(1.5), 0.25, 0.5, colour);
    p.line((cx, cy + size * 0.22), (cx, cy + size * 0.42), (size * 0.08).max(1.5), colour);
    p.line((cx - size * 0.18, cy + size * 0.45), (cx + size * 0.18, cy + size * 0.45), (size * 0.08).max(1.5), colour);
}

/// The mic button: lit while the mic is on; a tap turns it on or off, holding opens its window.
pub fn mic_button(p: &mut Painter, s: &mut State, r: Rect) {
    let on = s.ctl(MIC, "talkover") > 0.5;
    let down = s.pressed(Target::Mic);
    theme::control(p, r, 6.0, on, down, GREEN);
    if on {
        // How loud it hears, as a glow behind the glyph.
        let v = s.ctl(MIC, "vu_meter").clamp(0.0, 1.0) as f32;
        p.glow(r.x, r.y, r.w, r.h, 6.0, 4.0 + 10.0 * v, fade(GREEN, (0x30 as f32 + 0x90 as f32 * v) as u32));
    }
    mic_glyph(p, r.x + r.w * 0.5, r.y + r.h * 0.5, r.h * 0.55, if on { GREEN } else { DIM });
    hit(s, r, Target::Mic);
}

/// A labelled slider across `r`: `v` 0 to 1, with the value written at its right.
#[allow(clippy::too_many_arguments)]
fn slider(p: &mut Painter, s: &mut State, r: Rect, label: &str, v: f32, text: &str, tint: u32, k: Slide) {
    let small = Style::new(10.0, Weight::Semibold, DIM);
    p.text(r.x, r.y + 11.0, small, label);
    let vs = Style::new(10.0, Weight::Bold, TEXT);
    p.text(r.x + r.w - p.text_width(vs, text), r.y + 11.0, vs, text);
    let track = Rect::new(r.x, r.y + 18.0, r.w, 6.0);
    p.rect(track.x, track.y, track.w, track.h, 3.0, WELL);
    let v = v.clamp(0.0, 1.0);
    p.rect(
        track.x,
        track.y,
        track.w * v,
        track.h,
        3.0,
        if s.pressed(Target::Slide(k)) { tint } else { fade(tint, 0xc0) },
    );
    p.disc(track.x + track.w * v, track.y + 3.0, 7.0, TEXT, fade(tint, 0xff));
    // Taller than it looks, for a finger.
    hit(s, Rect::new(r.x - 6.0, r.y + 6.0, r.w + 12.0, 26.0), Target::Slide(k));
}

/// Where a finger at `x` puts a slider spanning `r`.
pub fn slide_at(r: Rect, x: f32) -> f32 {
    ((x - (r.x + 6.0)) / (r.w - 12.0)).clamp(0.0, 1.0)
}

fn section(p: &mut Painter, x: f32, y: f32, w: f32, label: &str) {
    p.text(x, y + 10.0, Style::new(9.5, Weight::Bold, FAINT), label);
    p.rect(x + p.text_width(Style::new(9.5, Weight::Bold, FAINT), label) + 8.0, y + 6.0, w, 1.0, 0.0, theme::SEPARATOR);
}

/// The window's content: the mic on and its level, the voice effects, and ducking.
fn mic(p: &mut Painter, s: &mut State, r: Rect) {
    let on = s.ctl(MIC, "talkover") > 0.5;
    // On, and the meter.
    let b = Rect::new(r.x, r.y, 96.0, 40.0);
    theme::control(p, b, 8.0, on, s.pressed(Target::Mic), GREEN);
    mic_glyph(p, b.x + 22.0, b.y + 20.0, 20.0, if on { GREEN } else { DIM });
    p.text(
        b.x + 40.0,
        b.y + 25.0,
        Style::new(12.0, Weight::Bold, if on { GREEN } else { DIM }),
        if on { "ON" } else { "OFF" },
    );
    hit(s, b, Target::Mic);
    let m = Rect::new(b.x + b.w + 10.0, r.y + 8.0, r.w - b.w - 10.0, 24.0);
    p.text(m.x, m.y + 6.0, Style::new(9.0, Weight::Bold, FAINT), "VOICE");
    let v = s.ctl(MIC, "vu_meter").clamp(0.0, 1.0) as f32;
    p.rect(m.x, m.y + 10.0, m.w, 5.0, 2.5, WELL);
    p.rect(m.x, m.y + 10.0, m.w * v, 5.0, 2.5, if v > 0.9 { RED } else { GREEN });
    p.text(m.x, m.y + 26.0, Style::new(9.0, Weight::Bold, FAINT), "MUSIC");
    let g = s.ctl(MASTER, "duck_gain").clamp(0.0, 1.0) as f32;
    p.rect(m.x, m.y + 30.0, m.w, 5.0, 2.5, WELL);
    p.rect(m.x, m.y + 30.0, m.w * g, 5.0, 2.5, if g < 0.97 { AMBER } else { DIM });
    let mut y = r.y + 50.0;
    let half = (r.w - 12.0) * 0.5;
    let vol = s.ctl(MIC, "volume") as f32;
    slider(
        p,
        s,
        Rect::new(r.x, y, half, 30.0),
        "VOLUME",
        vol,
        &format!("{:.0}%", vol * 100.0),
        GREEN,
        Slide::MicVolume,
    );
    let gain = s.ctl(MIC, "pregain").max(1e-4);
    let gdb = 20.0 * gain.log10();
    slider(
        p,
        s,
        Rect::new(r.x + half + 12.0, y, half, 30.0),
        "GAIN",
        (gain / 4.0).sqrt() as f32,
        &format!("{gdb:+.0} dB"),
        GREEN,
        Slide::MicGain,
    );
    y += 40.0;
    section(p, r.x, y, r.w - 70.0, "VOICE FX");
    y += 18.0;
    let unit = effect_unit_group(MIC_FX_UNIT);
    for slot in 0..3u8 {
        let g = effect_group(MIC_FX_UNIT, usize::from(slot));
        let kind = s.ctl(&g, "loaded_effect").round() as u8;
        let lit = s.ctl(&g, "enabled") > 0.5;
        let name = kind.checked_sub(1).and_then(|k| AVAILABLE_EFFECTS.get(usize::from(k))).copied().unwrap_or("None");
        let row = Rect::new(r.x, y, r.w, 30.0);
        let tb = Rect::new(row.x, row.y, 112.0, 28.0);
        button(p, s, tb, name, lit, VIOLET, Target::MicFx(slot));
        let ab = Rect::new(tb.x + tb.w + 4.0, row.y, 22.0, 28.0);
        button(p, s, ab, "‹", false, VIOLET, Target::MicFxKind(slot, -1));
        let nb = Rect::new(ab.x + ab.w + 2.0, row.y, 22.0, 28.0);
        button(p, s, nb, "›", false, VIOLET, Target::MicFxKind(slot, 1));
        let sx = nb.x + nb.w + 10.0;
        let meta = s.ctl(&g, "meta") as f32;
        let label = if kind == AUTOTUNE { "STRENGTH" } else { "AMOUNT" };
        slider(
            p,
            s,
            Rect::new(sx, row.y - 4.0, row.x + row.w - sx, 30.0),
            label,
            meta,
            &format!("{:.0}", meta * 100.0),
            VIOLET,
            Slide::FxAmount(slot),
        );
        y += 34.0;
        if kind == AUTOTUNE {
            // The key it sings in.
            let key = (s.ctl(&g, "parameter2") * 12.0).round() as usize;
            let scale = (s.ctl(&g, "parameter3") * (SCALES.len() - 1) as f64).round() as usize;
            let kw = 26.0;
            let small = Style::new(10.0, Weight::Semibold, DIM);
            p.text(r.x + 4.0, y + 17.0, small, "KEY");
            let kx = r.x + 32.0;
            button(p, s, Rect::new(kx, y, kw, 24.0), "‹", false, VIOLET, Target::TuneKey(-1));
            theme::centred(
                p,
                Rect::new(kx + kw, y, 40.0, 24.0),
                Style::new(11.0, Weight::Bold, TEXT),
                KEYS[key.min(12)],
            );
            button(p, s, Rect::new(kx + kw + 40.0, y, kw, 24.0), "›", false, VIOLET, Target::TuneKey(1));
            let sx = kx + kw * 2.0 + 52.0;
            button(p, s, Rect::new(sx, y, kw, 24.0), "‹", false, VIOLET, Target::TuneScale(-1));
            let sc = if key == 0 { "Chromatic" } else { SCALES[scale.min(3)] };
            theme::centred(p, Rect::new(sx + kw, y, 76.0, 24.0), Style::new(11.0, Weight::Bold, TEXT), sc);
            button(p, s, Rect::new(sx + kw + 76.0, y, kw, 24.0), "›", false, VIOLET, Target::TuneScale(1));
            y += 30.0;
        }
    }
    let mix = s.ctl(&unit, "mix") as f32;
    slider(p, s, Rect::new(r.x, y, r.w, 30.0), "FX MIX", mix, &format!("{:.0}%", mix * 100.0), VIOLET, Slide::FxMix);
    y += 40.0;
    section(p, r.x, y, r.w - 90.0, "MUSIC DUCK");
    y += 18.0;
    let mode = s.ctl(MASTER, "talkover_ducking").round() as u8;
    let cw = (r.w - 8.0) / 3.0;
    for (n, label) in ["OFF", "WHEN I TALK", "WHILE MIC ON"].into_iter().enumerate() {
        button(
            p,
            s,
            Rect::new(r.x + n as f32 * (cw + 4.0), y, cw, 26.0),
            label,
            mode == n as u8,
            AMBER,
            Target::MicDuck(n as u8),
        );
    }
    y += 34.0;
    let depth = s.ctl(MASTER, "duckStrength") as f32;
    let db = if depth >= 0.999 { "silent".to_string() } else { format!("-{:.0} dB", -20.0 * (1.0 - depth).log10()) };
    slider(p, s, Rect::new(r.x, y, half, 30.0), "DOWN BY", depth, &db, AMBER, Slide::DuckDepth);
    let th = s.ctl(MASTER, "duck_threshold");
    let (lo, hi) = djsugar_engine::inputs::DUCK_THRESHOLD_RANGE;
    let sense = ((hi - th) / (hi - lo)) as f32;
    slider(
        p,
        s,
        Rect::new(r.x + half + 12.0, y, half, 30.0),
        "SENSITIVITY",
        sense,
        &format!("{th:.0} dB"),
        AMBER,
        Slide::DuckSense,
    );
    y += 36.0;
    let hold = s.ctl(MASTER, "duck_hold");
    let back = s.ctl(MASTER, "duck_release");
    let (hl, hh) = djsugar_engine::inputs::DUCK_HOLD_RANGE;
    let (rl, rh) = djsugar_engine::inputs::DUCK_RELEASE_RANGE;
    slider(p, s, Rect::new(r.x, y, half, 30.0), "WAIT", log_pos(hold, hl, hh), &secs(hold), AMBER, Slide::DuckHold);
    slider(
        p,
        s,
        Rect::new(r.x + half + 12.0, y, half, 30.0),
        "BACK UP IN",
        log_pos(back, rl, rh),
        &secs(back),
        AMBER,
        Slide::DuckBack,
    );
}

fn secs(v: f64) -> String {
    if v < 1.0 { format!("{:.0} ms", v * 1000.0) } else { format!("{v:.1} s") }
}

/// Where `v` sits between `lo` and `hi` on a log scale, 0 to 1.
pub fn log_pos(v: f64, lo: f64, hi: f64) -> f32 {
    ((v.max(lo) / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0) as f32
}

pub fn log_value(t: f32, lo: f64, hi: f64) -> f64 {
    lo * (hi / lo).powf(f64::from(t.clamp(0.0, 1.0)))
}

/// The pad studio: sixteen pads or the selected pad's sixteen steps, the transport, and the selected pad's sound.
fn studio(p: &mut Painter, s: &mut State, r: Rect) {
    let playing = s.ctl(SEQ, "play") > 0.5;
    let recording = s.ctl(SEQ, "record") > 0.5;
    let position = s.ctl(SEQ, "position").round() as i32;
    // Transport along the top.
    let bw = 62.0;
    let at = |n: f32| Rect::new(r.x + n * (bw + 6.0), r.y, bw, 30.0);
    button(p, s, at(0.0), if playing { "STOP" } else { "PLAY" }, playing, GREEN, Target::StudioPlay);
    button(p, s, at(1.0), "REC", recording, RED, Target::StudioRec);
    button(p, s, at(2.0), if s.studio.steps { "PADS" } else { "STEPS" }, s.studio.steps, AMBER, Target::StudioTab);
    button(p, s, at(3.0), "CLEAR", false, AMBER, Target::StudioClear);
    let mb = Rect::new(r.x + r.w - 34.0, r.y, 34.0, 30.0);
    mic_button(p, s, mb);
    let bpm = s.ctl(SEQ, "bpm");
    let led = s.telemetry.decks.iter().any(|d| d.playing);
    let tr = Rect::new(at(4.0).x, r.y - 6.0, mb.x - at(4.0).x - 10.0, 30.0);
    let text = if led { "SYNC".to_string() } else { format!("{bpm:.0}") };
    slider(p, s, tr, "TEMPO", ((bpm - 60.0) / 120.0) as f32, &text, GREEN, Slide::StudioBpm);
    // The grid: the pads or the steps, four by four.
    let side = (r.w * 0.62).min(r.h - 44.0);
    let grid = Rect::new(r.x, r.y + 40.0, side, side);
    let gap = 6.0;
    let cell = (side - 3.0 * gap) / 4.0;
    let sel = s.studio.selected;
    let steps = s.ctl(SEQ, &format!("pad{}_steps", sel + 1)) as u32;
    for i in 0..PADS {
        let (c, rr) = ((i % 4) as f32, (i / 4) as f32);
        let b = Rect::new(grid.x + c * (cell + gap), grid.y + rr * (cell + gap), cell, cell);
        if s.studio.steps {
            let lit = steps >> i & 1 == 1;
            let now = playing && position == i as i32;
            let beat = i % 4 == 0;
            let fill = if lit {
                pad_colour(sel)
            } else if beat {
                rgb(0x202024)
            } else {
                theme::CONTROL
            };
            p.outlined(b.x, b.y, b.w, b.h, 8.0, fill, if now { 2.0 } else { 1.0 }, if now { TEXT } else { BORDER });
            p.text(
                b.x + 7.0,
                b.y + 15.0,
                Style::new(9.0, Weight::Bold, if lit { rgb(0x101010) } else { FAINT }),
                &(i + 1).to_string(),
            );
            hit(s, b, Target::StudioStep(i as u8));
        } else {
            let playing_now = s.ctl(&djsugar_engine::sampler::sampler_group(FIRST_SLOT + i), "play_indicator") > 0.5;
            let down = s.pressed(Target::StudioPad(i as u8));
            let c = pad_colour(i);
            let fill = if playing_now || down { c } else { fade(c, 0x38) };
            p.outlined(
                b.x,
                b.y,
                b.w,
                b.h,
                10.0,
                fill,
                if i == sel { 2.0 } else { 1.0 },
                if i == sel { TEXT } else { fade(c, 0xa0) },
            );
            let has = s.ctl(SEQ, &format!("pad{}_steps", i + 1)) != 0.0;
            if has {
                p.disc(b.x + b.w - 9.0, b.y + 9.0, 3.0, c, c);
            }
            let name = crate::state::sample_name(s, s.studio.sounds[i]);
            let name = name.trim_end_matches(".ogg").trim_end_matches(".wav");
            let ink = if playing_now || down { rgb(0x101010) } else { TEXT };
            p.text_in(b.x + 6.0, b.y + b.h - 8.0, b.w - 12.0, Style::new(9.5, Weight::Semibold, ink), name);
            if s.studio.voice == Some(i) {
                p.outlined(b.x - 2.0, b.y - 2.0, b.w + 4.0, b.h + 4.0, 12.0, 0, 2.0, RED);
            }
            hit(s, b, Target::StudioPad(i as u8));
        }
    }
    // The selected pad beside the grid.
    let side_x = grid.x + grid.w + 14.0;
    let sw = r.x + r.w - side_x;
    let mut y = grid.y;
    p.text(side_x, y + 12.0, Style::new(9.5, Weight::Bold, FAINT), &format!("PAD {}", sel + 1));
    let name = crate::state::sample_name(s, s.studio.sounds[sel]);
    p.text_in(side_x, y + 30.0, sw, Style::new(13.0, Weight::Bold, pad_colour(sel)), name.trim_end_matches(".ogg"));
    y += 40.0;
    let hw = (sw - 6.0) * 0.5;
    button(p, s, Rect::new(side_x, y, 28.0, 28.0), "‹", false, AMBER, Target::StudioSound(-1));
    button(p, s, Rect::new(side_x + 32.0, y, sw - 64.0, 28.0), "SOUNDS", false, AMBER, Target::StudioPick);
    button(p, s, Rect::new(side_x + sw - 28.0, y, 28.0, 28.0), "›", false, AMBER, Target::StudioSound(1));
    y += 36.0;
    let taking = s.studio.voice == Some(sel);
    button(
        p,
        s,
        Rect::new(side_x, y, sw, 32.0),
        if taking { "STOP RECORDING" } else { "RECORD VOICE" },
        taking,
        RED,
        Target::StudioVoice,
    );
    y += 40.0;
    let muted = s.ctl(SEQ, &format!("pad{}_mute", sel + 1)) > 0.5;
    button(p, s, Rect::new(side_x, y, hw, 28.0), "MUTE", muted, RED, Target::StudioMute);
    button(p, s, Rect::new(side_x + hw + 6.0, y, hw, 28.0), "CLEAR PAD", false, AMBER, Target::StudioClearPad);
    y += 36.0;
    let g = djsugar_engine::sampler::sampler_group(FIRST_SLOT + sel);
    let level = s.ctl(&g, "volume") as f32;
    slider(
        p,
        s,
        Rect::new(side_x, y, sw, 30.0),
        "LEVEL",
        level,
        &format!("{:.0}%", level * 100.0),
        pad_colour(sel),
        Slide::PadLevel,
    );
    y += 36.0;
    let swing = s.ctl(SEQ, "swing") as f32;
    slider(
        p,
        s,
        Rect::new(side_x, y, sw, 30.0),
        "SWING",
        swing / 0.75,
        &format!("{:.0}%", swing / 0.75 * 100.0),
        GREEN,
        Slide::StudioSwing,
    );
    y += 36.0;
    if y + 30.0 < r.y + r.h {
        let tip =
            if recording { "Play pads to record them into the steps" } else { "Hold a pad tab or tap a pad to play" };
        p.text_in(side_x, y + 14.0, sw, Style::new(9.5, Weight::Regular, FAINT), tip);
    }
}

/// Each row of pads its own colour, a little lighter along the row.
fn pad_colour(i: usize) -> u32 {
    [rgb(0xff4fa8), rgb(0xffb340), rgb(0x30d158), rgb(0x4a9eff)][(i / 4) % 4]
}

/// The voice effect after or before `kind` among those offered.
pub fn next_voice_fx(kind: u8, by: i8) -> u8 {
    let at = VOICE_FX.iter().position(|&k| k == kind).unwrap_or(0) as i32;
    VOICE_FX[(at + i32::from(by)).rem_euclid(VOICE_FX.len() as i32) as usize]
}

pub const TUNE_KEYS: usize = KEYS.len();
pub const TUNE_SCALES: usize = SCALES.len();
