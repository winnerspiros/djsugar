//! Create's shell beyond its bars: tempo tapped in, the master's level, sound and load in the transport, two views at
//! once with a seam between them, the line that says what is under the pointer, and the list of keys.

use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{self, Icon, Look, S2, S3, S4, SUGAR, TEXT, TOUCH};
use super::*;
use crate::create::look;
use crate::create::{SONG_PITCH, TEMPO as TEMPO_ID};

/// Taps further apart than this start a new tempo; this many of the last ones make it.
const PAUSE: Duration = Duration::from_millis(2000);
const TAPS: usize = 8;
/// Both views keep this much height, and the bar between them takes this much.
const LEAST: f32 = 220.0;
const SEAM: f32 = 44.0;
/// The least a view's own window is drawn at.
const WINDOW: (f32, f32) = (640.0, LEAST + SEAM);
/// The foot line's height.
pub(super) const FOOT: f32 = 24.0;

/// What a press in the shell touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sh {
    /// Taps in time set the tempo.
    Tap,
    /// The second view opened or shut, the view it shows, and the seam dragged between the two.
    Split,
    Under(u8),
    Seam,
    /// The second view lifted out into a window of its own over the first, or put back; the window's corner.
    Lift,
    Corner,
    /// The master's picture stepped on: its wave, spectrum and field.
    Scope,
    /// The list of keys opened or shut.
    Keys,
}

/// The shell's own state, one field of [`Create`].
#[derive(Debug)]
pub struct Shell {
    taps: Vec<Instant>,
    /// The view beside the one worked in, whether the one worked in is the lower, and the upper's share of the room.
    pub(super) other: Option<u8>,
    below: bool,
    share: f32,
    held: f32,
    /// The second view's window, while it is lifted out, and as a finger took it.
    window: Option<Rect>,
    taken: Rect,
    /// Where the two views and the room of both were last drawn.
    views: [Rect; 2],
    room: Rect,
    scope: u8,
    pub(super) keys: bool,
    keys_at: Option<Instant>,
    /// The load shown, following the engine's slowly enough to read.
    load: f32,
}

impl Default for Shell {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        Shell {
            taps: Vec::new(),
            other: None,
            below: false,
            share: 0.5,
            held: 0.5,
            window: None,
            taken: none,
            views: [none; 2],
            room: none,
            scope: 0,
            keys: false,
            keys_at: None,
            load: 0.0,
        }
    }
}

/// The tempo tapped so far, from the first of `taps` to the last, once there are two.
fn tapped(taps: &[Instant]) -> Option<f32> {
    let (first, last) = (taps.first()?, taps.last()?);
    let secs = last.duration_since(*first).as_secs_f32();
    (taps.len() > 1 && secs > 0.0).then(|| (taps.len() - 1) as f32 * 60.0 / secs)
}

impl Create {
    /// Whether the shell moves by itself: the list of keys easing in.
    pub(super) fn shell_moves(&self) -> bool {
        self.shell.keys_at.is_some_and(|t| crate::clock::elapsed(t) < kit::OPEN)
    }

    pub(super) fn shell_press(&mut self, t: Sh) {
        match t {
            Sh::Tap => self.tap_tempo(crate::clock::now()),
            Sh::Split => {
                let now = self.section;
                self.shell.below = false;
                self.shell.other = match self.shell.other {
                    Some(_) => None,
                    None => Some(if now == SONG { PIANO } else { SONG }),
                };
            }
            Sh::Under(n) => self.show_under(n),
            Sh::Seam | Sh::Corner => {
                self.shell.held = self.shell.share;
                self.shell.taken = self.shell.window.unwrap_or(self.shell.room);
            }
            Sh::Lift => {
                let r = self.shell.room;
                let mid = Rect::new(r.x + r.w * 0.3, r.y + r.h * 0.42, r.w * 0.66, r.h * 0.54);
                self.shell.window = if self.shell.window.is_some() { None } else { Some(mid) };
            }
            Sh::Scope => self.shell.scope = (self.shell.scope + 1) % 3,
            Sh::Keys => {
                self.shell.keys ^= true;
                self.shell.keys_at = Some(crate::clock::now());
            }
        }
    }

    pub(super) fn shell_drag(&mut self, t: Sh, (dx, dy): (f32, f32)) {
        let was = self.shell.taken;
        match (t, &mut self.shell.window) {
            (Sh::Seam, Some(at)) => (at.x, at.y) = (was.x + dx, was.y + dy),
            (Sh::Corner, Some(at)) => (at.w, at.h) = (was.w + dx, was.h + dy),
            (Sh::Seam, None) => self.shell.share = self.shell.held + dy / self.shell.room.h.max(1.0),
            _ => {}
        }
    }

    /// The second view's window kept on the screen and big enough to work in.
    fn window_in(&mut self, room: Rect) -> Option<Rect> {
        let at = self.shell.window.as_mut()?;
        (at.w, at.h) = (at.w.clamp(WINDOW.0.min(room.w), room.w), at.h.clamp(WINDOW.1.min(room.h), room.h));
        (at.x, at.y) = (at.x.clamp(room.x, room.x + room.w - at.w), at.y.clamp(room.y, room.y + room.h - at.h));
        Some(*at)
    }

    /// A tap in time: the tempo is the mean of the last few, to a tenth.
    fn tap_tempo(&mut self, now: Instant) {
        let taps = &mut self.shell.taps;
        if taps.last().is_some_and(|t| now.duration_since(*t) > PAUSE) {
            taps.clear();
        }
        if taps.len() == TAPS {
            taps.remove(0);
        }
        taps.push(now);
        let (second, bpm) = (taps.len() == 2, tapped(taps));
        if let Some(bpm) = bpm {
            // One series of taps is one step to undo.
            if second {
                self.edit();
            }
            self.project.bpm = (bpm.clamp(40.0, 240.0) * 10.0).round() / 10.0;
        }
    }

    /// Shows section `n` in the lower view; the one already above comes down to it, and the two trade places.
    fn show_under(&mut self, n: u8) {
        let Some(other) = self.shell.other else { return };
        let (up, low) = if self.shell.below { (other, self.section) } else { (self.section, other) };
        let (up, low) = if n == up { (low, n) } else { (up, n) };
        (self.section, self.shell.other) = if self.shell.below { (low, Some(up)) } else { (up, Some(low)) };
        self.bars.was = Some(self.section);
    }

    pub(super) fn shell_split(&self) -> bool {
        self.shell.other.is_some()
    }

    /// Whether two views fit in `body`, and are asked for.
    fn split(&self, body: Rect) -> bool {
        self.shell.other.is_some() && !self.files && body.w >= 700.0 && body.h >= 2.0 * LEAST + SEAM
    }

    /// Works in the view under `at`, when there are two: its keys, wheel and pinches are then its own.
    pub(super) fn work_at(&mut self, (x, y): (f32, f32)) {
        let Some(other) = self.shell.other else { return };
        // A window lies over the view under it.
        let low = self.shell.views[1].hit(x, y);
        let there = if low { 1 } else { usize::from(!self.shell.views[0].hit(x, y)) * 2 };
        if there == usize::from(!self.shell.below) {
            self.shell.other = Some(self.section);
            self.section = other;
            self.shell.below ^= true;
            self.bars.was = Some(other);
        }
    }

    /// The views in `body`: the open section, or two of them over one another with the seam between.
    pub(super) fn views(&mut self, p: &mut Painter, s: &mut State, body: Rect) {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.shell.views = [none; 2];
        if !self.split(body) {
            return self.view(p, s, body);
        }
        // A tab that opens what the other view shows goes to it.
        if self.shell.other == Some(self.section) {
            let was = if self.section == SONG { PIANO } else { SONG };
            self.shell.other = Some(was);
        }
        let room = body.h - SEAM;
        self.shell.share = self.shell.share.clamp(LEAST / room, 1.0 - LEAST / room);
        self.shell.room = body;
        let window = self.window_in(body);
        let (up, seam, low) = match window {
            Some(w) => {
                let low = Rect::new(w.x + 1.0, w.y + SEAM, w.w - 2.0, w.h - SEAM - 1.0);
                (body, Rect::new(w.x, w.y, w.w, SEAM), low)
            }
            None => {
                let up = Rect::new(body.x, body.y, body.w, (room * self.shell.share).floor());
                let seam = Rect::new(body.x, up.y + up.h, body.w, SEAM);
                (up, seam, Rect::new(body.x, seam.y + SEAM, body.w, body.y + body.h - seam.y - SEAM))
            }
        };
        let (now, below) = (self.section, self.shell.below);
        let other = self.shell.other.unwrap_or(now);
        for (mine, at) in [(!below, up), (below, low)] {
            if let Some(w) = window.filter(|_| at.y == low.y) {
                // Touches meant for the window go no further than it.
                kit::sheet(p, w);
                hit(s, w, Target::Create(Cr::Shield));
            }
            self.section = if mine { now } else { other };
            self.view(p, s, at);
            p.layer();
        }
        self.section = now;
        self.shell.views = [up, window.unwrap_or(low)];
        self.seam(p, s, seam, if below { now } else { other });
        if let Some(w) = window {
            let c = Target::Create(Cr::Shell(Sh::Corner));
            let ink = look::mix(kit::TEXT3, TEXT, kit::lift(s, c));
            for k in [4.0, 8.0, 12.0] {
                p.line((w.x + w.w - 3.0 - k, w.y + w.h - 3.0), (w.x + w.w - 3.0, w.y + w.h - 3.0 - k), 1.5, ink);
            }
            p.outlined(w.x, w.y, w.w, w.h, 3.0, 0, 1.0, kit::TEXT3);
            hit(s, Rect::new(w.x + w.w - 28.0, w.y + w.h - 28.0, 28.0, 28.0), c);
        }
        // A line in the accent marks the one keys go to.
        let at = if below { low } else { up };
        p.rect(at.x, at.y, at.w, 2.0, 0.0, SUGAR);
    }

    /// The bar between two views: what the lower shows, a grip to drag, and the way back to one.
    fn seam(&self, p: &mut Painter, s: &mut State, r: Rect, low: u8) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::INK0);
        let seam = Target::Create(Cr::Shell(Sh::Seam));
        hit(s, r, seam);
        let grip = look::mix(kit::LINE, TEXT, kit::lift(s, seam) * 0.6);
        p.rect(r.x + r.w * 0.5 - 24.0, r.y + r.h * 0.5 - 2.0, 48.0, 4.0, 2.0, grip);
        let tabs = Rect::new(r.x + S2, r.y + 4.0, (5.0 * 88.0_f32).min(r.w * 0.5 - 40.0), r.h - S2);
        let items = SECTIONS.iter().zip(SECTION_MARKS).take(SECTIONS.len() - 1).map(|(&l, m)| (Some(m), l));
        let at = (usize::from(low), f32::from(low));
        kit::marked_tabs(p, s, tabs, items, at, |n| Target::Create(Cr::Shell(Sh::Under(n as u8))));
        let shut = Rect::new(r.x + r.w - S2 - 40.0, r.y + 4.0, 40.0, r.h - S2);
        let lift = Rect::new(shut.x - 44.0, shut.y, shut.w, shut.h);
        let (mark, t) = match self.shell.window {
            Some(_) => (Icon::Views, Target::Create(Cr::Shell(Sh::Lift))),
            None => (Icon::Ghost, Target::Create(Cr::Shell(Sh::Lift))),
        };
        kit::icon_button(p, s, lift, mark, Look::Quiet, t);
        kit::icon_button(p, s, shut, Icon::Close, Look::Quiet, Target::Create(Cr::Shell(Sh::Split)));
    }

    /// The master in the transport, from `x` in the `room` left: its sound drawn, its level a side, and its knob.
    /// Returns where it ends.
    pub(super) fn master_well(&mut self, p: &mut Painter, s: &mut State, x: f32, y: f32, room: f32) -> f32 {
        let picture = if room >= 200.0 { 120.0 } else { 0.0 };
        let both = room >= picture + 74.0 + TOUCH;
        let w = picture + if both { 74.0 + TOUCH } else { 74.0 };
        if room < w {
            return x;
        }
        let r = Rect::new(x, y, w, TOUCH);
        kit::well(p, r);
        if picture > 0.0 {
            if self.section != MIXER && self.shell.other != Some(MIXER) {
                self.listen(0);
            }
            let g = Rect::new(r.x + S2, r.y + 6.0, picture - S3, r.h - S3);
            match self.shell.scope {
                0 => self.ear.wave(p, g, SUGAR),
                1 => self.ear.draw(p, g, look::mix(kit::INK0, SUGAR, 0.8)),
                _ => self.ear.field(p, g, SUGAR),
            }
            hit(s, Rect::new(r.x, r.y, picture, r.h), Target::Create(Cr::Shell(Sh::Scope)));
        }
        let m = self.desk.meters.first().copied().unwrap_or_default();
        mixer::meter(p, Rect::new(r.x + picture + S2, r.y + 8.0, 10.0, r.h - S4), m);
        // Its level, and beside it the whole song's pitch, a semitone either way or an octave.
        let level = ParamId::new(0, Slot::Strip, STRIP_GAIN);
        let knobs = [("Level", level, 0.0), ("Pitch", SONG_PITCH, 0.5)];
        for (n, &(name, id, from)) in knobs[..if both { 2 } else { 1 }].iter().enumerate() {
            let knob = Rect::new(r.x + picture + 26.0 + n as f32 * TOUCH, r.y, TOUCH, TOUCH);
            let at = self.project.learned(id).unwrap_or_default();
            let c = (knob.x + 24.0, knob.y + 19.0);
            look::small_dial(p, c, 14.0, (from, at), if n == 0 { SUGAR } else { kit::NOTE }, name);
            hit(s, knob, Target::Create(Cr::Turn(id)));
        }
        r.x + r.w
    }

    /// The line at a desktop's foot: what is under the pointer and its key at the left, how the engine does at the
    /// right.
    pub(super) fn foot(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::INK0);
        let base = r.y + r.h * 0.5 + 4.0;
        let keys = Rect::new(r.x + S2, r.y + 2.0, 86.0, r.h - 4.0);
        let (d, ink) = kit::face(p, s, keys, Look::Quiet, Target::Create(Cr::Shell(Sh::Keys)));
        kit::icon(p, (d.x + 12.0, d.y + d.h * 0.5), 6.5, Icon::Piano, ink);
        p.text(d.x + 24.0, base, Style { colour: ink, ..kit::CAPTION }, "Shortcuts");
        hit(s, Rect::new(keys.x, r.y, keys.w, r.h), Target::Create(Cr::Shell(Sh::Keys)));
        let (say, key) = match s.over_now() {
            Some(Target::Create(t)) => hint(t),
            _ => ("", ""),
        };
        let x = r.x + 110.0;
        let end = x + p.text_in(x, base, r.w * 0.5, Style { colour: kit::TEXT2, ..SMALL }, say);
        if !key.is_empty() {
            let w = p.text_width(kit::CAPTION, key) + 10.0;
            p.outlined(end + S2, r.y + 4.0, w, r.h - S2, kit::R1, kit::INK3, 1.0, kit::LINE);
            p.text(end + S2 + 5.0, base - 0.5, Style { colour: TEXT, ..kit::CAPTION }, key);
        }
        let Some(live) = &self.live else { return };
        let told = live.telemetry();
        self.shell.load += (told.load().clamp(0.0, 1.0) - self.shell.load) * 0.1;
        let (load, late) = (self.shell.load, told.late());
        let ink = kit::LEVELS[if load < 0.6 { 0 } else { usize::from(load >= 0.85) + 1 }];
        let bar = Rect::new(r.x + r.w - S3 - 64.0, r.y + r.h * 0.5 - 2.0, 64.0, 4.0);
        p.rect(bar.x, bar.y, bar.w, bar.h, 2.0, kit::INK0);
        p.rect(bar.x, bar.y, bar.w * load, bar.h, 2.0, ink);
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        let _ = write!(line, "Load {:.0}%", load * 100.0);
        if late > 0 {
            let _ = write!(line, "   {late} late");
        }
        let w = p.text_width(kit::CAPTION, &line);
        p.text(bar.x - S2 - w, base, kit::CAPTION, &line);
        self.bars.line = line;
    }

    /// The keys of Create in a sheet over `r`, a column for each place they work in.
    pub(super) fn keys_sheet(&self, p: &mut Painter, s: &mut State, r: Rect) {
        if !self.shell.keys {
            return;
        }
        let shut = Target::Create(Cr::Shell(Sh::Keys));
        hit(s, r, shut);
        p.layer();
        let mark = p.mark();
        let line = 21.0;
        let tall = KEYS.iter().map(|k| k.1.len()).max().unwrap_or(0) as f32 * line + 76.0;
        let w = (r.w - S5W).min(1240.0);
        let at = Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - tall).max(0.0) * 0.5, w, tall.min(r.h));
        kit::sheet(p, at);
        p.text(at.x + S4, at.y + 28.0, kit::TITLE, "Shortcuts");
        let close = Rect::new(at.x + at.w - 44.0, at.y + S2, 36.0, 36.0);
        kit::icon_button(p, s, close, Icon::Close, Look::Quiet, shut);
        let col = (w - 2.0 * S4) / KEYS.len() as f32;
        for (n, (place, keys)) in KEYS.iter().enumerate() {
            let x = at.x + S4 + n as f32 * col;
            p.text(x, at.y + 54.0, Style { colour: SUGAR, ..kit::LABEL }, place);
            for (k, (key, what)) in keys.iter().enumerate() {
                let y = at.y + 76.0 + k as f32 * line;
                p.text_in(x, y, 90.0, Style { colour: TEXT, ..kit::CAPTION }, key);
                p.text_in(x + 94.0, y, col - 102.0, SMALL, what);
            }
        }
        let k = self.shell.keys_at.map_or(1.0, |t| kit::ease(t, kit::OPEN));
        p.fade_since(mark, (0.0, (1.0 - k) * -kit::S4), k);
    }

    /// The tempo's own place in the display: its number, turned by a drag or the wheel, held for its list.
    pub(super) fn tempo_number(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = Target::Create(Cr::Turn(TEMPO_ID));
        let bpm = self.project.bpm;
        let mut line = String::with_capacity(8);
        let _ = if bpm.fract().abs() < 0.05 { write!(line, "{bpm:.0}") } else { write!(line, "{bpm:.1}") };
        let ink = look::mix(TEXT, SUGAR, kit::lift(s, t));
        let st = Style { colour: ink, ..kit::TITLE };
        kit::centred(p, Rect::new(r.x, r.y + 4.0, r.w, 24.0), st, &line);
        kit::centred(p, Rect::new(r.x, r.y + 28.0, r.w, 12.0), kit::CAPTION, "BPM");
        hit(s, r, t);
    }
}

/// Air kept at both sides of the sheet of keys.
const S5W: f32 = 2.0 * kit::S5;

/// What the control `t` does, in a line, and the key that does it too.
fn hint(t: Cr) -> (&'static str, &'static str) {
    match t {
        Cr::Play => ("Plays from the cursor, or stops", "Space"),
        Cr::Record => ("Records the keys you play, and the knobs you turn, while it plays", ""),
        Cr::Click => ("The metronome", ""),
        Cr::CountIn => ("Counts a bar before recording starts", ""),
        Cr::Learn => ("Touch a knob, then move a control on your keyboard to join them", ""),
        Cr::Mode => ("Play the open pattern round and round, or the whole song", "L"),
        Cr::Tempo(_) => ("The tempo a step slower or faster", ""),
        Cr::Turn(id) if id == TEMPO_ID => ("Drag for the tempo, with Shift finely; hold to type it", ""),
        Cr::Turn(SONG_PITCH) => ("Moves the whole song up or down, drums left as they are; double tap for none", ""),
        Cr::Turn(_) => ("Drag to turn, with Shift finely; double tap to put back; hold for more", ""),
        Cr::Sound(super::sound::Sp::InKey) => ("Puts the drum on the song's root note, or back", ""),
        Cr::Sound(super::sound::Sp::Keep) => ("Keeps the note as a sample on a new channel, to cut and stretch", ""),
        Cr::Fx(super::fxui::Fx::Grip) => ("Drag a point to shape the hit, with Shift finely; tap to hear it", ""),
        Cr::Fx(super::fxui::Fx::Bars(_)) => ("Puts all nine drawbars at once", ""),
        Cr::Fader(_) => ("Drag for the level, with Shift finely; double tap for 0 dB", ""),
        Cr::Sig => ("Beats to a bar", ""),
        Cr::Undo => ("Takes the last change back", "Ctrl Z"),
        Cr::Redo => ("Puts it in again", "Ctrl Y"),
        Cr::Save => ("Keeps the project", "Ctrl S"),
        Cr::Files => ("Templates, recent projects, every change so far, and MIDI files", ""),
        Cr::Export => ("Writes the song out as a sound file", ""),
        Cr::Section(RACK) => ("The channels and their steps", "F6"),
        Cr::Section(PIANO) => ("The open channel's notes", "F7"),
        Cr::Section(SONG) => ("Patterns, audio and automation along the song", "F5"),
        Cr::Section(MIXER) => ("Levels, effects and where each strip goes", "F9"),
        Cr::Section(_) => ("The open channel's sound", "F8"),
        Cr::Channel(_) => ("Opens the channel; double tap for its notes, drag to scroll", ""),
        Cr::Mute(_) => ("Silences the channel; hold to hear it alone", ""),
        Cr::Step(..) => ("Tap a step on or off; drag along to paint, up or down for how loud", ""),
        Cr::Route(_) => ("The mixer strip the channel plays into", ""),
        Cr::StripMute(_) => ("Silences the strip", "M"),
        Cr::StripSolo(_) => ("Hears the strip alone", "S"),
        Cr::Mix(m) => super::mixer_slots::hint(m),
        Cr::Item(_) => ("Tap to hear or pick; drag onto a channel, the rack or the song", ""),
        Cr::Find => ("Type to find a sound", ""),
        Cr::Lane => ("Tap with the tool; two fingers or Ctrl and the wheel zoom", ""),
        Cr::Ruler => ("Tap where playing starts; drag for the part that loops", ""),
        Cr::TempoLane => ("Tap to put a tempo here; drag it up or down", ""),
        Cr::Loop => ("Loops the chosen clip, or takes the loop away", ""),
        Cr::Launch => ("Clips start and stop as you tap them, in time", ""),
        Cr::Mark => ("Names this place in the song", ""),
        Cr::Shell(Sh::Tap) => ("Tap in time to set the tempo", "Ctrl Shift T"),
        Cr::Shell(Sh::Split) => ("Two views at once, one over the other", "F10"),
        Cr::Shell(Sh::Under(_)) => ("What the lower view shows", ""),
        Cr::Shell(Sh::Seam) => ("Drag to share the room between the two views", ""),
        Cr::Shell(Sh::Lift) => ("The second view in a window of its own, or back under the first", ""),
        Cr::Shell(Sh::Corner) => ("Drag for the window's size", ""),
        Cr::Shell(Sh::Scope) => ("The master's sound: its wave, its spectrum, its width", ""),
        Cr::Shell(Sh::Keys) => ("Every key and what it does", "F1"),
        Cr::Roll(pianoroll::Pr::Grid) => ("Draw notes; pull an end for the length; hold for a box", ""),
        Cr::Roll(pianoroll::Pr::Keys) => ("Hear a key; drag to scroll, with Ctrl to zoom", ""),
        Cr::Roll(pianoroll::Pr::Lane) => ("Draw how loud each note is, or what the lane shows", ""),
        Cr::Pads(t) => super::pads::hint(t),
        _ => ("", ""),
    }
}

/// The keys as the sheet lists them: where they work, each and what it does.
type Column = (&'static str, &'static [(&'static str, &'static str)]);
const KEYS: [Column; 5] = [
    (
        "Everywhere",
        &[
            ("Space", "Play or stop"),
            ("F5", "Song"),
            ("F6", "Rack"),
            ("F7", "Piano"),
            ("F8", "Sound"),
            ("F9", "Mixer"),
            ("F10", "Two views"),
            ("L", "Pattern or song"),
            ("Ctrl Shift T", "Tap the tempo"),
            ("Ctrl Z", "Undo"),
            ("Ctrl Y", "Redo"),
            ("Ctrl S", "Save"),
            ("Ctrl Shift S", "Save a version"),
            ("F1", "This list"),
        ],
    ),
    (
        "Rack",
        &[
            ("Up, Down", "Channel"),
            ("Alt Up, Down", "Move the channel"),
            ("Shift Up, Down", "Pitch by a semitone"),
            ("Ctrl Up, Down", "Pitch by an octave"),
            ("Shift Left, Right", "Turn the steps round"),
            ("Page Up, Down", "Pattern"),
            ("Ctrl C, X, V", "Copy, cut, paste steps"),
            ("Ctrl D", "Clone the channel"),
            ("Ctrl I", "Invert the steps"),
            ("G", "Graph"),
            ("T", "Tracker"),
            ("M, S", "Mute, solo"),
            ("F2", "Rename the pattern"),
            ("F4", "First empty pattern"),
        ],
    ),
    (
        "Piano",
        &[
            ("P, B", "Draw, paint"),
            ("D, T", "Erase, mute"),
            ("C, E", "Slice, select"),
            ("Z, Y", "Zoom, hear"),
            ("Shift Up, Down", "Up or down a semitone"),
            ("Ctrl Up, Down", "Up or down an octave"),
            ("Left, Right", "Move by the snap"),
            ("Page Up, Down", "Zoom"),
            ("[ and ]", "The lane under the notes"),
            ("Home", "To the start"),
            ("Delete", "Delete"),
        ],
    ),
    (
        "Song",
        &[
            ("P, B", "Draw, paint"),
            ("E, C", "Select, slice"),
            ("S, T, D", "Slip, mute, erase"),
            ("Shift arrows", "Move the clips"),
            ("Left, Right", "Cursor by a bar"),
            ("Home, End", "Start, end"),
            ("Z", "The whole song"),
            ("Page Up, Down", "Zoom"),
            ("Alt drag", "Move without the snap"),
            ("Shift drag", "Copy"),
            ("Ctrl B", "Again after itself"),
            ("Ctrl E", "Cut at the cursor"),
            ("Escape", "Let go"),
            ("Delete", "Delete"),
        ],
    ),
    (
        "Mixer",
        &[
            ("Left, Right", "Strip"),
            ("Up, Down", "Level by 1 dB"),
            ("Page Up, Down", "Eight strips along"),
            ("Home, End", "Master, last strip"),
            ("Alt Left, Right", "Move the strip"),
            ("Ctrl drag", "Copy an effect"),
            ("M, S", "Mute, solo"),
            ("R", "Routing"),
            ("Enter", "Add an effect"),
            ("Ctrl C, V", "Copy, paste effects"),
            ("Ctrl D", "Clone the strip"),
            ("Delete", "Remove the strip"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;

    const DESK: (f32, f32) = (1920.0, 1080.0);

    fn desk() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, DESK.0, DESK.1);
        s
    }

    #[test]
    fn taps_in_time_set_the_tempo_and_undo_as_one() {
        let mut c = Create::default();
        let was = c.project.bpm;
        let start = Instant::now();
        for k in 0..12u32 {
            c.tap_tempo(start + Duration::from_millis(400) * k);
        }
        assert_eq!(c.project.bpm, 150.0);
        // After a pause the next taps are a new tempo.
        let later = start + Duration::from_secs(60);
        c.tap_tempo(later);
        assert_eq!(c.project.bpm, 150.0, "one tap says nothing");
        c.tap_tempo(later + Duration::from_millis(500));
        assert_eq!(c.project.bpm, 120.0);
        c.history.undo(&mut c.project);
        assert_eq!(c.project.bpm, 150.0);
        c.history.undo(&mut c.project);
        assert_eq!(c.project.bpm, was);
    }

    #[test]
    fn two_views_share_the_screen_and_the_one_touched_takes_the_keys() {
        let mut s = desk();
        s.create.section = SONG;
        tap(&mut s, Cr::Shell(Sh::Split));
        paint_at(&mut s, DESK.0, DESK.1);
        let [up, low] = s.create.shell.views;
        assert!(up.h >= LEAST && low.h >= LEAST && up.y + up.h < low.y, "{up:?} {low:?}");
        assert!(
            s.rect_of(Target::Create(Cr::Lane)).is_some_and(|r| r.y + r.h <= up.y + up.h + 0.5),
            "the song is above"
        );
        let roll = Target::Create(Cr::Roll(pianoroll::Pr::Grid));
        let r = s.rect_of(roll).expect("the roll is below");
        assert!(r.y >= low.y - 0.5);
        s.create.work_at((r.x + 5.0, r.y + 5.0));
        assert_eq!((s.create.section, s.create.shell.other), (PIANO, Some(SONG)));
        s.create.work_at((up.x + 50.0, up.y + 50.0));
        assert_eq!((s.create.section, s.create.shell.other), (SONG, Some(PIANO)));
        // The lower view's own tabs, then the seam, then one view again.
        paint_at(&mut s, DESK.0, DESK.1);
        tap(&mut s, Cr::Shell(Sh::Under(MIXER)));
        assert_eq!((s.create.section, s.create.shell.other), (SONG, Some(MIXER)));
        tap(&mut s, Cr::Shell(Sh::Under(SONG)));
        assert_eq!((s.create.section, s.create.shell.other), (MIXER, Some(SONG)), "they trade places");
        s.create.shell_press(Sh::Seam);
        s.create.shell_drag(Sh::Seam, (0.0, -5000.0));
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create.shell.views[0].h >= LEAST - 1.0, "neither is dragged away");
        tap(&mut s, Cr::Shell(Sh::Split));
        assert!(s.create.shell.other.is_none());
    }

    #[test]
    fn a_view_lifted_out_moves_and_sizes_as_a_window_over_the_other() {
        let mut s = desk();
        s.create.section = SONG;
        for t in [Sh::Split, Sh::Lift] {
            tap(&mut s, Cr::Shell(t));
            paint_at(&mut s, DESK.0, DESK.1);
        }
        let [under, w] = s.create.shell.views;
        assert_eq!(under.h, s.create.shell.room.h, "the first view has all the room");
        s.create.work_at((w.x + 40.0, w.y + 200.0));
        assert_eq!(s.create.section, PIANO, "the window is over what lies under it");
        s.create.work_at((under.x + 20.0, under.y + 20.0));
        assert_eq!(s.create.section, SONG);
        // Dragged far away it stays on the screen; pulled small it stays big enough to work in.
        for (t, by) in [(Sh::Seam, (9000.0, 9000.0)), (Sh::Corner, (-9000.0, -9000.0))] {
            s.create.shell_press(t);
            s.create.shell_drag(t, by);
            paint_at(&mut s, DESK.0, DESK.1);
        }
        let at = s.create.shell.window.expect("still lifted out");
        assert_eq!((at.w, at.h), WINDOW);
        let room = s.create.shell.room;
        assert!(at.x + at.w <= room.x + room.w + 0.5 && at.y + at.h <= room.y + room.h + 0.5);
        tap(&mut s, Cr::Shell(Sh::Lift));
        assert!(s.create.shell.window.is_none() && s.create.shell.other.is_some(), "put back under");
    }

    #[test]
    fn every_pair_of_views_paints_and_a_phone_keeps_one() {
        let mut s = desk();
        for a in RACK..=SOUND {
            for b in (RACK..=SOUND).filter(|&b| b != a) {
                (s.create.section, s.create.shell.other, s.create.shell.below) = (a, Some(b), false);
                paint_at(&mut s, DESK.0, DESK.1);
                assert_eq!((s.create.section, s.create.shell.other), (a, Some(b)));
            }
        }
        paint_at(&mut s, 890.0, 411.0);
        assert_eq!(s.create.shell.views[0].h, 0.0);
    }

    #[test]
    fn the_keys_open_views_and_the_list_of_keys() {
        let mut s = desk();
        let none = Mods::default();
        for (key, n) in [(5, SONG), (7, PIANO), (9, MIXER), (8, SOUND), (6, RACK)] {
            assert!(s.create_key(Key::F(key), none));
            assert_eq!(s.create.section, n, "F{key}");
        }
        assert!(s.create_key(Key::F(1), none) && s.create.shell.keys);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create_key(Key::Escape, none) && !s.create.shell.keys);
        let song = s.create.song;
        assert!(s.create_key(Key::Char('l'), none) && s.create.song != song);
    }

    /// Two views at once and the list of keys on a desktop, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shell_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = desk();
        s.create.project = crate::create::template(2);
        for (name, a, b, keys) in [
            ("song-piano", SONG, PIANO, false),
            ("rack-mixer", RACK, MIXER, false),
            ("window", SONG, MIXER, false),
            ("keys", SONG, PIANO, true),
        ] {
            if name == "window" {
                s.create.shell_press(Sh::Lift);
            }
            (s.create.section, s.create.shell.other, s.create.shell.keys) = (a, Some(b), keys);
            s.create.bars.was = None;
            super::super::tests::shot(&mut s, (1920, 1080, 1.0), &format!("{dir}/shell-{name}.ppm"));
        }
    }
}
