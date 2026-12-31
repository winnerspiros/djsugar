//! Sounds dropped into Create: a row dragged out of the docked browser, or files let go on the window, onto a
//! channel (whose sound it becomes), the rack (a new channel), a pad (a layer of it) or the song (a clip).

use std::path::{Path, PathBuf};

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::{BODY, Cr, Create, Grab, RACK, SMALL, SONG, SOUND, SUGAR, fade, kit, say, sounds, stem};
use crate::create::sound::Edit;
use crate::create::{Clip, Kind, Sound};
use crate::state::{State, Target, View};

/// What a row of the browser holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Browsed {
    Sound(Sound),
    File(PathBuf),
}

/// A sound under the finger that lifted it.
#[derive(Clone, Debug)]
pub struct Carry {
    pub name: String,
    pub what: Browsed,
    pub at: (f32, f32),
}

/// Where a carried sound would land.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Land {
    /// On a channel, by its place, in this part of the screen.
    On(usize, Rect),
    /// A channel of its own.
    New,
    Song,
    /// On a pad of the open kit.
    Pad(usize, Rect),
    /// On the zones laid out by hand, at this key.
    Zone(u8, Rect),
}

/// How far past the browser's edge a row is dragged before it lifts out.
const LIFT: f32 = 8.0;

impl Create {
    /// The name and sound of the browser's row `i`, as [`Cr::Item`] numbers it.
    pub(super) fn browsed(&self, s: &State, i: usize) -> Option<(String, Browsed)> {
        match self.browse {
            0 => sounds().get(i).map(|(n, x)| (n.clone(), Browsed::Sound(x.clone()))),
            1 => {
                let e = s.entries.iter().filter(|e| e.path().is_some()).nth(i)?;
                Some((e.title.to_string(), Browsed::File(e.path()?.to_owned())))
            }
            _ => self.stems.get(i).map(|(n, p)| (n.clone(), Browsed::File(p.clone()))),
        }
    }

    /// The browser's row `i` dragged to `at`: past the browser's edge it lifts out and follows the finger.
    /// Whether it is carried; within the browser the drag scrolls its list.
    pub(super) fn lift(&mut self, s: &State, i: usize, at: (f32, f32)) -> bool {
        if let Some(c) = &mut self.carry {
            c.at = at;
            return true;
        }
        let dock = self.bars.areas[3];
        let open = matches!(self.section, RACK | SONG) || (self.section == SOUND && self.pads_open());
        let out = open && at.0 > dock.x + dock.w + LIFT;
        if !out || !matches!(self.grab, Some(Grab::Level(_))) {
            return false;
        }
        let Some((name, what)) = self.browsed(s, i) else { return false };
        self.carry = Some(Box::new(Carry { name, what, at }));
        true
    }

    /// Where `c` let go at `at` lands.
    fn land(&self, s: &State, c: &Carry, (x, y): (f32, f32)) -> Option<Land> {
        match self.section {
            RACK if self.bars.areas[0].hit(x, y) => {
                let over = s.hits.iter().rev().find_map(|h| match h.target {
                    Target::Create(Cr::Channel(c)) if h.rect.hit(x, y) => Some((c, h.rect)),
                    _ => None,
                });
                Some(over.map_or(Land::New, |(c, r)| Land::On(c, r)))
            }
            SONG if self.bars.areas[2].hit(x, y) => Some(Land::Song),
            SOUND => {
                if let Some((key, r)) = self.zones_under((x, y)) {
                    return matches!(c.what, Browsed::File(_)).then_some(Land::Zone(key, r));
                }
                Self::pad_source(&c.what)?;
                self.pad_under(s, (x, y)).map(|(i, r)| Land::Pad(i, r))
            }
            _ => None,
        }
    }

    /// The carried sound let go at `at`.
    pub(super) fn put_down(&mut self, s: &mut State, c: Carry, at: (f32, f32)) {
        match self.land(s, &c, at) {
            Some(Land::Pad(i, _)) => {
                if let Some(source) = Self::pad_source(&c.what) {
                    self.onto_pad(s, i, &c.name, source);
                }
            }
            Some(Land::Zone(key, _)) => {
                if let Browsed::File(f) = c.what {
                    self.add_zone(c.name, f, Some(key));
                }
            }
            Some(Land::On(i, _)) => {
                self.edit();
                let sound = self.channel_sound(c.what);
                let ch = &mut self.project.channels[i];
                (ch.name, ch.sound) = (c.name, sound);
                self.channel = i;
                self.audition();
            }
            Some(Land::New) => self.new_channel(&c.name, c.what),
            Some(Land::Song) => match c.what {
                Browsed::File(path) => {
                    self.picked = Some((c.name, path));
                    self.place = 1;
                    self.lane_press(at);
                    self.grab = None;
                }
                sound => {
                    let name = c.name.clone();
                    self.new_channel(&c.name, sound);
                    say(s, format!("{name} is a channel now: draw it a pattern to put on the song"));
                }
            },
            None => {}
        }
        self.clamp();
    }

    /// A browser row as a channel plays it: a stem follows the song's tempo, a whole song or sound is kept as
    /// it is.
    fn channel_sound(&self, what: Browsed) -> Sound {
        match what {
            Browsed::Sound(s) => s,
            Browsed::File(p) => Sound::Sample(p, Edit { fit_tempo: self.browse == 2, ..Edit::default() }),
        }
    }

    pub(super) fn new_channel(&mut self, name: &str, what: Browsed) {
        self.edit();
        let sound = self.channel_sound(what);
        self.channel = self.project.add_channel(name, sound);
        self.audition();
    }

    /// The sound carried, drawn under the finger, with where it would land lit.
    pub(super) fn carried(&mut self, p: &mut Painter, s: &State) {
        // The finger that carried it was taken away without lifting: the sound goes back.
        if self.carry.is_some() && s.fingers_on(|t| matches!(t, Target::Create(Cr::Item(_)))).is_empty() {
            self.carry = None;
        }
        let Some(c) = &self.carry else { return };
        let land = self.land(s, c, c.at);
        p.layer();
        let (text, lit) = match land {
            Some(Land::On(i, r)) => (format!("Replace {}", self.project.channels[i].name), Some(inner(r))),
            Some(Land::New) => ("New channel".into(), Some(inner(self.bars.areas[0]))),
            Some(Land::Zone(_, r)) => ("Onto the keys".into(), Some(inner(r))),
            Some(Land::Pad(i, r)) => (format!("Onto pad {}", i + 1), Some(inner(r))),
            Some(Land::Song) => ("Onto the song".into(), Some(inner(self.bars.areas[2]))),
            None => ("Let go to put it back".into(), None),
        };
        if let Some(r) = lit {
            p.outlined(r.x, r.y, r.w, r.h, kit::R2, fade(SUGAR, 0x14), 1.5, SUGAR);
        }
        let w = p.text_width(BODY, &c.name).max(p.text_width(SMALL, &text)).min(220.0) + 2.0 * kit::S3;
        // Up and to the right of the finger, which would hide it.
        let (x, y) = (c.at.0 + kit::S3, c.at.1 - 52.0);
        p.glow(x, y + 2.0, w, 40.0, kit::R2, 12.0, fade(kit::INK0, 0xc0));
        p.outlined(x, y, w, 40.0, kit::R2, kit::INK4, 1.0, SUGAR);
        p.text_in(x + kit::S3, y + 17.0, w - 2.0 * kit::S3, BODY, &c.name);
        p.text_in(x + kit::S3, y + 31.0, w - 2.0 * kit::S3, SMALL, &text);
    }
}

/// `r` a hair inside itself, for an outline that stays on it.
fn inner(r: Rect) -> Rect {
    Rect::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0)
}

fn is_midi(f: &Path) -> bool {
    f.extension().is_some_and(|x| x.eq_ignore_ascii_case("mid") || x.eq_ignore_ascii_case("midi"))
}

impl State {
    /// A file let go on the window while Create is shown: a MIDI file read into a pattern, a sound put on the
    /// song at the cursor when that is open, on the chosen pad when pads are, else made a channel. False for any other file or page.
    pub(crate) fn create_dropped(&mut self, f: &Path) -> bool {
        let (midi, audio) = (is_midi(f), crate::library::is_audio(f));
        if self.view != View::Create || !(midi || audio) {
            return false;
        }
        self.with_create(|c, s| {
            if midi {
                c.midi_in(s, f);
            } else if c.section == SONG {
                c.edit();
                let secs = sugar_decode::seconds(f).unwrap_or(8.0);
                let p = &mut c.project;
                let len = ((secs / p.seconds_per_step()) as u32).max(1);
                let track = p.clips.iter().map(|k| k.track + 1).max().unwrap_or(0);
                p.clips.push(Clip::new(track, c.cursor, len, Kind::Audio(f.to_owned())));
                c.clip = Some(c.project.clips.len() - 1);
            } else if c.section == SOUND && c.pads_open() {
                c.onto_chosen_pad(s, f);
            } else {
                c.new_channel(&stem(f), Browsed::File(f.to_owned()));
                c.section = RACK;
            }
            c.clamp();
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;

    fn mid(r: Rect) -> (f32, f32) {
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn at(s: &State, t: Cr) -> (f32, f32) {
        mid(s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen")))
    }

    /// The finger down on `from`, moved to `to` and lifted there.
    fn carry(s: &mut State, from: (f32, f32), to: (f32, f32)) {
        s.pointer_down(1, from.0, from.1);
        s.pointer_move(1, (from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5);
        s.pointer_move(1, to.0, to.1);
        paint_at(s, 1600.0, 1000.0);
        s.pointer_up(1, to.1);
    }

    #[test]
    fn a_browser_row_dragged_onto_a_channel_replaces_it_and_beside_them_makes_one() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 1600.0, 1000.0);
        let steps = s.create.project.patterns[0].steps[1].clone();
        let n = s.create.project.channels.len();
        let (from, to) = (at(&s, Cr::Item(2)), at(&s, Cr::Channel(1)));
        carry(&mut s, from, to);
        assert_eq!((s.create.project.channels.len(), &*s.create.project.channels[1].name), (n, "Clap"));
        assert_eq!(s.create.project.patterns[0].steps[1], steps, "its steps stay");
        let a = s.create.bars.areas[0];
        paint_at(&mut s, 1600.0, 1000.0);
        carry(&mut s, from, (a.x + a.w * 0.5, a.y + a.h - 40.0));
        assert_eq!(s.create.project.channels.len(), n + 1, "let go under the rows, it is a channel of its own");
        assert_eq!(s.create.channel, n);
        carry(&mut s, from, (from.0 + 4.0, from.1 + 60.0));
        assert_eq!(s.create.project.channels.len(), n + 1, "within the browser a drag only scrolls");
        assert!(s.create.carry.is_none());
    }

    #[test]
    fn a_browser_row_dragged_onto_a_pad_is_a_layer_of_it() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let kit = sounds().iter().position(|x| x.0 == "Drum pads").unwrap();
        s.create.item(kit);
        paint_at(&mut s, 1600.0, 1000.0);
        let n = s.create.project.channels.len();
        let (from, to) = (at(&s, Cr::Item(2)), at(&s, Cr::Pads(super::super::pads::Pd::Hit(4))));
        carry(&mut s, from, to);
        let Sound::Kit(k) = &s.create.project.channels[s.create.channel].sound else { panic!("pads") };
        assert_eq!((&*k.pads[4].name, k.pads[4].layers.len(), s.create.project.channels.len()), ("Clap", 1, n));
        let f = std::env::temp_dir().join(format!("create-pad-{}.wav", std::process::id()));
        std::fs::write(&f, crate::sounds::wav(2, 44_100, &[0.1; 4000])).unwrap();
        assert!(s.create_dropped(&f));
        let Sound::Kit(k) = &s.create.project.channels[s.create.channel].sound else { panic!("pads") };
        assert_eq!(k.pads[4].layers.len(), 2, "a file goes onto the chosen pad");
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn a_light_tapped_mutes_and_held_or_right_clicked_solos() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 1600.0, 1000.0);
        let (x, y) = at(&s, Cr::Mute(1));
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        assert!(s.create.project.channels[1].mute);
        s.context(x, y);
        assert!(s.create.project.channels[1].solo && s.create.project.channels[1].mute, "only the solo changed");
        s.pointer_down(1, x, y);
        crate::clock::pass(std::time::Duration::from_millis(crate::state::LONG_PRESS_MS as u64));
        s.tick();
        s.pointer_up(1, y);
        assert!(!s.create.project.channels[1].solo && s.create.project.channels[1].mute, "held, it goes again");
    }

    #[test]
    fn files_let_go_on_the_window_become_channels_or_clips() {
        let dir = std::env::temp_dir().join(format!("create-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("Hit.wav");
        std::fs::write(&f, crate::sounds::wav(2, 44_100, &vec![0.1; 88_200])).unwrap();
        let mut s = State::new(None, |_| None, None, 48_000);
        assert!(!s.create_dropped(&f), "only while Create is shown");
        s.view = View::Create;
        let n = s.create.project.channels.len();
        assert!(s.create_dropped(&f) && !s.create_dropped(Path::new("/t/skin.zip")));
        assert_eq!((s.create.project.channels.len(), &*s.create.project.channels[n].name), (n + 1, "Hit"));
        s.create.section = SONG;
        s.create.cursor = 16;
        assert!(s.create_dropped(&f));
        let c = s.create.project.clips.last().unwrap();
        assert_eq!((c.at, c.track, &c.kind), (16, 1, &Kind::Audio(f.clone())));
        // A second at 124 beats a minute.
        assert_eq!(c.len, (1.0 / s.create.project.seconds_per_step()) as u32);
        let _ = std::fs::remove_dir_all(dir);
    }
}
