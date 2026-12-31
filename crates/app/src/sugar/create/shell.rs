//! Create's shell beyond its bars: tempo tapped in, the master's level, sound and load in the transport, and the line
//! that says what is under the pointer.

use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::hints::hint;
use super::kit::{self, Icon, Look, S2, S3, S4, SUGAR, TEXT, TOUCH};
use super::*;
use crate::create::look;
use crate::create::{SONG_PITCH, TEMPO as TEMPO_ID};

/// Taps further apart than this start a new tempo; this many of the last ones make it.
const PAUSE: Duration = Duration::from_millis(2000);
const TAPS: usize = 8;
/// The foot line's height.
pub(super) const FOOT: f32 = 24.0;

/// What a press in the shell touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sh {
    /// Taps in time set the tempo.
    Tap,
    /// The master's picture stepped on: its wave, spectrum and field.
    Scope,
    /// "What is this" on or off: a touch then tells what a control does, and does nothing.
    Ask,
    /// The computer's letters play the open channel, or are commands again.
    Letters,
}

/// The shell's own state, one field of [`Create`].
#[derive(Debug, Default)]
pub struct Shell {
    taps: Vec<Instant>,
    scope: u8,
    pub(super) asking: bool,
    /// The touch now down was told of in place of done.
    pub(super) told: bool,
    /// The load shown, following the engine's slowly enough to read.
    load: f32,
}

/// The tempo tapped so far, from the first of `taps` to the last, once there are two.
fn tapped(taps: &[Instant]) -> Option<f32> {
    let (first, last) = (taps.first()?, taps.last()?);
    let secs = last.duration_since(*first).as_secs_f32();
    (taps.len() > 1 && secs > 0.0).then(|| (taps.len() - 1) as f32 * 60.0 / secs)
}

impl Create {
    pub(super) fn shell_press(&mut self, t: Sh) {
        match t {
            Sh::Tap => self.tap_tempo(crate::clock::now()),
            Sh::Scope => self.shell.scope = (self.shell.scope + 1) % 3,
            Sh::Ask => self.shell.asking ^= true,
            Sh::Letters => self.letters_turn(),
        }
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
            if !self.shows(MIXER) {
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
        let list = Target::Create(Cr::Key(super::keys::Kk::Shut));
        let (d, ink) = kit::face(p, s, keys, Look::Quiet, list);
        kit::icon(p, (d.x + 12.0, d.y + d.h * 0.5), 6.5, Icon::Piano, ink);
        p.text(d.x + 24.0, base, Style { colour: ink, ..kit::CAPTION }, "Shortcuts");
        hit(s, Rect::new(keys.x, r.y, keys.w, r.h), list);
        let ask = Target::Create(Cr::Shell(Sh::Ask));
        let asks = Rect::new(keys.x + keys.w + 2.0, keys.y, 94.0, keys.h);
        let look = if self.shell.asking { Look::On(SUGAR) } else { Look::Quiet };
        let (d, ink) = kit::face(p, s, asks, look, ask);
        kit::centred(p, d, Style { colour: ink, ..kit::CAPTION }, "What is this");
        hit(s, Rect::new(asks.x, r.y, asks.w, r.h), ask);
        let play = Target::Create(Cr::Shell(Sh::Letters));
        let plays = Rect::new(asks.x + asks.w + 2.0, asks.y, 86.0, asks.h);
        let look = if self.letters.on { Look::On(SUGAR) } else { Look::Quiet };
        let (d, ink) = kit::face(p, s, plays, look, play);
        kit::centred(p, d, Style { colour: ink, ..kit::CAPTION }, "Letters play");
        hit(s, Rect::new(plays.x, r.y, plays.w, r.h), play);
        let mut line = std::mem::take(&mut self.bars.line);
        line.clear();
        let mut x = plays.x + plays.w + S3;
        if let Some(Target::Create(t)) = s.over_now() {
            // A knob's name and value as they are now, then what the control does and its key.
            self.told(t, &mut line);
            if !line.is_empty() {
                x += p.text_in(x, base, r.w * 0.3, Style { colour: TEXT, ..kit::CAPTION }, &line) + S3;
            }
            let (say, key) = hint(t);
            x += p.text_in(x, base, r.w * 0.5, Style { colour: kit::TEXT2, ..SMALL }, say) + S2;
            let key = if key.is_empty() { String::new() } else { self.keys_now(key) };
            if !key.is_empty() {
                let w = p.text_width(kit::CAPTION, &key) + 10.0;
                p.outlined(x, r.y + 4.0, w, r.h - S2, kit::R1, kit::INK3, 1.0, kit::LINE);
                p.text(x + 5.0, base - 0.5, Style { colour: TEXT, ..kit::CAPTION }, &key);
            }
        } else if self.shell.asking {
            p.text(x, base, SMALL, "Touch anything to be told what it does");
        }
        self.bars.line = line;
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

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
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
    fn the_keys_open_views_and_the_list_of_keys() {
        let mut s = desk();
        let none = Mods::default();
        for (key, n) in [(5, SONG), (7, PIANO), (9, MIXER), (8, SOUND), (6, RACK)] {
            assert!(s.create_key(Key::F(key), none));
            assert_eq!(s.create.section, n, "F{key}");
        }
        assert!(s.create_key(Key::F(1), none) && s.create.keys.open);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create_key(Key::Escape, none) && !s.create.keys.open);
        let song = s.create.song;
        assert!(s.create_key(Key::Char('l'), none) && s.create.song != song);
    }
}
