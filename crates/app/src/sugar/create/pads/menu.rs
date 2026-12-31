//! The lists that open from a pad's buttons: what cuts it, its strip, its key, its colour, how a loop is cut, in
//! which order its slices go into the pattern.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::super::kit::{self, Look, S1, S2, S3};
use super::super::{Cr, Create, LABEL, SUGAR, Sound, TOUCH, fade, hit, say};
use super::Pd;
use super::dials::OPEN;
use crate::create::COLOURS;
use crate::create::ideas::BEATS;
use crate::create::look;
use crate::create::pads::{Kit, Pad, Source, Turn, part_name};
use crate::state::{State, Target};
use djsugar_studio::instrument::DRUM_PARTS;
use djsugar_studio::instrument::presets::{self, Family};
use djsugar_studio::instrument::region::Pass;

/// Which list is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Edit,
    /// The group a pad is in, and the one it cuts.
    Choke,
    Strip,
    Key,
    Colour,
    /// A drum put over the pad's layers, and one in place of the open layer.
    Add,
    Change,
    Filter,
    /// How many of a loop's hits are cuts, and what else it is cut by.
    Hits,
    Slice,
    Tempo,
    Notes,
    Fill,
    Beat,
    /// How fast a held pad is struck again and again.
    Roll,
}

/// A row of a list: its words, whether it is what stands now, and a colour to show.
pub(super) type Item = (String, bool, Option<u32>);

/// Choke groups a pad can be in.
pub(super) const GROUPS: u8 = 8;
/// The lowest and highest keys a pad is given from the list.
const KEYS: std::ops::RangeInclusive<u8> = 24..=96;
/// What a loop is cut into: the beats of a slice, and slices of the same length.
pub(super) const BEAT_CUTS: [(&str, f64); 5] = [
    ("Two beats each", 2.0),
    ("A beat each", 1.0),
    ("Half beats", 0.5),
    ("Quarter beats", 0.25),
    ("Eighth beats", 0.125),
];
pub(super) const EVEN: [usize; 6] = [2, 4, 8, 16, 32, 64];
/// The bars a loop is said to last.
const BARS: [u32; 5] = [1, 2, 4, 8, 16];
const FILTERS: [(&str, Pass); 5] = [
    ("Open", Pass::All),
    ("Low pass", Pass::Low),
    ("High pass", Pass::High),
    ("Band pass", Pass::Band),
    ("Notch", Pass::Notch),
];
/// How far apart a held pad's strikes come: a name and the engine's ticks, off first.
const ROLLS: [(&str, u32); 9] = [
    ("Off", 0),
    ("1/4", 960),
    ("1/8", 480),
    ("1/8 triplet", 320),
    ("1/16", 240),
    ("1/16 triplet", 160),
    ("1/32", 120),
    ("1/32 triplet", 80),
    ("1/64", 60),
];
const CELL: f32 = TOUCH;

/// The name of roll `ticks`, short enough for its button: a triplet has a T.
pub(super) fn roll_name(ticks: u32) -> String {
    let name = ROLLS.iter().find(|r| r.1 == ticks).map_or("Roll", |r| r.0);
    if ticks == 0 { "Roll".to_owned() } else { name.replace(" triplet", "T") }
}

/// The drums a layer can play that come with the app: the built-in kit's, then the designed ones.
fn drums() -> impl Iterator<Item = Source> {
    let built = (0..DRUM_PARTS.len() as u8).map(Source::Drum);
    built.chain(presets::of(Family::Drum).map(|(_, p)| Source::Made(p.name.to_owned())))
}

pub(super) fn source_name(s: &Source) -> String {
    match s {
        Source::Drum(n) => part_name(*n).to_owned(),
        Source::Made(n) => n.clone(),
        Source::File(f) => super::stem(f),
        Source::Of { file, sound, .. } => format!("{} {}", super::stem(file), sound + 1),
    }
}

pub(super) fn filter_name(pad: &Pad) -> &'static str {
    let pass = pad.heard_tone().map_or(Pass::All, |t| t.pass);
    FILTERS.iter().find(|f| f.1 == pass).map_or("Open", |f| f.0)
}

/// What can be done to the chosen pad, or to a loop's slices.
#[derive(Clone, Copy)]
enum Act {
    Swap,
    Copy,
    Empty,
    Colour,
    Rename,
    Open,
    ToChannel,
    AllToChannels,
    Level,
    Files,
}

impl Create {
    /// What the chosen pad's list offers, as far as the pad has it.
    fn pad_edits(&self) -> Vec<(Act, &'static str)> {
        let mut v =
            vec![(Act::Swap, "Swap with"), (Act::Copy, "Copy onto"), (Act::Empty, "Empty it"), (Act::Colour, "Colour")];
        v.push((Act::Rename, "Rename"));
        if self.pad_file().is_some() {
            v.push((Act::Open, "Edit its sound"));
        }
        v.extend([(Act::ToChannel, "To its own channel"), (Act::AllToChannels, "All to channels")]);
        if self.kit().is_some_and(|k| k.span().is_some()) {
            v.extend([(Act::Level, "Slices as loud"), (Act::Files, "Slices as files")]);
        }
        v
    }

    fn pad_edit(&mut self, s: &mut State, act: Act) {
        match act {
            Act::Swap | Act::Copy => {
                let how = if matches!(act, Act::Swap) { super::Moving::Swap } else { super::Moving::Copy };
                // Picked again, it is called off.
                if self.pads.moving.take() != Some(how) {
                    self.pads.moving = Some(how);
                    let what = if how == super::Moving::Swap { "swap it with" } else { "copy it onto" };
                    say(s, format!("Now tap the pad to {what}"));
                }
            }
            Act::Empty => self.change(|p| *p = Pad::default()),
            Act::Rename => self.pads_press(s, super::Pd::Rename),
            Act::Colour => self.pads.menu = Some((Menu::Colour, self.pads.menu_box)),
            Act::Open => self.ed_press(s, super::super::edit::Ed::Pad),
            Act::ToChannel => self.pad_to_channel(s),
            Act::AllToChannels => self.all_to_channels(s),
            Act::Level => self.level_slices(s),
            Act::Files => self.slices_to_files(s),
        }
    }

    /// Where pads of any channel play a part of the file at `path`, and which. Those that play all of it always do.
    pub(in crate::sugar::create) fn parts_of(&self, path: &std::path::Path) -> Vec<super::Part> {
        let mut out = Vec::new();
        for (c, channel) in self.project.channels.iter().zip(self.project.engine_ids().0) {
            let Sound::Kit(k) = &c.sound else { continue };
            for (pad, p) in k.pads.iter().enumerate() {
                let plays =
                    |l: &(usize, &crate::create::pads::Layer)| matches!(&l.1.source, Source::File(f) if f == path);
                let layers = p.layers.iter().enumerate().filter(plays);
                out.extend(layers.map(|(layer, l)| super::Part { channel, pad, layer, part: l.part }));
            }
        }
        out.retain(|p: &super::Part| p.part != (0.0, 1.0));
        out
    }

    /// The file the chosen pad's open layer plays, when it is one.
    pub(in crate::sugar::create) fn pad_file(&self) -> Option<std::path::PathBuf> {
        match &self.kit()?.pads.get(self.pads.chosen)?.layers.get(self.pads.layer)?.source {
            Source::File(f) => Some(f.clone()),
            _ => None,
        }
    }

    fn pad_menu_rows(&self, m: Menu) -> Vec<Item> {
        let i = self.pads.chosen;
        let empty = Pad::default();
        let Some(k) = self.kit() else { return Vec::new() };
        let pad = k.pads.get(i).unwrap_or(&empty);
        let plain = |words: &[&str]| words.iter().map(|w| ((*w).to_owned(), false, None)).collect::<Vec<_>>();
        match m {
            Menu::Edit => self.pad_edits().iter().map(|(_, word)| ((*word).to_owned(), false, None)).collect(),
            Menu::Choke => {
                let none = std::iter::once(("Rings on".to_owned(), pad.choke == 0 && pad.cuts == 0, None));
                let of = (1..=GROUPS).map(|n| (format!("Group {n}"), pad.choke == n, None));
                none.chain(of).chain((1..=GROUPS).map(|n| (format!("Only cuts {n}"), pad.cuts == n, None))).collect()
            }
            Menu::Hits => {
                let one =
                    |n: u8| (format!("{n}0% of its hits"), (self.pads.sense * 10.0).round() == f32::from(n), None);
                (1..=10).map(one).collect()
            }
            Menu::Strip => {
                let one = |(n, s): (usize, &crate::create::Strip)| {
                    (s.name.clone(), pad.strip == Some(n), Some(super::super::mixer::tint_of(n, s)))
                };
                let own = std::iter::once(("Channel's own".to_owned(), pad.strip.is_none(), None));
                own.chain(self.project.strips.iter().enumerate().map(one)).collect()
            }
            Menu::Key => {
                let own = format!("Its place: {}", look::name(Kit::key(i)));
                let first = [(own, pad.key.is_none(), None), ("Play it".to_owned(), self.pads.hearing.is_some(), None)];
                first.into_iter().chain(KEYS.map(|n| (look::name(n), pad.key == Some(n), None))).collect()
            }
            Menu::Colour => {
                let ink = |n: usize| if n == 0 { self.tint(self.channel) } else { rgb(COLOURS[n]) };
                let one = |n: usize| {
                    let word = if n == 0 { "Channel's" } else { "" };
                    (word.to_owned(), usize::from(pad.colour) == n, Some(ink(n)))
                };
                (0..COLOURS.len()).map(one).collect()
            }
            Menu::Add => drums().map(|d| (source_name(&d), false, None)).collect(),
            Menu::Change => {
                let now = pad.layers.get(self.pads.layer).map(|l| &l.source);
                drums().map(|d| (source_name(&d), now == Some(&d), None)).collect()
            }
            Menu::Filter => {
                let now = filter_name(pad);
                FILTERS.iter().map(|f| (f.0.to_owned(), f.0 == now, None)).collect()
            }
            Menu::Slice => {
                let mut v = plain(&["At every hit", "A bar each"]);
                v.extend(plain(&BEAT_CUTS.map(|b| b.0)));
                v.extend(EVEN.map(|n| (format!("{n} equal"), false, None)));
                let marks = self.loop_look().map_or(0, |l| l.marks.len());
                v.push((format!("Its {marks} markers"), false, None));
                v.push(("Take the whole sound".to_owned(), false, None));
                if let Some((name, _)) = &self.picked {
                    v.push((format!("Add {name}"), false, None));
                }
                v
            }
            Menu::Tempo => {
                let bpm = k.bpm.unwrap_or(self.project.bpm);
                let mut v = vec![
                    (format!("Double, {:.0}", bpm * 2.0), false, None),
                    (format!("Half, {:.0}", bpm * 0.5), false, None),
                    (format!("The song's, {:.0}", self.project.bpm), false, None),
                ];
                v.extend(BARS.map(|n| (format!("{n} bar{} long", if n == 1 { "" } else { "s" }), false, None)));
                v
            }
            Menu::Notes => plain(&Turn::ALL.map(Turn::name)),
            Menu::Fill => plain(&[
                "Every 2 steps",
                "Every 4 steps",
                "Every 8 steps",
                "A step earlier",
                "A step later",
                "At random",
                "Clear this pad",
                "Clear all pads",
            ]),
            Menu::Beat => plain(&BEATS.map(|b| b.0)),
            Menu::Roll => ROLLS.iter().map(|r| (r.0.to_owned(), r.1 == self.pads.roll, None)).collect(),
        }
    }

    /// Row `n` of list `m` taken.
    fn pad_menu_take(&mut self, s: &mut State, m: Menu, n: usize) {
        match m {
            Menu::Edit => {
                if let Some((act, _)) = self.pad_edits().get(n) {
                    self.pad_edit(s, *act);
                }
            }
            Menu::Choke => {
                let (choke, cuts) =
                    self.kit().and_then(|k| k.pads.get(self.pads.chosen)).map_or((0, 0), |p| (p.choke, p.cuts));
                let n = n as u8;
                // The chosen pad's own group again takes it out, and the rest with it.
                self.change_all(|p| match n.checked_sub(GROUPS) {
                    _ if n == 0 => (p.choke, p.cuts) = (0, 0),
                    None | Some(0) => p.choke = if choke == n { 0 } else { n },
                    Some(k) => p.cuts = if cuts == k { 0 } else { k },
                });
            }
            Menu::Hits => {
                self.pads.sense = (n + 1) as f32 / 10.0;
                self.cut_at_hits(s, None);
            }
            Menu::Strip => {
                let to = n.checked_sub(1);
                self.change_all(|p| p.strip = to);
            }
            Menu::Key if n == 1 => {
                self.pads.hearing = Some((self.channel, self.pads.chosen));
                self.start(s);
                say(s, "Now play the key or the pad of your keyboard for it".into());
            }
            Menu::Key => self.key_pad(n.checked_sub(2).map(|k| KEYS.start() + k as u8)),
            Menu::Colour => self.change_all(|p| p.colour = n as u8),
            Menu::Add | Menu::Change => {
                let Some(source) = drums().nth(n) else { return };
                let name = source_name(&source);
                if m == Menu::Add {
                    return self.add_layer(s, &name, source);
                }
                let layer = self.pads.layer;
                self.change(|p| {
                    let Some(l) = p.layers.get_mut(layer) else { return };
                    // A pad still named for its first sound takes the new one's name.
                    let old = source_name(&l.source);
                    (l.source, l.part) = (source, (0.0, 1.0));
                    if layer == 0 && p.name == old {
                        p.name = name;
                    }
                });
                self.sound_pad(s);
            }
            Menu::Filter => {
                let Some(&(_, pass)) = FILTERS.get(n) else { return };
                self.change_all(|p| {
                    let now = p.heard_tone().unwrap_or(OPEN);
                    // One that would let everything through starts where it is heard.
                    let cutoff = match pass {
                        Pass::Low if now.cutoff > 8000.0 => 1500.0,
                        Pass::High if now.cutoff > 8000.0 || now.cutoff < 60.0 => 400.0,
                        Pass::Band | Pass::Notch if now.cutoff > 8000.0 => 1000.0,
                        _ => now.cutoff,
                    };
                    (p.tone, p.filter) = (0.0, None);
                    if pass != Pass::All {
                        p.filter = Some(djsugar_studio::instrument::region::Tone { pass, cutoff, ..now });
                    }
                });
                self.sound_pad(s);
            }
            Menu::Slice => self.slice_by(s, n),
            Menu::Tempo => {
                let (song, bar) = (self.project.bpm, self.project.bar_steps() as f32 / 4.0);
                let Some(long) = self.loop_seconds() else { return };
                self.edit();
                let Some(k) = self.kit_mut() else { return };
                let now = k.bpm.unwrap_or(song);
                let bpm = match n {
                    0 => now * 2.0,
                    1 => now * 0.5,
                    2 => song,
                    _ => BARS.get(n - 3).map_or(now, |b| *b as f32 * bar * 60.0 / long as f32),
                };
                k.bpm = Some(bpm.clamp(20.0, 400.0));
                self.sound_pad(s);
            }
            Menu::Notes => {
                if let Some(turn) = Turn::ALL.get(n) {
                    self.loop_to_notes(s, *turn);
                }
            }
            Menu::Fill => self.fill_pad(n),
            Menu::Beat => self.beat_on_pads(s, n),
            Menu::Roll => {
                self.pads.roll = ROLLS.get(n).map_or(0, |r| r.1);
                self.start(s);
            }
        }
    }

    /// Opens list `m` from the button pressed, or shuts it.
    pub(super) fn pad_menu_open(&mut self, s: &State, m: Menu) {
        let at = s.rect_of(Target::Create(Cr::Pads(Pd::Menu(m))));
        self.pads.menu = at.filter(|_| self.pads.menu.is_none_or(|o| o.0 != m)).map(|r| (m, r));
        self.pads.menu_scroll = 0.0;
    }

    pub(super) fn pad_menu_let(&mut self, s: &mut State, n: usize) {
        if let Some((m, _)) = self.pads.menu.take() {
            self.pad_menu_take(s, m, n);
        }
    }

    /// The open list over `r`, by the button it opened from: as many columns as its words leave room for.
    pub(super) fn pad_menu_draw(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((m, from)) = self.pads.menu else { return };
        let items = self.pad_menu_rows(m);
        if items.is_empty() {
            self.pads.menu = None;
            return;
        }
        hit(s, r, Target::Create(Cr::Pads(Pd::Shut)));
        let dot = if items.iter().any(|i| i.2.is_some()) { 20.0 } else { 0.0 };
        let wide = items.iter().map(|i| p.text_width(LABEL, &i.0)).fold(0.0, f32::max) + 2.0 * S3 + dot;
        let cell = wide.clamp(TOUCH, 200.0);
        let room = r.w - 2.0 * S2 - 2.0 * S2;
        // Near as wide as it is tall, so nothing is far from the finger.
        let across = ((items.len() as f32 * CELL / cell).sqrt().ceil() as usize).max(1);
        let most = ((room / cell) as usize).max(1);
        let tall = ((r.h - 4.0 * S2) / CELL).floor().max(1.0) as usize;
        let across = across.max(items.len().div_ceil(tall)).clamp(1, most);
        let rows = items.len().div_ceil(across);
        let (w, h) = (across as f32 * cell + 2.0 * S2, rows.min(tall) as f32 * CELL + 2.0 * S2);
        let x = (from.x + from.w * 0.5 - w * 0.5).clamp(r.x + S2, (r.x + r.w - w - S2).max(r.x + S2));
        let under = from.y + from.h + S1;
        let y = if under + h <= r.y + r.h - S1 { under } else { (from.y - h - S1).max(r.y + S1) };
        let y = y.min(r.y + r.h - h - S1);
        p.layer();
        let at = Rect::new(x, y, w, h);
        kit::sheet(p, at);
        self.pads.menu_box = at;
        hit(s, at, Target::Create(Cr::Pads(Pd::Pick(u16::MAX))));
        self.pads.menu_scroll = self.pads.menu_scroll.clamp(0.0, (rows - rows.min(tall)) as f32 * CELL);
        let first = (self.pads.menu_scroll / CELL).round() as usize;
        for (n, (word, on, ink)) in items.iter().enumerate().skip(first * across).take(tall * across) {
            let b =
                Rect::new(x + S2 + (n % across) as f32 * cell, y + S2 + (n / across - first) as f32 * CELL, cell, CELL);
            let t = Target::Create(Cr::Pads(Pd::Pick(n as u16)));
            let inside = Rect::new(b.x + 1.0, b.y + 1.0, b.w - 2.0, b.h - 2.0);
            let (d, text) = kit::face(p, s, inside, if *on { Look::On(SUGAR) } else { Look::Quiet }, t);
            match ink {
                Some(ink) if word.is_empty() => p.disc(d.x + d.w * 0.5, d.y + d.h * 0.5, 13.0, *ink, *ink),
                Some(ink) => p.disc(d.x + S3 + 2.0, d.y + d.h * 0.5, 5.0, *ink, *ink),
                None => {}
            }
            let x = d.x + S3 - 1.0 + if ink.is_some() { dot } else { 0.0 };
            p.text_in(x, d.y + d.h * 0.5 + 4.0, d.x + d.w - x - 4.0, Style { colour: text, ..LABEL }, word);
            hit(s, b, t);
        }
        // How far down a long list is.
        if rows > tall {
            let track = h - 2.0 * S2;
            let (len, at) = (track * tall as f32 / rows as f32, track * first as f32 / rows as f32);
            p.rect(x + w - 5.0, y + S2 + at, 2.5, len, 1.25, fade(look::HEAD, 0x50));
        }
    }

    /// The chosen pad on a channel of its own.
    fn pad_to_channel(&mut self, s: &mut State) {
        let (c, i) = (self.channel, self.pads.chosen);
        let apart =
            if self.project.pad_chokes(c, i) { "; it and the pads left no longer cut each other off" } else { "" };
        self.edit();
        match self.project.pad_to_channel(c, i) {
            Some(n) => say(s, format!("{} is a channel now, with its notes{apart}", self.project.channels[n].name)),
            None => say(s, "This pad is empty".into()),
        }
    }

    fn all_to_channels(&mut self, s: &mut State) {
        let c = self.channel;
        let chokes = (0..self.kit().map_or(0, |k| k.pads.len())).any(|i| self.project.pad_chokes(c, i));
        let apart = if chokes { "; hats and others that cut each other off ring on" } else { "" };
        self.edit();
        let n = self.project.pads_to_channels(c);
        say(s, format!("{n} pads are channels now, with their notes{apart}"));
    }
}
