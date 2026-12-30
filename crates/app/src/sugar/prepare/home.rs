//! Prepare's home: Make a set and Make a playlist first, the recent sets and lists made for the owner; the
//! parts one level down with live counts.

use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{ACCENT, DIM, INBOX, MIX, Mk, Prep, Prepare, SETS, SONGS, TEXT};
use crate::listen::glass::{self, Mark, WHITE};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

const TITLE: Style = Style::new(30.0, Weight::Bold, TEXT);
const SAY: Style = Style::new(13.0, Weight::Regular, DIM);
const BIG: Style = Style::new(20.0, Weight::Bold, TEXT);
const HEADING: Style = Style::new(13.0, Weight::Bold, rgb(0xf4efff));
const SMALL: Style = Style::new(13.0, Weight::Semibold, TEXT);
/// The colour each part goes by, here and in the head.
pub(super) const TINTS: [u32; 4] = [rgb(0x4fd8ff), ACCENT, rgb(0xa98bff), rgb(0xffb74d)];
/// How long the cards take to settle in when the home is come back to; a still home draws nothing new.
const ENTER: f32 = 0.9;
use super::look::FINGER;

/// The home screen's own state, one field of [`Prepare`].
#[derive(Debug, Default)]
pub(super) struct Home {
    /// A part was opened from here; the home button brings it back.
    pub(super) out: bool,
    since: Option<Instant>,
    calm: bool,
    hint: Option<bool>,
    /// What was last heard; once the music stops its clock runs on slowly from there.
    heard: Heard,
    /// When the music was last heard and the beats it stood at: the slow drift counts on from them.
    hushed: Option<(Instant, f32)>,
    /// The library's songs played lately, the last first, and the plays and library they were read from.
    played: (u64, usize, Vec<usize>),
}

/// Beats a second the quiet home's ground drifts by: the floor creeps a line in four seconds.
const DRIFT: f32 = 0.25;
/// Seconds one slow breath of the quiet home's sun takes.
const BREATH: f32 = 8.0;

/// What the home hears of the deck playing: bass, middle, top and the beat's hit, and the beats gone by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Heard {
    levels: [f32; 4],
    beats: f32,
}

/// The first deck playing, its levels eased over the last moments as the player's pictures take them.
fn heard(s: &State) -> Option<Heard> {
    let d = (0..s.decks.len()).find(|&d| s.telemetry.decks.get(d).is_some_and(|t| t.playing))?;
    let l = s.decks[d].loaded.as_ref()?;
    let pos = s.telemetry.decks[d].position.max(0.0);
    let at = pos as usize / crate::state::DETAIL_FRAMES;
    let mut lv = [0.0f32; 3];
    for (k, share) in [0.4, 0.3, 0.2, 0.1].into_iter().enumerate() {
        if let Some(b) = l.detail.get(at.saturating_sub(k)) {
            for (v, x) in lv.iter_mut().zip([b[1], b[2], b[3]]) {
                *v += f32::from(x) / 255.0 * share;
            }
        }
    }
    // Without a grid the floor keeps a walking 120 a minute.
    let beats = l.grid.map_or(pos / f64::from(l.rate.max(1)) * 2.0, |g| (pos - g.first_beat) / g.beat_frames(l.rate));
    let hit = (1.0 - beats.rem_euclid(1.0) as f32).powi(4) * (0.3 + lv[0]);
    Some(Heard { levels: [lv[0], lv[1], lv[2], hit.min(1.0)], beats: beats.rem_euclid(64.0) as f32 })
}

/// A header's light coming on once, as a tube does: a few blinks, then steady.
fn flicker(t: f32) -> u32 {
    const ON: [bool; 10] = [false, true, false, false, true, true, false, true, true, true];
    let k = ((t - 0.2) / 0.5 * 10.0).floor();
    if k < 0.0 || !ON.get(k as usize).copied().unwrap_or(true) { 0x30 } else { 0xff }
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

/// The deep ground of Prepare: a dark fall of colour and two soft lights, or on the home a sun over a neon floor
/// moving with the music.
pub(super) fn backdrop(p: &mut Painter, r: Rect, ground: Option<Heard>) {
    if let Some(g) = ground {
        p.vapor((r.x, r.y, r.w, r.h), g.beats, g.levels, [rgb(0x3a1466), ACCENT, TINTS[0]]);
        return;
    }
    p.gradient(r.x, r.y, r.w, r.h, 0.0, rgb(0x15111d), rgb(0x060609), 0.0, 0);
    let big = r.w.max(r.h);
    p.glow(r.x + r.w * 0.62, r.y - big * 0.25, big * 0.5, big * 0.45, big * 0.25, big * 0.18, fade(ACCENT, 0x1c));
    p.glow(r.x - big * 0.2, r.y + r.h * 0.55, big * 0.5, big * 0.4, big * 0.2, big * 0.2, fade(rgb(0x5b3cff), 0x16));
}

/// A neon edge about `r`: lit in `tint` while pressed, and split into magenta and cyan a moment on a hit.
fn neon(p: &mut Painter, r: Rect, radius: f32, tint: u32, hit: f32, down: bool) {
    if down {
        p.glow(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0, radius + 2.0, 14.0, fade(tint, 0x70));
        p.outlined(r.x, r.y, r.w, r.h, radius, 0, 1.5, tint);
    }
    if hit > 0.15 {
        let (o, a) = (hit * 2.0, (hit * 120.0) as u32);
        p.outlined(r.x - o, r.y, r.w, r.h, radius, 0, 1.0, fade(ACCENT, a));
        p.outlined(r.x + o, r.y, r.w, r.h, radius, 0, 1.0, fade(TINTS[0], a));
    }
}

/// A glass card lifted off the ground: a shadow, the pane, a lit top edge and a breath of its colour.
fn card(p: &mut Painter, r: Rect, tint: u32, k: f32, (down, hit): (bool, f32)) {
    p.glow(r.x + 6.0, r.y + 14.0, r.w - 12.0, r.h - 6.0, 22.0, 26.0, fade(rgb(0x000000), 0x70));
    glass::pane_with(p, r, 22.0, tint, k);
    let fill = if down { fade(tint, 0x22) } else { fade(tint, 0x0c) };
    p.gradient(r.x, r.y, r.w, r.h, 22.0, fill, fade(rgb(0x000000), 0x30), 1.0, fade(WHITE, 0x1a));
    p.gradient(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h * 0.4, 21.0, fade(WHITE, 0x10), fade(WHITE, 0x00), 0.0, 0);
    p.glow(r.x + r.w * 0.2, r.y - 1.0, r.w * 0.6, 2.0, 1.0, 3.0, fade(tint, 0x90));
    neon(p, r, 22.0, tint, hit, down);
}

impl Prepare {
    pub(super) fn home_moving(&self) -> bool {
        let h = &self.home;
        if h.out || h.calm {
            return false;
        }
        let t = h.since.map_or(0.0, |s| crate::clock::elapsed(s).as_secs_f32());
        t < ENTER
    }

    /// Back home: the cards settle in again.
    /// Whether the home shows with nothing playing and Calm off, its ground drifting slowly by itself.
    pub(super) fn home_drifting(&self, s: &State) -> bool {
        !self.home.out && !s.settings.on(crate::settings::Opt::Calm) && !s.telemetry.decks.iter().any(|d| d.playing)
    }

    /// The home's ground this frame: the music heard; with none, a slow drift on from the last of it, the sun
    /// breathing faintly; under Calm, the last of it held still.
    pub(super) fn ground(&mut self, s: &State) -> Heard {
        let calm = s.settings.on(crate::settings::Opt::Calm);
        let h = &mut self.home;
        match heard(s) {
            Some(now) if !calm => (h.heard, h.hushed) = (now, None),
            Some(_) => h.heard.levels = [0.0; 4],
            None if calm => {
                h.hushed = None;
                h.heard.levels = [0.0; 4];
            }
            None => {
                let (at, from) = *h.hushed.get_or_insert((crate::clock::now(), h.heard.beats));
                let t = crate::clock::elapsed(at).as_secs_f32();
                let breath = 0.5 - 0.5 * (t * std::f32::consts::TAU / BREATH).cos();
                h.heard = Heard { levels: [0.12 * breath, 0.0, 0.0, 0.0], beats: (from + t * DRIFT).rem_euclid(64.0) };
            }
        }
        h.heard
    }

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
            Prep::Recent(i) if i < self.sets.sets.len() => {
                self.hint_read();
                self.open = i;
                self.press(s, Prep::Section(SETS));
                self.press(s, Prep::OpenSet(i));
            }
            Prep::Card(n) => {
                self.hint_read();
                self.press(s, Prep::Section(n));
            }
            Prep::Played(i) if i < s.entries.len() => {
                self.hint_read();
                self.press(s, Prep::Section(SONGS));
                self.press(s, Prep::Row(i));
                self.find.follow = true;
            }
            Prep::EditTrack => {
                self.hint_read();
                if self.picked.is_none() {
                    self.picked = s.entries.iter().find_map(|e| e.path()).map(|p| p.to_string_lossy().into_owned());
                }
                self.press(s, Prep::Section(SONGS));
                self.press(s, Prep::Track(super::Tk::Open));
            }
            _ => return false,
        }
        true
    }

    pub(super) fn home_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.make_known(s);
        let h = &mut self.home;
        h.calm = s.settings.on(crate::settings::Opt::Calm);
        let hint = *h.hint.get_or_insert_with(|| !super::folder().is_some_and(|d| d.join("home-hint-read").exists()));
        let t = match h.since {
            Some(at) if !h.calm => crate::clock::elapsed(at).as_secs_f32(),
            _ => ENTER,
        };
        // On its side: making on the left, the parts on the right.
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
            card(p, b, tint, k_in.min(1.0), (down, self.home.heard.levels[3]));
            let mid = b.y + b.h * 0.5;
            glass::mark(p, if k == 0 { Mark::Wave } else { Mark::Library }, (b.x + 34.0, mid), 12.0, tint);
            p.text_in(b.x + 60.0, mid + 2.0, b.w - 76.0, BIG, name);
            p.text_in(b.x + 60.0, mid + 24.0, b.w - 76.0, SAY, say);
            hit(s, b, Target::Prepare(Prep::Make(mk)));
        }
        let mut y = r.y + bh + 26.0;
        let lit = Style { colour: fade(HEADING.colour, flicker(t)), ..HEADING };
        // Under the cards' shadow the header sits on a dark of its own, so it reads clearly.
        let under = Style { colour: fade(rgb(0x000000), 0xb0), ..HEADING };
        p.text(r.x + 1.0, y + 1.5, under, "RECENT SETS");
        p.text(r.x, y, lit, "RECENT SETS");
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
                neon(p, b, 14.0, ACCENT, 0.0, down);
                p.text_in(b.x + 14.0, b.y + 24.0, b.w - 28.0, SMALL, &st.name);
                let mins = if st.minutes > 0 { format!(", {} min", st.minutes) } else { String::new() };
                p.text_in(b.x + 14.0, b.y + 43.0, b.w - 28.0, SAY, &format!("{} songs{mins}", st.songs.len()));
                hit(s, b, Target::Prepare(Prep::Recent(i)));
            }
            y += 56.0 + 6.0;
        }
        if y + 22.0 + FINGER <= r.y + r.h && !self.maker.suggested.is_empty() {
            y += 18.0;
            p.text(r.x, y, lit, "SUGGESTED FOR YOU");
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
                neon(p, Rect::new(b.x, b.y + 4.0, b.w, b.h - 8.0), 18.0, rgb(0x4fd8ff), 0.0, down);
                crate::theme::centred(p, b, SMALL, &l.name);
                hit(s, b, Target::Prepare(Prep::Make(Mk::Suggest(n))));
                x += w + 8.0;
            }
            y += FINGER + 8.0;
        }
        self.home_played(p, s, Rect::new(r.x, y + 18.0, r.w, r.y + r.h - y - 18.0), lit);
    }

    /// The songs played lately, a row of them, each opening the song in the list.
    fn home_played(&mut self, p: &mut Painter, s: &mut State, r: Rect, lit: Style) {
        let at = (s.plays.rev, s.entries.len());
        if (self.home.played.0, self.home.played.1) != at {
            let keys = s.plays.recent();
            let mut found: Vec<usize> = Vec::new();
            for k in keys.iter().take(40) {
                if let Some(i) = s.entries.iter().position(|e| crate::state::key_of(e) == *k) {
                    found.push(i);
                }
                if found.len() == 8 {
                    break;
                }
            }
            self.home.played = (at.0, at.1, found);
        }
        if self.home.played.2.is_empty() || r.h < 22.0 + FINGER {
            return;
        }
        p.text(r.x, r.y, lit, "PLAYED LATELY");
        let mut x = r.x;
        let y = r.y + 8.0;
        for &i in &self.home.played.2 {
            let e = &s.entries[i];
            let w = (p.text_width(SMALL, &e.title) + 52.0).clamp(FINGER * 2.0, 240.0);
            if x + w > r.x + r.w {
                break;
            }
            let b = Rect::new(x, y, w, FINGER);
            let down = s.pressed(Target::Prepare(Prep::Played(i)));
            let tint = TINTS[usize::from(SONGS)];
            let body = Rect::new(b.x, b.y + 4.0, b.w, b.h - 8.0);
            p.outlined(
                body.x,
                body.y,
                body.w,
                body.h,
                18.0,
                fade(tint, if down { 0x40 } else { 0x12 }),
                1.0,
                fade(tint, 0x50),
            );
            neon(p, body, 18.0, tint, 0.0, down);
            glass::mark(p, Mark::Clock, (b.x + 20.0, b.y + b.h * 0.5), 7.0, tint);
            p.text_in(b.x + 36.0, b.y + b.h * 0.5 + 5.0, b.w - 50.0, SMALL, &e.title);
            hit(s, b, Target::Prepare(Prep::Played(i)));
            x += w + 8.0;
        }
    }

    /// The parts one level down, each a row with its count.
    fn home_side(&mut self, p: &mut Painter, s: &mut State, r: Rect, t: f32) {
        self.mix.refresh();
        let rows_h = FINGER + 4.0;
        let (sets, mixes) = (self.sets.sets.len(), self.mix.mixes.mixes.len());
        let (done, all) = (self.pool.len(), s.entries.len());
        let (needs, _) = self.inbox_summary(s);
        let rows: [(Prep, Mark, &str, String, u32); 5] = [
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
            (Prep::EditTrack, Mark::Note, "Edit a track", "cues, grid, key".into(), rgb(0x7ee0a0)),
        ];
        let k_in = spring((t - 0.2) / ENTER).clamp(0.0, 1.0);
        let mut y = r.y;
        for (tg, icon, name, foot, tint) in rows {
            let b = Rect::new(r.x + (1.0 - k_in) * 20.0, y, r.w, FINGER);
            let down = s.pressed(Target::Prepare(tg));
            p.outlined(b.x, b.y, b.w, b.h, 14.0, fade(tint, if down { 0x30 } else { 0x0e }), 1.0, fade(WHITE, 0x1c));
            neon(p, b, 14.0, tint, 0.0, down);
            glass::mark(p, icon, (b.x + 22.0, b.y + b.h * 0.5), 8.0, tint);
            let fw = p.text_width(SAY, &foot);
            p.text_in(b.x + 42.0, b.y + b.h * 0.5 + 5.0, b.w - 60.0 - fw, SMALL, name);
            p.text(b.x + b.w - 14.0 - fw, b.y + b.h * 0.5 + 5.0, Style { colour: tint, ..SAY }, &foot);
            hit(s, b, Target::Prepare(tg));
            y += rows_h;
        }
        self.home_glance(p, s, Rect::new(r.x + (1.0 - k_in) * 20.0, y + 12.0, r.w, r.y + r.h - y - 12.0));
    }

    /// The library at a glance under the parts: what is ready, rated, held and played.
    fn home_glance(&mut self, p: &mut Painter, s: &State, r: Rect) {
        let lines = 4.0;
        let h = 34.0 + lines * 22.0;
        if r.h < h || s.entries.is_empty() {
            return;
        }
        self.find.marks.ready_up();
        let (ready, rated) = self.find.marks.glance();
        let held = self.find.marks.shortlist().len();
        let all = s.entries.len();
        p.outlined(r.x, r.y, r.w, h, 14.0, fade(rgb(0x000000), 0x50), 1.0, fade(WHITE, 0x14));
        p.text(r.x + 14.0, r.y + 22.0, Style { colour: DIM, ..super::look::HEAD }, "AT A GLANCE");
        let rows = [
            ("Ready to play", ready, rgb(0x30c158)),
            ("With stars", rated, super::look::STAR),
            ("On the shortlist", held, TINTS[0]),
            ("Played, all time", s.plays.all.len(), ACCENT),
        ];
        for (k, (name, n, tint)) in rows.into_iter().enumerate() {
            let y = r.y + 34.0 + k as f32 * 22.0;
            let share = if k == 3 { 0.0 } else { n as f32 / all.max(1) as f32 };
            let nw = p.text_width(SMALL, &n.to_string());
            p.text_in(r.x + 14.0, y + 10.0, r.w - 100.0, SAY, name);
            p.text(r.x + r.w - 14.0 - nw, y + 10.0, Style { colour: tint, ..SMALL }, &n.to_string());
            if share > 0.0 {
                let bw = r.w - 28.0;
                p.rect(r.x + 14.0, y + 15.0, bw, 2.0, 1.0, fade(WHITE, 0x12));
                p.rect(r.x + 14.0, y + 15.0, bw * share.min(1.0), 2.0, 1.0, tint);
            }
        }
    }
}
