//! The open channel's instrument as knobs: its sections down the side, the chosen one's knobs on a board like an
//! effect's, and a picture of one note as the instrument plays it with the knobs as they stand.

use std::sync::{Arc, Mutex};

use djsugar_studio::Bank;
use djsugar_studio::instrument::{DRUM_KEYS, InstrumentSpec, Kind, deep};
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::{Fx, Item, Over};
use super::fxui_pics::{peaks, trace};
use super::fxui_shape::Envelope;
use super::fxui_wave::Wv;
use super::kit::{self, S1, S2, S3};
use super::mixer::{TINY, cut};
use super::{Cr, Create, SMALL, TOUCH, chip, fade, hit, sound};
use crate::create::knobs::CHANNEL_KNOB;
use crate::create::look;
use crate::state::{State, Target};

/// How wide the sections stand, and the room a picture takes beside the knobs or over them.
const PARTS: f32 = 150.0;
const RATE: f32 = 48_000.0;
/// The note drawn: how long it is held, how long it may ring, and the columns its loudness is drawn in.
const HELD: f32 = 1.0;
const RING: f32 = 1.0;
const COLUMNS: usize = 120;
/// Points of the wave drawn of its middle.
const WAVE: usize = 320;

/// One note as the instrument played it: its loudness by column, and a few turns of its wave.
#[derive(Debug, PartialEq)]
struct Note {
    loud: Vec<f32>,
    wave: Vec<f32>,
}

/// The last note drawn and the one being played off the screen's thread, by what they were played with.
#[derive(Debug, Default)]
pub(super) struct Heard {
    done: Option<(InstrumentSpec, Note)>,
    #[allow(clippy::type_complexity, reason = "a slot the player's thread fills once")]
    job: Option<(InstrumentSpec, Arc<Mutex<Option<Note>>>)>,
}

/// Plays one note of `spec` in the middle of its range.
fn play(spec: &InstrumentSpec) -> Note {
    let key = match spec.kind {
        Kind::Drums => DRUM_KEYS[0],
        Kind::Drum => djsugar_studio::instrument::drum::HOME,
        _ => 48,
    };
    let mut inst = spec.build(&Bank::default(), RATE);
    let n = ((HELD + RING) * RATE) as usize;
    let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
    inst.note_on(key, 0.8);
    let held = (HELD * RATE) as usize;
    for at in (0..n).step_by(64) {
        if at <= held && held < at + 64 {
            inst.note_off(key);
        }
        let end = (at + 64).min(n);
        inst.render(&mut l[at..end], &mut r[at..end]);
    }
    let mid: Vec<f32> = l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5).collect();
    // The wave from where it rises through nothing, once the note has settled.
    let from = (4800..n - 2048).find(|&i| mid[i - 1] <= 0.0 && mid[i] > 0.0).unwrap_or(4800);
    let top = mid[from..from + 1600].iter().fold(1e-4f32, |m, v| m.max(v.abs()));
    let wave = (0..WAVE).map(|k| mid[from + k * 1600 / WAVE] / top).collect();
    Note { loud: peaks(&mid, COLUMNS).collect(), wave }
}

impl Create {
    /// The switch between the open channel's presets and its knobs, where it has any.
    pub(super) fn knobs_chip(&self, p: &mut Painter, s: &mut State, r: Rect) {
        if !self.project.channels[self.channel].descs().is_empty() {
            let word = if r.w < 60.0 { "" } else { "Knobs" };
            chip(p, s, r, word, self.fx.knobs, Cr::Fx(Fx::Knobs));
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.plug_chip(p, s, Rect::new(r.x - r.w - S2, r.y, r.w, r.h));
    }

    /// Whether the SOUND section shows the instrument's knobs.
    pub(super) fn knobs_shown(&self) -> bool {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if self.plug_shown() {
            return true;
        }
        self.fx.knobs && !self.project.channels[self.channel].descs().is_empty()
    }

    /// The instrument of the open channel in `r`.
    pub(super) fn synth_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if self.plug_shown() {
            return self.plug_sound(p, s, r);
        }
        let c = self.channel;
        let Some(spec) = self.project.channels[c].spec() else { return };
        let tint = look::hue(c);
        let descs = spec.descs();
        let groups = spec.groups();
        let whole = [("Knobs", 0, descs.len())];
        let parts: Vec<(&str, usize, usize)> = match groups {
            [] => whole.to_vec(),
            _ => groups.iter().map(|g| (g.name, g.first, g.count)).collect(),
        };
        let part = usize::from(self.fx.part).min(parts.len() - 1);
        let mut body = Rect::new(r.x + S2, r.y, r.w - S2 * 2.0, r.h - S1);
        if let Over::Places(id) = self.fx.over {
            let names = spec.choices(usize::from(id.index.saturating_sub(CHANNEL_KNOB)));
            return self.place_list(p, s, body, id, names);
        }
        if self.fx.over == Over::Wave && self.draws_wave() {
            return self.wave_board(p, s, body, tint);
        }
        if self.fx.over == Over::Layouts {
            return self.layout_list(p, s, body, &spec, tint);
        }
        let turned = !self.project.channels[c].knobs.is_empty();
        if parts.len() > 1 || turned {
            // On a phone held upright the knobs need the room more.
            let wide = if r.w < 380.0 {
                92.0
            } else if r.w < 480.0 {
                108.0
            } else {
                PARTS
            };
            let side = Rect::new(body.x, body.y, wide, body.h);
            hit(s, side, Target::Create(Cr::Fx(Fx::Ground)));
            // Under the sections: a wave of one's own where it can have one, and the sound as it came.
            let mut more = Vec::new();
            if self.draws_wave() {
                more.push(("Draw a wave", Fx::Wave(Wv::Open)));
            }
            if turned {
                more.push(("As it came", Fx::Plain));
            }
            let rows = parts.len() + more.len();
            let most = (rows as f32 * (TOUCH + S1) - side.h).max(0.0);
            self.fx.scroll_to(most);
            for n in 0..rows {
                let b = Rect::new(side.x, side.y + n as f32 * (TOUCH + S1) - self.fx.scrolled_by(), wide, TOUCH);
                if cut(b, side).is_none_or(|c| c.h < TOUCH - 0.5) {
                    continue;
                }
                match parts.get(n) {
                    Some(x) => chip(p, s, b, x.0, n == part, Cr::Fx(Fx::Part(n as u8))),
                    None => more.get(n - parts.len()).map_or(0.0, |m| chip(p, s, b, m.0, false, Cr::Fx(m.1))),
                };
            }
            body = Rect::new(body.x + wide + S3, body.y, body.w - wide - S3, body.h);
        }
        let (_, first, count) = parts[part];
        if Self::has_matrix(&spec, first) {
            return self.matrix_board(p, s, body, &spec, first, tint);
        }
        if Self::has_columns(&spec, first) {
            return self.columns_board(p, s, body, &spec, (first, count), tint);
        }
        if matches!(spec.kind, Kind::Deep { .. }) && first == deep::at::ROW {
            return self.rows_board(p, s, body, &spec, tint);
        }
        let items: Vec<Item> = (first..(first + count).min(descs.len()))
            .filter_map(|n| {
                let id = ParamId::new(c as u16, Slot::Source, CHANNEL_KNOB.checked_add(u8::try_from(n).ok()?)?);
                let v = spec.value(n);
                Some(Item {
                    id,
                    name: descs[n].name.into(),
                    text: spec.text(n, v),
                    places: spec.choices(n),
                    v,
                    d: descs[n],
                })
            })
            .collect();
        // The picture beside the knobs on a phone held across, over them where it is tall.
        let shape = Envelope::of(&spec, first, count);
        let (pic, board) = if body.h < 420.0 {
            let sampled = Self::place_knobs(&spec, first).is_some();
            let w = (body.w * if shape.is_some() || sampled { 0.46 } else { 0.34 }).floor();
            (Rect::new(body.x + body.w - w, body.y, w, body.h), Rect::new(body.x, body.y, body.w - w - S2, body.h))
        } else {
            let h = (body.h * 0.36).floor();
            (Rect::new(body.x, body.y, body.w, h), Rect::new(body.x, body.y + h + S2, body.w, body.h - h - S2))
        };
        self.fx.scales.clear();
        let filter = Self::filter_knobs(&spec, first, count);
        match (filter, shape) {
            _ if self.place_picture(p, s, pic, &spec, first, tint) => {}
            // A filter with its own envelope has a picture of each.
            (Some(f), Some(e)) => {
                let half = ((pic.h - S1) * 0.5).floor();
                self.filter_picture(p, s, Rect::new(pic.x, pic.y, pic.w, half), &spec, f, tint);
                let low = Rect::new(pic.x, pic.y + half + S1, pic.w, pic.h - half - S1);
                self.envelope_picture(p, s, low, &e, tint);
            }
            (Some(f), None) => self.filter_picture(p, s, pic, &spec, f, tint),
            (None, Some(e)) => self.envelope_picture(p, s, pic, &e, tint),
            (None, None) if self.wave_picture(p, pic, &spec, first, tint) => {}
            (None, None) => self.note_heard(p, s, pic, &spec, tint),
        }
        self.board(p, s, board, &items, tint);
    }

    /// One note of `spec` drawn in `r`: its loudness from the key down to its end, and its wave; a tap plays it.
    fn note_heard(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, tint: u32) {
        kit::well(p, r);
        hit(s, r, Target::Create(Cr::Sound(sound::Sp::Hear)));
        if !spec.kind.samples().is_empty() {
            return kit::centred(p, r, SMALL, "Tap to hear it");
        }
        let heard = &mut self.heard_note;
        if let Some((of, job)) = &heard.job
            && let Some(note) = job.lock().ok().and_then(|mut g| g.take())
        {
            heard.done = Some((of.clone(), note));
            heard.job = None;
        }
        if heard.job.is_none() && heard.done.as_ref().is_none_or(|d| d.0 != *spec) {
            let slot = Arc::new(Mutex::new(None));
            let (put, of) = (slot.clone(), spec.clone());
            std::thread::spawn(move || {
                let note = play(&of);
                if let Ok(mut g) = put.lock() {
                    *g = Some(note);
                }
            });
            heard.job = Some((spec.clone(), slot));
        }
        // Another instrument's note says nothing of this one; this one's with a knob elsewhere stays until the next.
        let Some((_, note)) = heard.done.as_ref().filter(|d| d.0.kind == spec.kind) else { return };
        let half = (r.h - S2 * 3.0) * 0.5;
        let (top, low) = (Rect::new(r.x + S2, r.y + S2, r.w - S2 * 2.0, half), r.y + S2 * 2.0 + half);
        let w = top.w / note.loud.len() as f32;
        for (n, &v) in note.loud.iter().enumerate() {
            // On decibels, so what rings on still shows.
            let h = ((20.0 * v.max(1e-6).log10() + 48.0) / 48.0).clamp(0.0, 1.0) * top.h;
            p.rect(top.x + n as f32 * w, top.y + top.h - h, (w - 0.6).max(1.0), h, 0.0, fade(tint, 0xb0));
        }
        let off = top.x + top.w * HELD / (HELD + RING);
        p.rect(off, top.y, 1.0, top.h, 0.0, kit::TEXT3);
        p.text(off + S1, top.y + 9.0, Style { colour: kit::TEXT2, ..TINY }, "Key up");
        let mid = low + half * 0.5;
        p.rect(top.x, mid, top.w, 1.0, 0.0, kit::LINE);
        let last = note.wave.len() - 1;
        let n = top.w.max(2.0) as usize;
        let y = |k: usize| mid - note.wave[(k * last / n).min(last)].clamp(-1.0, 1.0) * half * 0.46;
        trace(p, Rect::new(top.x, low, top.w, half), n, y, tint, 0.0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Sound;
    use crate::state::View;

    fn open(kind: Kind) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        s.create.project.set_sound(c, Sound::Studio(InstrumentSpec::new(kind)));
        s.create.fx.knobs = true;
        s
    }

    #[test]
    fn every_knob_of_every_instrument_is_on_a_page_a_finger_can_turn() {
        let older = [Kind::Synth, Kind::Drums, Kind::Bass808, Kind::Trio, Kind::Bass, Kind::Deep { table: None }];
        for kind in older.into_iter().chain([
            Kind::Organ,
            Kind::Drum,
            Kind::Epiano,
            Kind::Piano,
            Kind::Six,
            Kind::Partials { image: None },
            Kind::Grains { sample: None },
            Kind::Analog,
        ]) {
            let spec = InstrumentSpec::new(kind.clone());
            let parts = spec.groups().len().max(1);
            for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
                let mut s = open(kind.clone());
                let mut seen = vec![false; spec.descs().len()];
                for (part, page) in (0..parts).flat_map(|a| (0..5).map(move |b| (a, b))) {
                    (s.create.fx.part, s.create.fx.page) = (part as u8, page);
                    paint_at(&mut s, w, h);
                    for x in &s.hits {
                        if x.target == Target::Create(Cr::Fx(Fx::Columns)) {
                            let (_, first, count) = s.create.fx.columns;
                            assert!(x.rect.w >= 200.0 && x.rect.h >= 120.0, "{:?}", x.rect);
                            seen[first..first + count].fill(true);
                        }
                        let Target::Create(Cr::Turn(id)) = x.target else { continue };
                        if id.slot == Slot::Source && id.index >= CHANNEL_KNOB {
                            assert!(x.rect.w >= TOUCH - 0.5 && x.rect.h >= TOUCH - 0.5, "{kind:?}: {:?}", x.rect);
                            seen[usize::from(id.index - CHANNEL_KNOB)] = true;
                        }
                        if let Target::Create(Cr::Fx(Fx::Places(id))) = x.target {
                            seen[usize::from(id.index - CHANNEL_KNOB)] = true;
                        }
                    }
                }
                let lost: Vec<_> = (0..seen.len())
                    .filter(|&n| !seen[n] && spec.choices(n).is_none())
                    .map(|n| spec.descs()[n].name)
                    .collect();
                assert!(lost.is_empty(), "{kind:?} at {w} shows no {lost:?}");
            }
        }
    }

    #[test]
    fn a_turned_knob_changes_the_note_drawn_and_as_it_came_puts_it_back() {
        let mut s = open(Kind::Synth);
        paint_at(&mut s, 890.0, 411.0);
        let id = ParamId::new(s.create.channel as u16, Slot::Source, CHANNEL_KNOB + 13);
        let before = s.create.project.learned(id).unwrap();
        let spec = s.create.project.channels[s.create.channel].spec().unwrap();
        s.with_create(|c, _| c.project.set_learned(id, 1.0));
        let long = s.create.project.channels[s.create.channel].spec().unwrap();
        let loud = |s: &InstrumentSpec| play(s).loud[COLUMNS * 3 / 4];
        assert!(loud(&long) > loud(&spec) * 4.0, "a long release rings on after the key");
        s.with_create(|c, s| c.fx_press(s, Fx::Plain));
        assert_eq!(s.create.project.learned(id), Some(before));
    }
}
