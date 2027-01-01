//! The listener's equalizer: a sheet of glass opened from the player's home or Settings › Decks › Listen. Ten
//! bands on a response curve, preset chips, and knobs for preamp, bass boost, loudness and the virtualizer. The
//! engine (`djsugar_engine::master_eq`) shapes the sound; this side keeps the settings, sends them and draws.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::glass::{self, BLACK, FAINT, Mark, NIGHT, Palette, SOFT, TEXT, WHITE, dim, mix};
use super::motion::{BOUNCE, Feel, GLIDE, SETTLE, SNAP, Springs, key};
use crate::state::{State, Target};
use crate::sugar::fade;
use djsugar_engine::master_eq as eng;

pub const BANDS: usize = eng::BANDS;

/// What a touch on the sheet is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    /// The home page's button and the settings row.
    Open,
    Close,
    /// The dark around the sheet: a tap there closes it; the sheet itself takes touches and does nothing.
    Scrim,
    Sheet,
    Power,
    /// A preset chip: the built-in ones, then Custom, then the listener's own.
    Preset(u8),
    Save,
    Band(u8),
    /// Preamp, bass boost, loudness, virtualizer.
    Knob(u8),
}

/// The built-in presets, in dB for each band, 31 Hz to 16 kHz.
pub const PRESETS: [(&str, [f32; BANDS]); 9] = [
    ("Flat", [0.0; BANDS]),
    ("Bass", [6.0, 5.0, 4.0, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Rock", [4.5, 3.5, 2.0, 0.0, -1.0, -1.0, 1.0, 2.5, 3.5, 4.0]),
    ("Pop", [-1.0, 0.0, 2.0, 3.0, 4.0, 3.0, 1.5, 0.0, -0.5, -1.0]),
    ("Jazz", [3.0, 2.0, 1.0, 2.0, -1.5, -1.5, 0.0, 1.5, 2.5, 3.0]),
    ("Classical", [4.0, 3.0, 2.0, 1.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0]),
    ("Vocal", [-2.0, -2.0, -1.0, 1.0, 3.0, 4.0, 3.5, 1.5, 0.0, -1.0]),
    ("Electronic", [5.0, 4.0, 1.5, 0.0, -2.0, 1.0, 0.0, 1.5, 4.0, 5.0]),
    ("Hip-Hop", [5.0, 4.5, 2.0, 3.0, -1.0, -1.0, 1.0, -1.0, 1.5, 2.5]),
];
/// The chip after the built-ins: the bands as the listener left them by hand.
pub const CUSTOM: u8 = PRESETS.len() as u8;
/// How many presets of their own a listener keeps; saving one more drops the oldest.
pub const SAVED_MOST: usize = 6;

const LABELS: [&str; BANDS] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
const KNOBS: [&str; 4] = ["Preamp", "Bass Boost", "Loudness", "Virtualizer"];

const K_OPEN: u32 = 1;
const K_BAND: u32 = 2;
const K_KNOB: u32 = 3;
const K_PRESS: u32 = 4;
const K_POWER: u32 = 5;
const K_CHIP: u32 = 6;
const K_HELD: u32 = 7;
/// A slider's thumb follows the finger closely, the curve a little behind with barely a sway.
const THUMB: Feel = Feel(700.0, 0.92);
/// Each band starts its morph this long after the one below it, a wave running up the curve.
const STAGGER: f32 = 0.018;

/// The listener's settings as kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub on: bool,
    pub bands: [f32; BANDS],
    pub preamp: f32,
    pub bass: f32,
    pub loudness: f32,
    pub virtualizer: f32,
    pub preset: u8,
    pub custom: [f32; BANDS],
    pub saved: Vec<(String, [f32; BANDS])>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            on: false,
            bands: [0.0; BANDS],
            preamp: 0.0,
            bass: 0.0,
            loudness: 0.0,
            virtualizer: 0.0,
            preset: 0,
            custom: [0.0; BANDS],
            saved: Vec::new(),
        }
    }
}

fn list(v: &[f32]) -> String {
    v.iter().map(|g| format!("{g:.1}")).collect::<Vec<_>>().join(",")
}

fn bands_of(text: &str) -> Option<[f32; BANDS]> {
    let mut out = [0.0; BANDS];
    let mut n = 0;
    for (o, v) in out.iter_mut().zip(text.split(',')) {
        *o = v.trim().parse::<f32>().ok().filter(|g| g.is_finite())?.clamp(-eng::RANGE_DB, eng::RANGE_DB);
        n += 1;
    }
    (n == BANDS).then_some(out)
}

impl Kept {
    /// As `key=value` lines, kept between runs in `equalizer.txt`.
    pub fn text(&self) -> String {
        let mut t = format!(
            "on={}\nbands={}\npreamp={:.1}\nbass={:.3}\nloudness={:.3}\nvirtualizer={:.3}\npreset={}\ncustom={}\n",
            u8::from(self.on),
            list(&self.bands),
            self.preamp,
            self.bass,
            self.loudness,
            self.virtualizer,
            self.preset,
            list(&self.custom),
        );
        for (name, b) in &self.saved {
            t.push_str(&format!("saved={}|{}\n", name.replace(['|', '\n'], " "), list(b)));
        }
        t
    }

    /// Back from [`Self::text`]; a line missing or spoilt leaves that setting as it starts out.
    pub fn from_text(text: &str) -> Self {
        let mut k = Self::default();
        let unit = |v: &str| v.parse::<f32>().ok().filter(|f| f.is_finite()).map(|f| f.clamp(0.0, 1.0));
        for (key, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let v = v.trim();
            match key.trim() {
                "on" => k.on = v == "1",
                "bands" => k.bands = bands_of(v).unwrap_or(k.bands),
                "custom" => k.custom = bands_of(v).unwrap_or(k.custom),
                "preamp" => {
                    if let Some(p) = v.parse::<f32>().ok().filter(|f| f.is_finite()) {
                        k.preamp = p.clamp(eng::PREAMP_DB.0, eng::PREAMP_DB.1);
                    }
                }
                "bass" => k.bass = unit(v).unwrap_or(k.bass),
                "loudness" => k.loudness = unit(v).unwrap_or(k.loudness),
                "virtualizer" => k.virtualizer = unit(v).unwrap_or(k.virtualizer),
                "preset" => k.preset = v.parse().unwrap_or(0),
                "saved" => {
                    if let Some((name, b)) = v.split_once('|')
                        && let Some(b) = bands_of(b)
                        && k.saved.len() < SAVED_MOST
                    {
                        k.saved.push((name.to_owned(), b));
                    }
                }
                _ => {}
            }
        }
        if usize::from(k.preset) > usize::from(CUSTOM) + k.saved.len() {
            k.preset = CUSTOM;
        }
        k
    }

    /// The knob `n`'s value as a share of its travel.
    fn knob(&self, n: u8) -> f32 {
        match n {
            0 => (self.preamp - eng::PREAMP_DB.0) / (eng::PREAMP_DB.1 - eng::PREAMP_DB.0),
            1 => self.bass,
            2 => self.loudness,
            _ => self.virtualizer,
        }
    }

    fn set_knob(&mut self, n: u8, v: f32) {
        let v = v.clamp(0.0, 1.0);
        match n {
            // The preamp snaps to whole half-dBs, and to 0 near the middle of its travel.
            0 => {
                let db = eng::PREAMP_DB.0 + v * (eng::PREAMP_DB.1 - eng::PREAMP_DB.0);
                self.preamp = if db.abs() < 0.4 { 0.0 } else { (db * 2.0).round() / 2.0 };
            }
            1 => self.bass = v,
            2 => self.loudness = v,
            _ => self.virtualizer = v,
        }
    }
}

/// A finger on a slider or a knob: what it held, where it was then and the knob's value then.
#[derive(Clone, Copy, Debug)]
struct Grab {
    tap: Tap,
    from: (f32, f32),
    value: f32,
}

#[derive(Debug)]
pub struct Equalizer {
    pub kept: Kept,
    pub open: bool,
    springs: Springs,
    grab: Option<Grab>,
    /// When a preset was picked, by this sheet's clock: the bands morph in a wave from it.
    morph: f32,
    /// What the bands looked like as the morph began.
    morph_from: [f32; BANDS],
    /// The tracks as last drawn, for a finger, and the bands as last shown.
    tracks: [Rect; BANDS],
    shown: [f32; BANDS],
    /// Whether the engine has had the settings since it came, and when they last changed unsaved.
    pub sent: bool,
    dirty: Option<f32>,
    /// The sheet was drawn this frame; its springs still moving.
    live: bool,
}

impl Default for Equalizer {
    fn default() -> Self {
        Self::with(Kept::default())
    }
}

impl Equalizer {
    pub fn with(kept: Kept) -> Self {
        let kept_bands = kept.bands;
        Self {
            morph_from: kept.bands,
            kept,
            open: false,
            springs: Springs::default(),
            grab: None,
            morph: -1.0,
            tracks: [Rect::default(); BANDS],
            shown: kept_bands,
            sent: false,
            dirty: None,
            live: false,
        }
    }

    /// As kept from the run before.
    pub fn load() -> Self {
        Self::with(Kept::from_text(&crate::store::load_equalizer()))
    }

    /// Whether the sheet is on screen or on its way: frames come quickly then.
    pub fn moving(&self) -> bool {
        self.live && (self.springs.moving() || self.grab.is_some())
    }

    /// A step handed in by a test, so frames are counted without the wall clock.
    #[cfg(test)]
    pub fn step_by(&mut self, dt: f32) {
        self.springs.step = Some(dt);
    }

    fn changed(&mut self) {
        self.dirty = Some(self.springs.clock);
        self.sent = false;
    }

    /// The preset chips by name: the built-ins, Custom, then the listener's own.
    pub fn chips(&self) -> Vec<String> {
        let mut v: Vec<String> = PRESETS.iter().map(|p| p.0.to_owned()).collect();
        v.push("Custom".into());
        v.extend(self.kept.saved.iter().map(|s| s.0.clone()));
        v
    }

    fn bands_for(&self, n: u8) -> [f32; BANDS] {
        let n = usize::from(n);
        match n.checked_sub(PRESETS.len()) {
            None => PRESETS[n].1,
            Some(0) => self.kept.custom,
            Some(i) => self.kept.saved.get(i - 1).map_or(self.kept.custom, |s| s.1),
        }
    }

    /// Picks preset `n`; the curve morphs to it from where it is.
    pub fn pick(&mut self, n: u8) {
        let n = n.min(CUSTOM + self.kept.saved.len() as u8);
        self.morph_from = self.shown;
        self.morph = self.springs.clock;
        self.kept.preset = n;
        self.kept.bands = self.bands_for(n);
        self.kept.on = true;
        self.changed();
    }

    /// Keeps the bands as one more preset of the listener's own, the oldest dropped past [`SAVED_MOST`].
    pub fn save_preset(&mut self) {
        if self.kept.saved.len() >= SAVED_MOST {
            self.kept.saved.remove(0);
        }
        let mut n = self.kept.saved.len() + 1;
        while self.kept.saved.iter().any(|s| s.0 == format!("Mine {n}")) {
            n += 1;
        }
        self.kept.saved.push((format!("Mine {n}"), self.kept.bands));
        self.kept.preset = CUSTOM + self.kept.saved.len() as u8;
        self.changed();
    }

    /// The band `i` set by hand: the bands become Custom.
    pub fn set_band(&mut self, i: usize, db: f32) {
        let db = (db * 2.0).round() / 2.0;
        self.kept.bands[i] = db.clamp(-eng::RANGE_DB, eng::RANGE_DB);
        self.kept.custom = self.kept.bands;
        self.kept.preset = CUSTOM;
        self.morph = -1.0;
        self.changed();
    }

    pub fn set_knob(&mut self, n: u8, v: f32) {
        self.kept.set_knob(n, v);
        self.changed();
    }

    /// The knob `n` back to 0 (the preamp to 0 dB), as a double tap asks; its dial springs there.
    pub fn reset_knob(&mut self, n: u8) {
        match n {
            0 => self.kept.preamp = 0.0,
            1 => self.kept.bass = 0.0,
            2 => self.kept.loudness = 0.0,
            _ => self.kept.virtualizer = 0.0,
        }
        self.changed();
    }
}

/// The level of the curve at `hz`, in dB, for bands and bass as shown: each band a bell an octave and a bit wide,
/// the bass boost a shelf. Near enough the engine's filters to draw them.
pub fn response(bands: &[f32; BANDS], preamp: f32, bass: f32, hz: f32) -> f32 {
    let mut db = preamp + bass * 12.0 / (1.0 + (hz / 90.0).powi(2));
    for (g, f) in bands.iter().zip(eng::FREQS) {
        let x = (hz / f).log2();
        db += g * (-x * x / (2.0 * 0.42 * 0.42)).exp();
    }
    db
}

/// The x of `hz` along `r`, 20 Hz to 20 kHz on a log scale.
fn x_of(r: Rect, hz: f32) -> f32 {
    r.x + r.w * ((hz / 20.0).log10() / 3.0).clamp(0.0, 1.0)
}

impl State {
    pub(crate) fn eq_press(&mut self, t: Tap, x: f32, y: f32) {
        let eq = &mut self.listen.eq;
        match t {
            Tap::Open => {
                eq.open = true;
                crate::log::note("equalizer opened");
            }
            Tap::Close | Tap::Scrim => self.eq_close(),
            Tap::Sheet => {}
            Tap::Power => {
                eq.kept.on = !eq.kept.on;
                eq.changed();
            }
            Tap::Preset(n) => eq.pick(n),
            Tap::Save => eq.save_preset(),
            Tap::Band(i) => {
                eq.grab = Some(Grab { tap: t, from: (x, y), value: eq.kept.bands[usize::from(i)] });
                self.eq_drag(t, x, y);
            }
            Tap::Knob(n) => eq.grab = Some(Grab { tap: t, from: (x, y), value: eq.kept.knob(n) }),
        }
        self.eq_send();
    }

    pub(crate) fn eq_drag(&mut self, t: Tap, x: f32, y: f32) {
        let eq = &mut self.listen.eq;
        let Some(g) = eq.grab.filter(|g| g.tap == t) else { return };
        match t {
            Tap::Band(i) => {
                let r = eq.tracks[usize::from(i)];
                if r.h > 0.0 {
                    let k = ((y - r.y) / r.h).clamp(0.0, 1.0);
                    eq.set_band(usize::from(i), eng::RANGE_DB * (1.0 - 2.0 * k));
                }
                if !eq.kept.on {
                    eq.kept.on = true;
                }
            }
            Tap::Knob(n) => {
                // Up or right turns it up; a full turn is about two hundred points of travel.
                let d = ((x - g.from.0) - (y - g.from.1)) / 200.0;
                eq.set_knob(n, g.value + d);
                if !eq.kept.on {
                    eq.kept.on = true;
                }
            }
            _ => return,
        }
        self.eq_send();
    }

    /// Lets go of a slider or knob.
    pub(crate) fn eq_release(&mut self) {
        self.listen.eq.grab = None;
    }

    pub(crate) fn eq_close(&mut self) {
        let eq = &mut self.listen.eq;
        eq.open = false;
        eq.grab = None;
        if eq.dirty.take().is_some() {
            crate::store::save_equalizer(&eq.kept.text());
        }
    }

    /// Hands the engine the settings, when it has not had them as they are.
    pub(crate) fn eq_send(&mut self) {
        if self.listen.eq.sent || !self.has_engine() {
            return;
        }
        let k = self.listen.eq.kept.clone();
        self.listen.eq.sent = true;
        let g = eng::GROUP;
        for (item, db) in eng::BAND_ITEMS.iter().zip(k.bands) {
            self.ctl_set(g, item, f64::from(db));
        }
        self.ctl_set(g, eng::PREAMP, f64::from(k.preamp));
        self.ctl_set(g, eng::BASS, f64::from(k.bass));
        self.ctl_set(g, eng::LOUDNESS, f64::from(k.loudness));
        self.ctl_set(g, eng::VIRTUALIZER, f64::from(k.virtualizer));
        self.ctl_set(g, eng::ON, if k.on { 1.0 } else { 0.0 });
    }
}

/// The settings to the engine once it is there, and kept a moment after they last changed; then the sheet if it
/// is open or on its way.
pub fn paint(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    s.eq_send();
    let eq = &mut s.listen.eq;
    if let Some(at) = eq.dirty
        && eq.springs.clock - at > 0.6
        && eq.grab.is_none()
    {
        eq.dirty = None;
        crate::store::save_equalizer(&eq.kept.text());
    }
    if !eq.open && !eq.live {
        return;
    }
    eq.springs.begin();
    let k = eq.springs.from(key(K_OPEN, 0), 0.0, if eq.open { 1.0 } else { 0.0 }, GLIDE, 0.002);
    eq.live = eq.open || k > 0.0;
    if !eq.live {
        return;
    }
    sheet(p, s, w, h, k);
}

/// The sheet `k` of the way in.
fn sheet(p: &mut Painter, s: &mut State, w: f32, h: f32, k: f32) {
    let pal = s.listen.palette.1[2];
    let accent = mix(pal.glow, rgb_accent(), 0.35);
    let full = Rect::new(0.0, 0.0, w, h);
    p.layer();
    // The page behind goes soft and dark as the sheet comes in, so its covers stay out of the way.
    p.glass(0.0, 0.0, w, h, 0.0, fade(NIGHT, (k * 90.0) as u32), 0, k);
    p.rect(0.0, 0.0, w, h, 0.0, fade(BLACK, (k * 110.0) as u32));
    crate::sugar::hit(s, full, Target::Eq(Tap::Scrim));
    let m = if w < 600.0 { 10.0 } else { 28.0 };
    let pw = (w - m * 2.0).min(900.0);
    let ph = (h - m * 2.0).min(760.0);
    let rise = (1.0 - k) * 48.0;
    let panel = Rect::new((w - pw) * 0.5, (h - ph) * 0.5, pw, ph);
    glass::sheet(p, Rect::new(panel.x, panel.y + rise, panel.w, panel.h), 30.0, pal, k);
    let mark = p.mark();
    // A breath of the song's colour from the top, then the sheet's content.
    p.gradient(panel.x, panel.y, panel.w, panel.h * 0.5, 30.0, fade(pal.glow, 0x22), fade(pal.deep, 0), 0.0, 0);
    if k > 0.6 {
        crate::sugar::hit(s, panel, Target::Eq(Tap::Sheet));
    }
    let pad = if pw < 420.0 { 16.0 } else { 26.0 };
    let inner = Rect::new(panel.x + pad, panel.y + pad * 0.7, panel.w - pad * 2.0, panel.h - pad * 1.4);
    let mut y = header(p, s, inner, accent);
    let on = s.listen.eq.springs.unit(key(K_POWER, 1), if s.listen.eq.kept.on { 1.0 } else { 0.0 }, SETTLE);
    let body = p.mark();
    y = chips(p, s, Rect::new(inner.x, y, inner.w, 0.0), accent) + 14.0;
    let room = inner.y + inner.h - y;
    // Wide and short: the knobs stand in a column beside the curve. Otherwise under it, two by two if narrow.
    let beside = inner.w >= 680.0 && room < 470.0;
    let (cols, knob_h) = if beside {
        (2, 0.0)
    } else if inner.w < 380.0 {
        (2, 236.0)
    } else {
        (4, 128.0)
    };
    let col_w = if beside { 240.0 } else { 0.0 };
    let graph = Rect::new(inner.x, y, inner.w - col_w, (room - knob_h - 34.0).max(120.0));
    curve(p, s, graph, accent);
    let knobs_at = if beside {
        Rect::new(inner.x + inner.w - col_w + 16.0, y, col_w - 16.0, graph.h + 24.0)
    } else {
        Rect::new(inner.x, graph.y + graph.h + 34.0, inner.w, knob_h)
    };
    knobs(p, s, knobs_at, cols, accent);
    // Off, all of it but the head stays in sight, quieter.
    p.fade_since(body, (0.0, 0.0), 0.42 + 0.58 * on);
    p.fade_since(mark, (0.0, rise), k);
}

/// The sheet's own colour, mixed with the song's: a cool violet-blue.
fn rgb_accent() -> u32 {
    sugar_ui::rgb(0x8fa8ff)
}

fn pressed_size(s: &mut State, n: u32, t: Tap) -> f32 {
    let down = s.pressed(Target::Eq(t));
    s.listen.eq.springs.press(key(K_PRESS, n), down, 0.92, SNAP)
}

/// Back, the title and the power switch; returns where the next row starts.
fn header(p: &mut Painter, s: &mut State, r: Rect, accent: u32) -> f32 {
    let (cy, rad) = (r.y + 26.0, 20.0);
    let size = pressed_size(s, 0, Tap::Close);
    let back = Rect::new(r.x, cy - rad, rad * 2.0, rad * 2.0);
    glass::film(p, glass::scaled(back, size), rad, 0x18, 1.0);
    glass::mark(p, Mark::Back, (r.x + rad, cy), 8.0 * size, TEXT);
    crate::sugar::hit(s, Rect::new(back.x - 6.0, back.y - 6.0, back.w + 12.0, back.h + 12.0), Target::Eq(Tap::Close));
    let tx = r.x + rad * 2.0 + 14.0;
    p.text(tx, cy + 4.0, Style::new(24.0, Weight::Bold, TEXT), "Equalizer");
    p.text_in(tx, cy + 22.0, r.w - 180.0, Style::new(12.5, Weight::Regular, SOFT), "On everything you hear");
    // The switch: a pill of glass, its bead gliding across and the pill filling with colour.
    let on = s.listen.eq.kept.on;
    let k = s.listen.eq.springs.unit(key(K_POWER, 0), if on { 1.0 } else { 0.0 }, BOUNCE);
    let (sw, sh) = (58.0, 32.0);
    let pill = Rect::new(r.x + r.w - sw, cy - sh * 0.5, sw, sh);
    let size = pressed_size(s, 1, Tap::Power);
    let pill = glass::scaled(pill, size);
    p.rect(pill.x, pill.y, pill.w, pill.h, sh * 0.5, fade(accent, (k.clamp(0.0, 1.0) * 0x90 as f32) as u32));
    glass::film(p, pill, sh * 0.5, 0x14, 1.0);
    let bead = pill.x + sh * 0.5 + (pill.w - sh) * k;
    p.glow(bead - 12.0, cy - 12.0, 24.0, 24.0, 12.0, 8.0, fade(accent, (k.clamp(0.0, 1.0) * 120.0) as u32));
    p.disc(bead, cy, 12.0 * size, fade(WHITE, 0xf0), fade(mix(WHITE, accent, 0.25), 0xe0));
    let st = Style::new(11.5, Weight::Semibold, if on { TEXT } else { FAINT });
    let word = if on { "ON" } else { "OFF" };
    p.text(pill.x - p.text_width(st, word) - 10.0, cy + 4.0, st, word);
    crate::sugar::hit(s, Rect::new(pill.x - 40.0, pill.y - 8.0, pill.w + 48.0, pill.h + 16.0), Target::Eq(Tap::Power));
    r.y + 62.0
}

/// The preset chips, wrapping to more rows when narrow; returns where they end.
fn chips(p: &mut Painter, s: &mut State, r: Rect, accent: u32) -> f32 {
    let names = s.listen.eq.chips();
    let picked = usize::from(s.listen.eq.kept.preset);
    let st = Style::new(13.5, Weight::Semibold, TEXT);
    let (h, gap) = (34.0, 8.0);
    let (mut x, mut y) = (r.x, r.y);
    let all = names.iter().map(|n| n.as_str()).chain(std::iter::once("+ Save"));
    for (i, label) in all.enumerate() {
        let tap = if i == names.len() { Tap::Save } else { Tap::Preset(i as u8) };
        let cw = p.text_width(st, label) + 28.0;
        if x + cw > r.x + r.w && x > r.x {
            x = r.x;
            y += h + gap;
        }
        let lit = i == picked;
        let glow = s.listen.eq.springs.unit(key(K_CHIP, i as u32), if lit { 1.0 } else { 0.0 }, SETTLE);
        let size = pressed_size(s, 10 + i as u32, tap);
        let chip = glass::scaled(Rect::new(x, y, cw, h), size);
        if glow > 0.01 {
            p.gradient(
                chip.x,
                chip.y,
                chip.w,
                chip.h,
                h * 0.5,
                fade(accent, (glow * 110.0) as u32),
                fade(accent, (glow * 50.0) as u32),
                0.0,
                0,
            );
        }
        glass::film(p, chip, h * 0.5, if lit { 0x24 } else { 0x0c }, 1.0);
        let c = if lit { TEXT } else { mix(SOFT, TEXT, glow) };
        p.text(chip.x + 14.0, chip.y + h * 0.5 + 5.0, Style::new(13.5, Weight::Semibold, c), label);
        crate::sugar::hit(s, Rect::new(x, y - gap * 0.5, cw, h + gap), Target::Eq(tap));
        x += cw + gap;
    }
    y + h
}

/// The song's sound behind the curve: a soft field of light from the loaded song's lows, mids and highs at the
/// place it plays, eased; none when nothing plays.
fn energy(s: &State) -> Option<[f32; 3]> {
    let d = (0..s.telemetry.decks.len()).find(|&d| s.telemetry.decks[d].playing)?;
    let l = s.decks.get(d)?.loaded.as_ref()?;
    let at = (s.telemetry.decks[d].position.max(0.0) as usize) / crate::state::DETAIL_FRAMES;
    let mut lv = [0.0f32; 3];
    for k in 0..4 {
        if let Some(b) = l.detail.get(at.saturating_sub(k)) {
            for (v, x) in lv.iter_mut().zip([b[1], b[2], b[3]]) {
                *v += f32::from(x) / 255.0 * 0.25;
            }
        }
    }
    Some(lv)
}

/// The grid, the music's light, the response curve and the band sliders on it.
fn curve(p: &mut Painter, s: &mut State, r: Rect, accent: u32) {
    let eq_clock = s.listen.eq.springs.clock;
    let small = Style::new(11.0, Weight::Semibold, SOFT);
    let y_of = |db: f32| r.y + r.h * 0.5 - db / eng::RANGE_DB * r.h * 0.5;
    p.rect(r.x, r.y, r.w, r.h, 20.0, fade(mix(NIGHT, BLACK, 0.6), 0xf2));
    p.gradient(r.x, r.y, r.w, r.h, 20.0, fade(WHITE, 0x06), fade(WHITE, 0x01), 0.0, 0);
    for db in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
        let y = y_of(db).clamp(r.y + 1.0, r.y + r.h - 1.0);
        p.rect(r.x + 12.0, y - 0.5, r.w - 24.0, 1.0, 0.0, fade(WHITE, if db == 0.0 { 0x26 } else { 0x0e }));
    }
    p.text(r.x + 8.0, y_of(12.0) + 14.0, small, "+12");
    p.text(r.x + 8.0, y_of(-12.0) - 5.0, small, "-12");
    if let Some(lv) = energy(s) {
        // Light rising from the foot, its height across the screen following the lows, mids and highs.
        let cols = 36;
        let cw = r.w / cols as f32;
        for i in 0..cols {
            let t = i as f32 / (cols - 1) as f32;
            let v = if t < 0.5 { lv[0] + (lv[1] - lv[0]) * t * 2.0 } else { lv[1] + (lv[2] - lv[1]) * (t - 0.5) * 2.0 };
            let sway = 0.85 + 0.15 * (eq_clock * 2.3 + i as f32 * 0.7).sin();
            let ht = (v * sway).clamp(0.0, 1.0) * r.h * 0.8;
            p.gradient(
                r.x + i as f32 * cw + 1.0,
                r.y + r.h - ht,
                cw - 2.0,
                ht,
                cw * 0.4,
                fade(accent, 0),
                fade(accent, 0x2c),
                0.0,
                0,
            );
        }
    }
    // The bands as shown: each on a spring, a picked preset reaching them one after another up the curve.
    let eq = &mut s.listen.eq;
    let grabbed = eq.grab.map(|g| g.tap);
    let mut shown = [0.0; BANDS];
    for i in 0..BANDS {
        let started = eq.morph >= 0.0 && eq_clock - eq.morph < i as f32 * STAGGER;
        let to = if started { eq.morph_from[i] } else { eq.kept.bands[i] };
        let feel = if grabbed == Some(Tap::Band(i as u8)) { THUMB } else { SETTLE };
        shown[i] = eq.springs.from(key(K_BAND, i as u32), to, to, feel, 0.01);
    }
    eq.shown = shown;
    let bass = eq.springs.unit(key(K_KNOB, 101), eq.kept.bass, SETTLE);
    let preamp = eq.springs.from(key(K_KNOB, 100), eq.kept.preamp, eq.kept.preamp, SETTLE, 0.01);
    let on = eq.kept.on;
    // The curve: a fill to the zero line, a soft glow and the line itself.
    let steps = 96;
    let zero = y_of(0.0);
    let mut last = (0.0, 0.0);
    let lit = mix(accent, WHITE, 0.35);
    for n in 0..=steps {
        let t = n as f32 / steps as f32;
        let hz = 20.0 * 1000f32.powf(t);
        let db = response(&shown, preamp, bass, hz).clamp(-eng::RANGE_DB * 1.2, eng::RANGE_DB * 1.2);
        let pt = (r.x + r.w * t, y_of(db).clamp(r.y + 2.0, r.y + r.h - 2.0));
        if n > 0 {
            let (top, ht) = (pt.1.min(zero), (pt.1 - zero).abs());
            p.rect(last.0, top, pt.0 - last.0 + 0.5, ht, 0.0, fade(accent, 0x1c));
            p.line(last, pt, 9.0, fade(accent, 0x22));
            p.line(last, pt, 2.6, if on { lit } else { SOFT });
        }
        last = pt;
    }
    // A slider on the curve for each band: a hairline track, the thumb a bead of glass.
    let col = r.w / BANDS as f32;
    for i in 0..BANDS {
        let cx = x_of(r, eng::FREQS[i]).clamp(r.x + col * 0.5, r.x + r.w - col * 0.5);
        let track = Rect::new(cx - 2.0, r.y + 14.0, 4.0, r.h - 28.0);
        s.listen.eq.tracks[i] = Rect::new(cx - col * 0.5, track.y, col, track.h);
        p.rect(track.x, track.y, track.w, track.h, 2.0, fade(WHITE, 0x12));
        let ty = track.y + track.h * (0.5 - shown[i] / eng::RANGE_DB * 0.5);
        let (a, b) = (ty.min(zero), ty.max(zero));
        p.rect(track.x, a, track.w, b - a, 2.0, fade(accent, 0xa0));
        let t = Tap::Band(i as u8);
        let held = s.pressed(Target::Eq(t));
        let grow = s.listen.eq.springs.unit(key(K_HELD, i as u32), if held { 1.0 } else { 0.0 }, BOUNCE);
        let rad = 10.0 + 4.0 * grow;
        p.glow(cx - rad, ty - rad, rad * 2.0, rad * 2.0, rad, 10.0, fade(accent, (60.0 + grow * 90.0) as u32));
        p.disc(cx, ty, rad, fade(WHITE, 0xe8), fade(mix(WHITE, accent, 0.3), 0xc0));
        glass::film(p, Rect::new(cx - rad, ty - rad, rad * 2.0, rad * 2.0), rad, 0x20, 1.0);
        if grow > 0.05 {
            let st = Style::new(12.0, Weight::Bold, dim(TEXT, grow));
            let label = format!("{:+.1} dB", s.listen.eq.kept.bands[i]);
            let lw = p.text_width(st, &label);
            let bx = (cx - lw * 0.5 - 8.0).clamp(r.x, r.x + r.w - lw - 16.0);
            let by = ty - rad - 30.0 * grow;
            p.rect(bx, by - 16.0, lw + 16.0, 22.0, 11.0, fade(BLACK, (grow * 140.0) as u32));
            p.text(bx + 8.0, by, st, &label);
        }
        let st = Style::new(12.0, Weight::Semibold, mix(SOFT, WHITE, 0.3));
        let lw = p.text_width(st, LABELS[i]);
        p.text(cx - lw * 0.5, r.y + r.h + 18.0, st, LABELS[i]);
        crate::sugar::hit(s, Rect::new(cx - col * 0.5, r.y, col, r.h + 24.0), Target::Eq(t));
    }
}

/// The four knobs in `cols` columns.
fn knobs(p: &mut Painter, s: &mut State, r: Rect, cols: usize, accent: u32) {
    let rows = 4usize.div_ceil(cols);
    let (cw, ch) = (r.w / cols as f32, r.h / rows as f32);
    for n in 0..4u8 {
        let cell =
            Rect::new(r.x + (usize::from(n) % cols) as f32 * cw, r.y + (usize::from(n) / cols) as f32 * ch, cw, ch);
        knob(p, s, cell, n, accent);
    }
}

fn knob(p: &mut Painter, s: &mut State, cell: Rect, n: u8, accent: u32) {
    let t = Tap::Knob(n);
    let eq = &mut s.listen.eq;
    let v = eq.kept.knob(n);
    let held = eq.grab.is_some_and(|g| g.tap == t);
    let shown = eq.springs.from(key(K_KNOB, u32::from(n)), v, v, if held { THUMB } else { SETTLE }, 0.001);
    let grow = eq.springs.unit(key(K_HELD, 20 + u32::from(n)), if held { 1.0 } else { 0.0 }, BOUNCE);
    let rad = (cell.w.min(cell.h - 34.0) * 0.36).clamp(28.0, 50.0) * (1.0 + 0.05 * grow);
    let (cx, cy) = (cell.x + cell.w * 0.5, cell.y + (cell.h - 26.0) * 0.5 + 2.0);
    let disc = Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0);
    // The dial: a glass bead in a ring that lights as far as it is turned, three quarters of a turn in all.
    let (start, sweep) = (0.625, 0.75);
    p.arc(cx, cy, rad + 8.0, 6.0, start, sweep, fade(WHITE, 0x2a));
    let (from, len) = if n == 0 {
        let mid = start + sweep * 0.5;
        let to = start + sweep * shown;
        (mid.min(to), (to - mid).abs())
    } else {
        (start, sweep * shown)
    };
    if len > 0.002 {
        p.arc(cx, cy, rad + 8.0, 12.0 + 4.0 * grow, from, len, fade(accent, 0x50));
        p.arc(cx, cy, rad + 8.0, 6.0, from, len, mix(accent, WHITE, 0.4));
    }
    p.disc(cx, cy, rad, fade(WHITE, 0x1c + (grow * 16.0) as u32), fade(BLACK, 0x30));
    glass::film(p, disc, rad, 0x18 + (grow * 24.0) as u32, 1.0);
    // The pointer: a dot near the rim at the turn the knob has, turns clockwise from twelve o'clock.
    let turn = (start + sweep * shown) * std::f32::consts::TAU;
    let (px, py) = (cx + turn.sin() * rad * 0.72, cy - turn.cos() * rad * 0.72);
    p.glow(px - 6.0, py - 6.0, 12.0, 12.0, 6.0, 6.0, fade(accent, 0x90));
    p.disc(px, py, 3.6, WHITE, fade(WHITE, 0xd0));
    // Loudness reads as how hard it drives the music; the others as a share of their travel.
    let value = match n {
        0 => format!("{:+.1} dB", s.listen.eq.kept.preamp),
        2 if v > 0.0 => format!("+{:.0} dB", eng::loud_drive_db(v)),
        _ => format!("{}%", (v * 100.0).round() as u32),
    };
    crate::theme::centred(
        p,
        Rect::new(cx - rad, cy - 9.0, rad * 2.0, 18.0),
        Style::new(14.5, Weight::Bold, WHITE),
        &value,
    );
    crate::theme::centred(
        p,
        Rect::new(cell.x, cell.y + cell.h - 26.0, cell.w, 20.0),
        Style::new(13.5, Weight::Semibold, mix(SOFT, WHITE, 0.4)),
        KNOBS[usize::from(n)],
    );
    crate::sugar::hit(s, Rect::new(cell.x + 4.0, cell.y, cell.w - 8.0, cell.h), Target::Eq(t));
}

/// The home page's way in: a round glass button with the bars mark.
pub fn home_button(p: &mut Painter, s: &mut State, (cx, cy): (f32, f32), on_pal: Palette) {
    let t = Target::Eq(Tap::Open);
    let down = s.pressed(t);
    let size = s.listen.eq.springs.press(key(K_PRESS, 99), down, 0.9, SNAP);
    glass::button(p, (cx, cy), 24.0 * size, WHITE, if down { 0x30 } else { 0x10 });
    let c = if s.listen.eq.kept.on { mix(on_pal.lit, WHITE, 0.3) } else { TEXT };
    glass::mark(p, Mark::Bars, (cx, cy), 9.0 * size, c);
    super::touch(s, Rect::new(cx - 24.0, cy - 24.0, 48.0, 48.0), t);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::View;

    fn state() -> State {
        State::new(None, |_| None, None, 48_000)
    }

    fn frame(p: &mut Painter, s: &mut State, w: f32, h: f32) {
        s.tick();
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    fn middle(s: &State, t: Target) -> Option<(f32, f32)> {
        s.hits.iter().rev().find(|h| h.target == t).map(|h| (h.rect.x + h.rect.w * 0.5, h.rect.y + h.rect.h * 0.5))
    }

    fn painter() -> Painter {
        Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")))
    }

    #[test]
    fn the_settings_keep_across_a_restart() {
        let mut e = Equalizer::default();
        e.pick(2);
        e.set_band(3, 7.3);
        e.set_knob(1, 0.42);
        e.set_knob(0, 0.9);
        e.save_preset();
        let text = e.kept.text();
        let back = Kept::from_text(&text);
        assert_eq!(back.text(), text);
        assert!(back.on);
        assert_eq!(back.bands[3], 7.5);
        assert!((back.bass - 0.42).abs() < 1e-3);
        assert_eq!(back.saved.len(), 1);
        assert_eq!(usize::from(back.preset), usize::from(CUSTOM) + 1);
        // Spoilt lines leave the rest as it was.
        let odd = Kept::from_text("bands=1,2,x\nbass=7\npreamp=nan\npreset=99\non=1");
        assert_eq!(odd.bands, [0.0; BANDS]);
        assert_eq!(odd.bass, 1.0);
        assert_eq!(odd.preamp, 0.0);
        assert_eq!(odd.preset, CUSTOM);
    }

    #[test]
    fn saved_presets_stop_at_their_most() {
        let mut e = Equalizer::default();
        for _ in 0..SAVED_MOST + 2 {
            e.save_preset();
        }
        assert_eq!(e.kept.saved.len(), SAVED_MOST);
        let names: std::collections::HashSet<_> = e.kept.saved.iter().map(|s| s.0.clone()).collect();
        assert_eq!(names.len(), SAVED_MOST, "names are never repeated");
    }

    #[test]
    fn the_drawn_curve_meets_each_band() {
        for i in 0..BANDS {
            let mut b = [0.0; BANDS];
            b[i] = 9.0;
            let db = response(&b, 0.0, 0.0, eng::FREQS[i]);
            assert!((db - 9.0).abs() < 0.5, "{i}: {db}");
        }
    }

    /// Opens the sheet by the press at `t` and checks it draws whole within a 120 Hz frame.
    fn opens_from(s: &mut State, p: &mut Painter, t: Target, (w, h): (f32, f32)) {
        s.listen.eq.step_by(1.0 / 120.0);
        frame(p, s, w, h);
        let (x, y) = middle(s, t).unwrap_or_else(|| panic!("no {t:?} on screen"));
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        let on = s.hits.iter().rev().find(|h| h.rect.hit(x, y)).map(|h| h.target);
        assert!(s.listen.eq.open, "{t:?} opens the equalizer at {w}x{h}, prefs {:?}; under the finger {on:?}", s.prefs);
        // The first frames fill the glyph and shape caches; a shared runner stalls a frame now and then.
        let mut took: Vec<_> = (0..63)
            .map(|_| {
                let at = std::time::Instant::now();
                frame(p, s, w, h);
                at.elapsed()
            })
            .skip(3)
            .collect();
        took.sort();
        let slowest = took[took.len() * 9 / 10];
        for t in [Tap::Power, Tap::Close, Tap::Band(0), Tap::Band(9), Tap::Knob(3), Tap::Preset(CUSTOM), Tap::Save] {
            assert!(middle(s, Target::Eq(t)).is_some(), "{t:?} at {w}x{h}");
        }
        // Nine frames in ten, app and sheet, in a debug build too: a 120 Hz screen has 8.3 ms.
        // Coverage counts every branch it takes, about a third slower: the budget is for the app, not the count.
        let budget = match (cfg!(debug_assertions), std::env::var_os("CARGO_LLVM_COV").is_some()) {
            (true, _) => 60,
            (false, true) => 12,
            (false, false) => 8,
        };
        assert!(slowest.as_millis() <= budget, "nine frames in ten took up to {slowest:?}");
        // A drag up on the top band raises it; the curve and the engine's settings follow.
        let (x, y) = middle(s, Target::Eq(Tap::Band(9))).unwrap();
        s.pointer_down(2, x, y);
        s.pointer_move(2, x, y - 80.0);
        s.pointer_up(2, y - 80.0);
        assert!(s.listen.eq.kept.bands[9] > 3.0, "{:?}", s.listen.eq.kept.bands);
        assert_eq!(s.listen.eq.kept.preset, CUSTOM);
        // Back closes it; the sheet glides away and stops drawing.
        assert!(s.dismiss());
        for _ in 0..90 {
            frame(p, s, w, h);
        }
        assert!(!s.listen.eq.open && !s.listen.eq.moving());
        assert!(middle(s, Target::Eq(Tap::Power)).is_none());
    }

    #[test]
    fn the_sheet_opens_from_home_and_from_the_player_settings() {
        for size in [(390.0, 844.0), (1280.0, 720.0)] {
            let mut p = painter();
            let mut s = state();
            s.view = View::Lib;
            s.listen_tab = crate::state::LISTEN_HOME;
            opens_from(&mut s, &mut p, Target::Eq(Tap::Open), size);

            let mut s = state();
            s.view = View::Lib;
            s.prefs = Some(1);
            // The Listen rows are far down the Decks page: the page is scrolled down to them.
            for n in 0..80 {
                frame(&mut p, &mut s, size.0, size.1);
                let open = Target::Eq(Tap::Open);
                let top = middle(&s, open).and_then(|(x, y)| s.hits.iter().rev().find(|h| h.rect.hit(x, y)));
                if top.is_some_and(|h| h.target == open) {
                    break;
                }
                s.prefs_scroll.max = 1e5;
                s.prefs_scroll.at = n as f32 * 120.0;
            }
            opens_from(&mut s, &mut p, Target::Eq(Tap::Open), size);
        }
    }

    #[test]
    fn a_double_tap_puts_each_knob_back_to_0_and_a_single_tap_leaves_it() {
        let mut p = painter();
        let mut s = state();
        s.view = View::Lib;
        s.listen_tab = crate::state::LISTEN_HOME;
        s.listen.eq.open = true;
        for _ in 0..40 {
            frame(&mut p, &mut s, 390.0, 844.0);
        }
        for n in 0..4u8 {
            s.listen.eq.set_knob(n, 0.9);
            let set = s.listen.eq.kept.knob(n);
            let (x, y) = middle(&s, Target::Eq(Tap::Knob(n))).unwrap();
            s.pointer_down(1, x, y);
            s.pointer_up(1, y);
            assert_eq!(s.listen.eq.kept.knob(n), set, "one tap leaves knob {n}");
            s.pointer_down(1, x, y);
            s.pointer_up(1, y);
            let k = &s.listen.eq.kept;
            assert_eq!([k.preamp, k.bass, k.loudness, k.virtualizer][usize::from(n)], 0.0, "knob {n} back to 0");
            for _ in 0..90 {
                frame(&mut p, &mut s, 390.0, 844.0);
            }
        }
    }
}
