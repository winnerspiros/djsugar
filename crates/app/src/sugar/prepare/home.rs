//! Prepare's home: Make a set and Make a playlist first, the recent sets and lists made for the owner; the
//! parts one level down with live counts, and a small library map in depth only when asked.

use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{ACCENT, DIM, INBOX, MIX, Mk, Prep, Prepare, SETS, SONGS, TEXT};
use crate::listen::glass::{self, Mark, WHITE, mix};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

const TITLE: Style = Style::new(30.0, Weight::Bold, TEXT);
const NAME: Style = Style::new(19.0, Weight::Semibold, TEXT);
const SAY: Style = Style::new(13.0, Weight::Regular, DIM);
const BIG: Style = Style::new(20.0, Weight::Bold, TEXT);
const HEADING: Style = Style::new(13.0, Weight::Bold, DIM);
const SMALL: Style = Style::new(13.0, Weight::Semibold, TEXT);
/// The colour each part goes by, here and in the head.
pub(super) const TINTS: [u32; 4] = [rgb(0x4fd8ff), ACCENT, rgb(0xa98bff), rgb(0xffb74d)];
/// How long the cards take to settle in when the home is come back to; a still home draws nothing new.
const ENTER: f32 = 0.9;
/// Most songs drawn on the map; a larger library is sampled evenly.
const DOTS: usize = 700;
const FINGER: f32 = 48.0;

/// A song on the map: its row in the library, tempo, energy 0..1, and wheel place 1..12 (0 when unknown).
#[derive(Clone, Copy, Debug)]
struct Dot {
    row: usize,
    bpm: f32,
    energy: f32,
    wheel: u8,
}

/// The home screen's own state, one field of [`Prepare`].
#[derive(Debug, Default)]
pub(super) struct Home {
    /// A part was opened from here; the home button brings it back.
    pub(super) out: bool,
    since: Option<Instant>,
    last: Option<Instant>,
    yaw: f32,
    pitch: f32,
    spin: f32,
    moved: f32,
    pub(super) flat: bool,
    /// The library map shown, small, beside the parts; put away until asked.
    pub(super) map: bool,
    calm: bool,
    hint: Option<bool>,
    dots: Vec<Dot>,
    dots_at: (usize, usize),
}

/// A spring settling on 1 with one soft overshoot.
fn spring(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    1.0 - (-6.5 * t).exp() * (9.0 * t).cos()
}

fn hue(h: f32) -> u32 {
    let h = h.rem_euclid(1.0) * 6.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    let c = |v: f32| (90.0 + v * 165.0) as u32;
    rgb(c(r) << 16 | c(g) << 8 | c(b))
}

/// The colour of a place on the key wheel; neighbours on the wheel are neighbours in colour.
pub(super) fn key_colour(wheel: u8) -> u32 {
    if wheel == 0 { rgb(0x9a9aa6) } else { hue(f32::from(wheel - 1) / 12.0) }
}

/// The deep ground of Prepare: a dark fall of colour, two soft lights, and on the home a floor of lines.
pub(super) fn backdrop(p: &mut Painter, r: Rect, floor: bool) {
    p.gradient(r.x, r.y, r.w, r.h, 0.0, rgb(0x15111d), rgb(0x060609), 0.0, 0);
    let big = r.w.max(r.h);
    p.glow(r.x + r.w * 0.62, r.y - big * 0.25, big * 0.5, big * 0.45, big * 0.25, big * 0.18, fade(ACCENT, 0x1c));
    p.glow(r.x - big * 0.2, r.y + r.h * 0.55, big * 0.5, big * 0.4, big * 0.2, big * 0.2, fade(rgb(0x5b3cff), 0x16));
    if !floor {
        return;
    }
    let horizon = r.y + r.h * 0.78;
    let mid = r.x + r.w * 0.5;
    for k in -6..=6 {
        let x = mid + k as f32 * r.w * 0.16;
        p.line((mid + k as f32 * r.w * 0.03, horizon), (x, r.y + r.h), 1.0, fade(WHITE, 0x08));
    }
    for k in 0..4 {
        let y = horizon + (r.y + r.h - horizon) * (k as f32 / 4.0).powi(2);
        p.rect(r.x, y, r.w, 1.0, 0.0, fade(WHITE, 0x07));
    }
}

/// A glass card lifted off the ground: a shadow, the pane, a lit top edge and a breath of its colour.
fn card(p: &mut Painter, r: Rect, tint: u32, k: f32, down: bool) {
    p.glow(r.x + 6.0, r.y + 14.0, r.w - 12.0, r.h - 6.0, 22.0, 26.0, fade(rgb(0x000000), 0x70));
    glass::pane_with(p, r, 22.0, tint, k);
    let fill = if down { fade(tint, 0x22) } else { fade(tint, 0x0c) };
    p.gradient(r.x, r.y, r.w, r.h, 22.0, fill, fade(rgb(0x000000), 0x30), 1.0, fade(WHITE, 0x1a));
    p.gradient(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h * 0.4, 21.0, fade(WHITE, 0x10), fade(WHITE, 0x00), 0.0, 0);
    p.glow(r.x + r.w * 0.2, r.y - 1.0, r.w * 0.6, 2.0, 1.0, 3.0, fade(tint, 0x90));
}

/// Words broken into lines no wider than `room`, at spaces.
fn wrap(p: &Painter, st: Style, words: &str, room: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for w in words.split(' ') {
        match lines.last_mut() {
            Some(l) if p.text_width(st, &format!("{l} {w}")) <= room => {
                l.push(' ');
                l.push_str(w);
            }
            _ => lines.push(w.to_string()),
        }
    }
    lines
}

impl Prepare {
    pub(super) fn home_moving(&self) -> bool {
        let h = &self.home;
        if h.out || h.calm {
            return false;
        }
        let t = h.since.map_or(0.0, |s| crate::clock::elapsed(s).as_secs_f32());
        t < ENTER || (h.map && !h.flat && h.spin.abs() > 0.02)
    }

    /// Back home: the cards settle in again.
    pub(super) fn go_home(&mut self) {
        self.home.out = false;
        self.maker.open = false;
        self.home.since = Some(crate::clock::now());
        self.sheet = false;
    }

    /// The first part opened says the hint was read, for good.
    pub(super) fn hint_read(&mut self) {
        if self.home.hint != Some(false) {
            self.home.hint = Some(false);
            if let Some(d) = super::folder() {
                let _ = std::fs::create_dir_all(&d);
                let _ = std::fs::write(d.join("home-hint-read"), b"1");
            }
        }
    }

    pub(super) fn home_press(&mut self, s: &mut State, t: Prep) -> bool {
        match t {
            Prep::Home => self.go_home(),
            Prep::Hint => self.hint_read(),
            Prep::Flat => self.home.flat = !self.home.flat,
            Prep::Map => self.home.map = !self.home.map,
            Prep::Recent(i) if i < self.sets.sets.len() => {
                self.hint_read();
                self.open = i;
                self.press(s, Prep::Section(SETS));
                self.press(s, Prep::OpenSet(i));
            }
            Prep::Orbit | Prep::Dot(_) => {
                self.home.moved = 0.0;
                self.home.spin = 0.0;
            }
            Prep::Card(n) => {
                self.hint_read();
                self.press(s, Prep::Section(n));
            }
            Prep::EditTrack => {
                self.hint_read();
                if self.picked.is_none() {
                    let first = self.home.dots.first().map(|d| d.row).unwrap_or(0);
                    self.picked = s.entries.get(first).and_then(|e| e.path()).map(|p| p.to_string_lossy().into_owned());
                }
                self.press(s, Prep::Section(SONGS));
                self.press(s, Prep::Track(super::Tk::Open));
            }
            _ => return false,
        }
        true
    }

    pub(super) fn home_drag(&mut self, t: Prep, delta: (f32, f32)) -> bool {
        if !matches!(t, Prep::Orbit | Prep::Dot(_)) || self.home.flat {
            return false;
        }
        let h = &mut self.home;
        h.yaw += delta.0 * 0.008;
        h.pitch = (h.pitch + delta.1 * 0.005).clamp(-0.3, 0.75);
        h.spin = delta.0 * 0.008 * 60.0;
        h.moved += delta.0.abs() + delta.1.abs();
        true
    }

    /// A dot tapped, not turned, opens its song in the library.
    pub(super) fn home_release(&mut self, s: &mut State, t: Prep) -> bool {
        match t {
            Prep::Dot(row) if self.home.moved < 10.0 || self.home.flat => {
                self.hint_read();
                self.press(s, Prep::Section(SONGS));
                self.press(s, Prep::Row(row));
                true
            }
            Prep::Orbit | Prep::Dot(_) => true,
            _ => false,
        }
    }

    fn home_dots(&mut self, s: &State) {
        let at = (s.entries.len(), self.pool.len());
        if at == self.home.dots_at {
            return;
        }
        self.home.dots_at = at;
        let all: Vec<Dot> = (s.entries.iter().enumerate())
            .filter_map(|(row, e)| {
                let path = e.path()?.to_string_lossy();
                let pick = self.pool.get(*self.pooled.get(path.as_ref())?)?;
                let tr = &pick.traits;
                (tr.bpm > 0.0).then(|| Dot {
                    row,
                    bpm: tr.bpm,
                    energy: tr.energy,
                    wheel: tr.key.map_or(0, djsugar_engine::key::Key::camelot_number),
                })
            })
            .collect();
        let step = all.len().div_ceil(DOTS).max(1);
        self.home.dots = all.into_iter().step_by(step).collect();
    }

    pub(super) fn home_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.home_dots(s);
        self.make_known(s);
        let now = crate::clock::now();
        let h = &mut self.home;
        h.calm = s.settings.on(crate::settings::Opt::Calm);
        let hint = *h.hint.get_or_insert_with(|| !super::folder().is_some_and(|d| d.join("home-hint-read").exists()));
        let t = match h.since {
            Some(at) if !h.calm => crate::clock::elapsed(at).as_secs_f32(),
            _ => ENTER,
        };
        let dt = h.last.map_or(0.0, |l| crate::clock::elapsed(l).as_secs_f32().min(0.05));
        h.last = Some(now);
        if !h.calm && !h.flat && h.map {
            h.yaw += h.spin * dt;
            h.spin *= (-2.5 * dt).exp();
        }
        // On its side: making on the left, the parts and the small map on the right.
        let short = r.h < 560.0;
        let pad = if short { 16.0 } else { 32.0 };
        let inner = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2.0, r.h - pad * 2.0);
        let side = (inner.w * 0.3).clamp(220.0, 380.0);
        let main = Rect::new(inner.x, inner.y, inner.w - side - 16.0, inner.h);
        let title = if short { Style { px: 24.0, ..TITLE } } else { TITLE };
        let rise = (1.0 - spring(t / ENTER)) * 18.0;
        let tw = p.text(main.x, main.y + title.px * 0.8 + rise, title, "Get ready to play");
        if hint {
            let x = main.x + tw + 24.0;
            self.home_hint(p, s, Rect::new(x, main.y - 8.0, main.x + main.w - x, 62.0));
        }
        let y = main.y + title.px * 0.8 + if short { 24.0 } else { 34.0 };
        self.home_start(p, s, Rect::new(main.x, y, main.w, main.y + main.h - y), t);
        self.home_side(p, s, Rect::new(main.x + main.w + 16.0, inner.y, side, inner.h), t);
    }

    fn home_hint(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let b = Rect::new(r.x, r.y, r.w, r.h - 14.0);
        let ok = Rect::new(b.x + b.w - 96.0, b.y + (b.h - FINGER) * 0.5, 88.0, FINGER);
        let room = ok.x - b.x - 56.0;
        if room < 140.0 {
            return;
        }
        p.outlined(b.x, b.y, b.w, b.h, 16.0, fade(ACCENT, 0x14), 1.0, fade(ACCENT, 0x55));
        glass::mark(p, Mark::Bolt, (b.x + 26.0, b.y + b.h * 0.5), 9.0, ACCENT);
        let (first, then) = if p.text_width(SMALL, "New here? Tap Make a set and say what you want.") > room {
            ("New here? Tap Make a set,", "then say what you want.")
        } else {
            ("New here? Tap Make a set and say what you want.", "Songs are chosen to mix well; change them with a tap.")
        };
        p.text_in(b.x + 46.0, b.y + b.h * 0.5 - 3.0, room, SMALL, first);
        p.text_in(b.x + 46.0, b.y + b.h * 0.5 + 15.0, room, SAY, then);
        let down = s.pressed(Target::Prepare(Prep::Hint));
        let fill = if down { ACCENT } else { fade(ACCENT, 0x30) };
        p.rect(ok.x, ok.y + 6.0, ok.w, ok.h - 12.0, (ok.h - 12.0) * 0.5, fill);
        crate::theme::centred(p, ok, SMALL, "Got it");
        hit(s, ok, Target::Prepare(Prep::Hint));
    }

    /// The two big ways in, the sets made lately and the lists made for the owner.
    fn home_start(&mut self, p: &mut Painter, s: &mut State, r: Rect, t: f32) {
        let gap = 12.0;
        let bh = (r.h * 0.34).clamp(80.0, 150.0);
        let bw = (r.w - gap) * 0.5;
        let big = [
            (Mk::Start(false), "Make a set", "Say it: Greek party 2h peak at 1h", ACCENT),
            (Mk::Start(true), "Make a playlist", "Smart lists that stay fresh", rgb(0x4fd8ff)),
        ];
        for (k, (mk, name, say, tint)) in big.into_iter().enumerate() {
            let k_in = spring((t - k as f32 * 0.07) / ENTER).clamp(0.0, 1.2);
            let b = Rect::new(r.x + k as f32 * (bw + gap), r.y + (1.0 - k_in) * 20.0, bw, bh);
            let down = s.pressed(Target::Prepare(Prep::Make(mk)));
            card(p, b, tint, k_in.min(1.0), down);
            let mid = b.y + b.h * 0.5;
            glass::mark(p, if k == 0 { Mark::Wave } else { Mark::Library }, (b.x + 34.0, mid), 12.0, tint);
            p.text_in(b.x + 60.0, mid + 2.0, b.w - 76.0, BIG, name);
            p.text_in(b.x + 60.0, mid + 24.0, b.w - 76.0, SAY, say);
            hit(s, b, Target::Prepare(Prep::Make(mk)));
        }
        let mut y = r.y + bh + 26.0;
        p.text(r.x, y, HEADING, "RECENT SETS");
        y += 8.0;
        let sets = &self.sets.sets;
        if sets.is_empty() {
            p.text_in(r.x, y + 26.0, r.w, SAY, "Your sets show here once made.");
            y += 40.0;
        } else {
            let n = sets.len().min(3);
            let cw = (r.w - gap * (n as f32 - 1.0)) / n as f32;
            for (k, i) in (0..sets.len()).rev().take(n).enumerate() {
                let st = &sets[i];
                let b = Rect::new(r.x + k as f32 * (cw + gap), y, cw, 56.0);
                let down = s.pressed(Target::Prepare(Prep::Recent(i)));
                p.outlined(
                    b.x,
                    b.y,
                    b.w,
                    b.h,
                    14.0,
                    fade(WHITE, if down { 0x22 } else { 0x0c }),
                    1.0,
                    fade(WHITE, 0x22),
                );
                p.text_in(b.x + 14.0, b.y + 24.0, b.w - 28.0, SMALL, &st.name);
                let mins = if st.minutes > 0 { format!(", {} min", st.minutes) } else { String::new() };
                p.text_in(b.x + 14.0, b.y + 43.0, b.w - 28.0, SAY, &format!("{} songs{mins}", st.songs.len()));
                hit(s, b, Target::Prepare(Prep::Recent(i)));
            }
            y += 56.0 + 6.0;
        }
        if y + 22.0 + FINGER > r.y + r.h || self.maker.suggested.is_empty() {
            return;
        }
        y += 18.0;
        p.text(r.x, y, HEADING, "SUGGESTED FOR YOU");
        y += 8.0;
        let mut x = r.x;
        for (n, l) in self.maker.suggested.iter().enumerate() {
            let w = (p.text_width(SMALL, &l.name) + 30.0).max(FINGER);
            if x + w > r.x + r.w {
                break;
            }
            let b = Rect::new(x, y, w, FINGER);
            let down = s.pressed(Target::Prepare(Prep::Make(Mk::Suggest(n))));
            p.outlined(
                b.x,
                b.y + 4.0,
                b.w,
                b.h - 8.0,
                18.0,
                fade(rgb(0x4fd8ff), if down { 0x40 } else { 0x16 }),
                1.0,
                fade(rgb(0x4fd8ff), 0x60),
            );
            crate::theme::centred(p, b, SMALL, &l.name);
            hit(s, b, Target::Prepare(Prep::Make(Mk::Suggest(n))));
            x += w + 8.0;
        }
    }

    /// The parts one level down, each a row with its count, and the library map, small, when asked.
    fn home_side(&mut self, p: &mut Painter, s: &mut State, r: Rect, t: f32) {
        self.mix.refresh();
        let rows_h = FINGER + 4.0;
        let (sets, mixes) = (self.sets.sets.len(), self.mix.mixes.mixes.len());
        let (done, all) = (self.pool.len(), s.entries.len());
        let (needs, _) = self.inbox_summary(s);
        let mut rows: Vec<(Prep, Mark, &str, String, u32)> = vec![
            (Prep::Card(SONGS), Mark::Library, "Library", format!("{done} of {all} mapped"), TINTS[usize::from(SONGS)]),
            (Prep::Card(SETS), Mark::Wave, "Sets", sets.to_string(), TINTS[usize::from(SETS)]),
            (Prep::Card(MIX), Mark::Columns, "Mixes", mixes.to_string(), TINTS[usize::from(MIX)]),
            (
                Prep::Card(INBOX),
                Mark::Bolt,
                "Inbox",
                if needs == 0 { "all fixed".into() } else { format!("{needs} to fix") },
                TINTS[usize::from(INBOX)],
            ),
            (Prep::EditTrack, Mark::Columns, "Edit a track", String::new(), rgb(0xa98bff)),
        ];
        let map = self.home.map;
        rows.push((
            Prep::Map,
            Mark::Library,
            if map { "Hide the map" } else { "Library map" },
            String::new(),
            rgb(0x7a6bff),
        ));
        let k_in = spring((t - 0.2) / ENTER).clamp(0.0, 1.0);
        let shown: Vec<_> = if map { rows.split_off(rows.len() - 1) } else { rows };
        let mut y = r.y;
        for (tg, icon, name, foot, tint) in shown {
            let b = Rect::new(r.x + (1.0 - k_in) * 20.0, y, r.w, FINGER);
            let down = s.pressed(Target::Prepare(tg));
            p.outlined(b.x, b.y, b.w, b.h, 14.0, fade(tint, if down { 0x30 } else { 0x0e }), 1.0, fade(WHITE, 0x1c));
            glass::mark(p, icon, (b.x + 22.0, b.y + b.h * 0.5), 8.0, tint);
            let fw = p.text_width(SAY, &foot);
            p.text_in(b.x + 42.0, b.y + b.h * 0.5 + 5.0, b.w - 60.0 - fw, SMALL, name);
            p.text(b.x + b.w - 14.0 - fw, b.y + b.h * 0.5 + 5.0, Style { colour: tint, ..SAY }, &foot);
            hit(s, b, Target::Prepare(tg));
            y += rows_h;
        }
        let area = Rect::new(r.x, y + 4.0, r.w, (r.y + r.h - y - 4.0).min(260.0));
        if map && area.h >= 130.0 {
            self.home_map(p, s, area, t);
        }
    }

    fn home_map(&mut self, p: &mut Painter, s: &mut State, r: Rect, t: f32) {
        let k_in = spring((t - 0.25) / ENTER).clamp(0.0, 1.0);
        card(p, r, rgb(0x7a6bff), k_in, false);
        let flat = self.home.flat;
        p.text_in(r.x + 20.0, r.y + 34.0, r.w - 140.0, NAME, "Library map");
        let say = if r.w < 600.0 || r.h < 260.0 {
            "Drag to turn, tap a dot to open its song."
        } else if flat {
            "Each dot is a song: tempo across, energy up, key as colour. Tap one to open it."
        } else {
            "Each dot is a song: tempo across, energy up, key as colour. Drag to turn, tap to open."
        };
        let toggle = Rect::new(r.x + r.w - 112.0, r.y + 12.0, 96.0, FINGER);
        for (b, tg, words) in [(toggle, Prep::Flat, if flat { "Show 3D" } else { "Show flat" })] {
            if b.x < r.x + 20.0 + p.text_width(NAME, "Library map") + 8.0 {
                continue;
            }
            let tint = if s.pressed(Target::Prepare(tg)) { fade(WHITE, 0x30) } else { fade(WHITE, 0x12) };
            p.outlined(b.x, b.y + 6.0, b.w, b.h - 12.0, 18.0, tint, 1.0, fade(WHITE, 0x30));
            crate::theme::centred(p, b, SMALL, words);
            hit(s, b, Target::Prepare(tg));
        }
        let say_lines = wrap(p, SAY, say, if p.text_width(SAY, say) > r.w - 150.0 { r.w - 40.0 } else { r.w - 150.0 });
        let mut ly = r.y + if p.text_width(SAY, say) > r.w - 150.0 { 80.0 } else { 58.0 };
        for line in &say_lines {
            p.text_in(r.x + 20.0, ly, r.w - 40.0, SAY, line);
            ly += 18.0;
        }
        let area = Rect::new(r.x + 12.0, ly + 4.0, r.w - 24.0, r.y + r.h - ly - 40.0);
        hit(s, area, Target::Prepare(Prep::Orbit));
        if self.home.dots.is_empty() {
            let w = p.text_width(SAY, "Songs appear here as they are mapped.");
            p.text(area.x + (area.w - w) * 0.5, area.y + area.h * 0.5, SAY, "Songs appear here as they are mapped.");
        }
        let h = &self.home;
        let (yaw, pitch) = (h.yaw + 0.55, h.pitch + 0.42);
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let mid = (area.x + area.w * 0.5, area.y + area.h * if flat { 0.5 } else { 0.47 });
        let f = if flat { (area.w * 0.45).min(area.h * 0.62) } else { (area.w * 0.33).min(area.h / 2.5) };
        let fx = if flat { area.w * 0.45 } else { f };
        let to = |v: [f32; 3]| -> (f32, f32, f32) {
            if flat {
                return (mid.0 + v[0] * fx, mid.1 - v[1] * f * 0.72, 1.0);
            }
            let x = v[0] * cy + v[2] * sy;
            let z = -v[0] * sy + v[2] * cy;
            let y = v[1] * cp - z * sp;
            let z = v[1] * sp + z * cp;
            let k = 3.6 / (3.6 + z);
            (mid.0 + x * f * k, mid.1 - y * f * k, k)
        };
        let place = |d: &Dot| -> [f32; 3] {
            let x = ((d.bpm - 125.0) / 50.0).clamp(-1.0, 1.0);
            let z = if d.wheel == 0 { 0.0 } else { (f32::from(d.wheel) - 6.5) / 5.5 };
            [x, d.energy.clamp(0.0, 1.0) * 2.0 - 1.0, z]
        };
        let ink = fade(WHITE, (0x2a as f32 * k_in) as u32);
        if flat {
            for k in 0..=4 {
                let a = to([-1.0, -1.0 + k as f32 * 0.5, 0.0]);
                let b = to([1.0, -1.0 + k as f32 * 0.5, 0.0]);
                p.rect(a.0, a.1, b.0 - a.0, 1.0, 0.0, ink);
            }
        } else {
            for k in 0..=4 {
                let v = -1.0 + k as f32 * 0.5;
                p.line(
                    (to([v, -1.0, -1.0]).0, to([v, -1.0, -1.0]).1),
                    (to([v, -1.0, 1.0]).0, to([v, -1.0, 1.0]).1),
                    1.0,
                    ink,
                );
                p.line(
                    (to([-1.0, -1.0, v]).0, to([-1.0, -1.0, v]).1),
                    (to([1.0, -1.0, v]).0, to([1.0, -1.0, v]).1),
                    1.0,
                    ink,
                );
            }
            let (a, b) = (to([-1.0, -1.0, -1.0]), to([-1.0, 1.0, -1.0]));
            p.line((a.0, a.1), (b.0, b.1), 1.2, fade(WHITE, (0x50 as f32 * k_in) as u32));
        }
        // Far songs first so near ones lie over them and take the finger.
        let mut shown: Vec<(f32, f32, f32, Dot)> = h
            .dots
            .iter()
            .map(|d| {
                let (x, y, k) = to(place(d));
                (x, y, k, *d)
            })
            .collect();
        shown.sort_by(|a, b| a.2.total_cmp(&b.2));
        for &(x, y, k, d) in &shown {
            let c = key_colour(d.wheel);
            if !flat {
                let (fx, fy, _) = to([place(&d)[0], -1.0, place(&d)[2]]);
                p.rect(fx - 3.0 * k, fy - 1.0, 6.0 * k, 2.0, 1.0, fade(c, 0x30));
            }
            let size = if flat { 4.5 } else { (f * 0.028 * k * k).clamp(2.5, 9.0) };
            let alpha = (k_in * if flat { 230.0 } else { (130.0 + (k - 0.7) * 400.0).clamp(90.0, 255.0) }) as u32;
            p.glow(x - size * 2.0, y - size * 2.0, size * 4.0, size * 4.0, size * 2.0, size * 1.6, fade(c, alpha / 4));
            p.disc(x, y, size, fade(mix(c, WHITE, 0.45), alpha), fade(c, alpha));
            if area.hit(x, y) {
                hit(
                    s,
                    Rect::new(x - FINGER * 0.5, y - FINGER * 0.5, FINGER, FINGER),
                    Target::Prepare(Prep::Dot(d.row)),
                );
            }
        }
        // What the axes mean, in words.
        let foot = r.y + r.h - 16.0;
        let lab = Style { colour: fade(TEXT, 0xb0), ..SAY };
        let (a, b) = (to([-1.0, -1.0, 1.0]), to([1.0, -1.0, 1.0]));
        let top = to([-1.0, 1.0, if flat { 0.0 } else { -1.0 }]);
        p.text_in(top.0 + 6.0, top.1 + 4.0, 140.0, lab, "more energy");
        if b.0 - a.0 > 220.0 {
            p.text_in(a.0 - 10.0, a.1 + 18.0, 140.0, lab, "75 BPM");
            let w = p.text_width(lab, "175 BPM");
            p.text_in(b.0 - w + 10.0, b.1 + 18.0, 140.0, lab, "175 BPM");
        }
        let legend = "slower  ->  faster";
        p.text_in(r.x + 20.0, foot, r.w * 0.5, lab, legend);
        if r.w < 420.0 {
            return;
        }
        let kx = r.x + r.w - 20.0 - 12.0 * 12.0;
        p.text_in(kx - p.text_width(lab, "key") - 10.0, foot, 60.0, lab, "key");
        for n in 1..=12u8 {
            p.disc(kx + f32::from(n - 1) * 12.0 + 5.0, foot - 5.0, 4.5, key_colour(n), key_colour(n));
        }
    }
}
