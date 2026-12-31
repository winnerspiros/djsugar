//! The kits page: the ready kits, the player's own and the folders of drums found, each put on the pads with a tap.

use std::path::{Path, PathBuf};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::kit::{self, S1, S2, S3};
use super::super::style_icons::Icon;
use super::super::{Cr, Create, LABEL, SMALL, Sound, TEXT, hit, own_dirs, say};
use super::menu::Menu;
use super::{FILE_ROW, Pd, Slot, TOOL, answer, aside, stem, tools};
use crate::create::kits;
use crate::create::pads::{Kit, audio_in};
use crate::state::{State, Target};

/// The least a kit's tile is across.
const TILE: f32 = 138.0;

/// The kits to pick from, past the ready ones.
#[derive(Default)]
pub(super) struct Shelf {
    own: Option<Vec<(String, PathBuf)>>,
    folders: Option<Vec<PathBuf>>,
    finding: Option<Slot<Vec<PathBuf>>>,
    /// The tile whose files are being read, and the channel it is for.
    reading: Option<Reading>,
    /// The kit last put on the pads.
    on: Option<Which>,
    pub scroll: f32,
    pub list: Option<Rect>,
}

/// A kit on its way: its tile and name, the channel it was picked for by its id in the engine, and its sounds as they are read.
struct Reading {
    tile: Which,
    name: String,
    channel: u16,
    read: Slot<Option<kits::Read>>,
}

impl Shelf {
    pub fn busy(&self) -> bool {
        self.finding.is_some() || self.reading.is_some()
    }

    /// `folders` as the only ones there, and `own` as the player's own.
    #[cfg(test)]
    pub fn show(&mut self, own: &[&str], folders: Vec<PathBuf>) {
        let own = own.iter().map(|n| (n.to_string(), PathBuf::from(n))).collect();
        (self.own, self.folders, self.finding) = (Some(own), Some(folders), None);
    }

    /// Takes in the folders found; none are looked for until the page is seen.
    fn tick(&mut self) {
        if let Some(found) = self.finding.as_ref().and_then(answer) {
            (self.folders, self.finding) = (Some(found), None);
        }
    }

    fn look(&mut self) {
        if self.own.is_none() {
            self.own = Some(kits::dir().map(|d| kits::kept(&d)).unwrap_or_default());
        }
        if self.folders.is_none() && self.finding.is_none() {
            self.finding = Some(aside("create-kits", || kits::find(own_dirs())));
        }
    }
}

/// Which kit it is: a ready one by its place, or the file or folder of another.
#[derive(Clone, Debug, PartialEq)]
enum Which {
    Ready(usize),
    At(PathBuf),
}

/// What a tile is: one of the ready kits, a kept one or a folder.
#[derive(Clone, Copy)]
enum Tile<'a> {
    Ready(usize, &'static str),
    Own(&'a str, &'a Path),
    Folder(&'a Path),
}

impl Tile<'_> {
    fn which(self) -> Which {
        match self {
            Tile::Ready(n, _) => Which::Ready(n),
            Tile::Own(_, path) | Tile::Folder(path) => Which::At(path.to_owned()),
        }
    }

    fn name(self) -> String {
        match self {
            Tile::Ready(_, name) => name.to_owned(),
            Tile::Own(name, _) => name.to_owned(),
            Tile::Folder(dir) => dir.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }
}

impl Shelf {
    fn tiles(&self) -> impl Iterator<Item = Tile<'_>> {
        let ready = kits::names().enumerate().map(|(n, name)| Tile::Ready(n, name));
        let own = self.own.iter().flatten().map(|(n, p)| Tile::Own(n, p));
        ready.chain(own).chain(self.folders.iter().flatten().map(|p| Tile::Folder(p)))
    }
}

impl Create {
    /// Tile `n` put on the pads, once its files are read beside the screen.
    pub(super) fn put_kit(&mut self, s: &mut State, n: usize) {
        let Some(tile) = self.pads.shelf.tiles().nth(n) else { return };
        let which = tile.which();
        let (name, channel) = (tile.name(), self.project.engine_ids().0[self.channel]);
        let read = match tile {
            Tile::Ready(k, _) => {
                self.pads.shelf.reading = None;
                if let Some(kit) = kits::ready(k) {
                    self.take_kit(s, which, &name, self.channel, kit);
                }
                return;
            }
            Tile::Own(_, path) => {
                let path = path.to_owned();
                aside("create-kit", move || kits::load(&path).map(kits::Read::of))
            }
            Tile::Folder(dir) => {
                let dir = dir.to_owned();
                aside("create-kit", move || Some(kits::Read::of(kits::of_files(&audio_in(&dir)))))
            }
        };
        self.pads.shelf.reading = Some(Reading { tile: which, name, channel, read });
    }

    /// Takes in a kit whose files have been read.
    pub(super) fn kits_tick(&mut self, s: &mut State) {
        self.pads.shelf.tick();
        let Some(got) = self.pads.shelf.reading.as_ref().and_then(|r| answer(&r.read)) else { return };
        let Some(Reading { tile, name, channel, .. }) = self.pads.shelf.reading.take() else { return };
        let Some(kits::Read { kit, sounds, gone }) = got.filter(|g| !g.kit.pads.is_empty()) else {
            return say(s, format!("{name} could not be read"));
        };
        if let Some(live) = &mut self.live {
            sounds.into_iter().for_each(|(path, sound)| live.decoded().keep(&path, sound));
        }
        let Some(c) = self.project.engine_ids().0.iter().position(|id| *id == channel) else { return };
        self.take_kit(s, tile, &name, c, kit);
        if gone > 0 {
            say(s, format!("{gone} of the sounds of {name} cannot be read"));
        }
    }

    /// Puts `new`, the kit `which`, on channel `c`'s pads. A pad keeps its strip and colour, and its key where the channel
    /// has notes, so the patterns and the mix stay as they are.
    fn take_kit(&mut self, s: &mut State, which: Which, name: &str, c: usize, mut new: Kit) {
        if !matches!(self.project.channels.get(c).map(|c| &c.sound), Some(Sound::Kit(_))) {
            return;
        }
        self.edit();
        let on = self.pads.shelf.on.take();
        let was = self.pads.shelf.tiles().find(|t| on.as_ref() == Some(&t.which())).map(|t| t.name());
        let played = self.project.patterns.iter().any(|p| !p.notes[c].is_empty());
        let ch = &mut self.project.channels[c];
        let Sound::Kit(old) = &mut ch.sound else { return };
        // A pad this kit has nothing for keeps its own for the next.
        new.pads.resize(new.pads.len().max(old.pads.len()), Default::default());
        for (p, was) in new.pads.iter_mut().zip(&old.pads) {
            (p.strip, p.key) = (was.strip, if played { was.key } else { p.key.or(was.key) });
            p.colour = if p.colour == 0 { was.colour } else { p.colour };
        }
        *old = new;
        // A channel still named for the pads or its last kit takes the new one's name.
        if ch.name == "Drum pads" || was.is_some_and(|w| w == ch.name) {
            name.clone_into(&mut ch.name);
        }
        self.pads.shelf.on = Some(which);
        if c == self.channel {
            self.pads.view = None;
            self.choose_pad(self.pads.chosen);
            self.sound_pad(s);
        }
    }

    pub(super) fn keep_kit(&mut self, s: &mut State) {
        let name = self.project.channels[self.channel].name.clone();
        let (Some(kit), Some(dir)) = (self.kit().cloned(), kits::dir()) else { return };
        match kits::keep(&kit, &name, &dir) {
            Ok(path) => say(s, format!("Kept as {} among your kits", stem(&path))),
            Err(e) => say(s, format!("Could not keep it: {e}")),
        }
        self.pads.shelf.own = None;
    }

    /// A kit with nothing on its pads.
    pub(super) fn empty_kit(&mut self) {
        self.edit();
        if let Some(k) = self.kit_mut() {
            *k = Kit::default();
            k.pad_mut(crate::create::pads::BANK - 1);
        }
        (self.pads.shelf.on, self.pads.shelf.reading, self.pads.view) = (None, None, None);
        self.choose_pad(0);
    }

    pub(super) fn pad_kits_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.pads.shelf.look();
        let items = [
            ("Keep this kit", false, Pd::KeepKit),
            ("Empty kit", false, Pd::EmptyKit),
            ("Beats", false, Pd::Menu(Menu::Beat)),
        ];
        let y = r.y + tools(p, s, Rect::new(r.x, r.y, r.w, TOOL), &items) + S1;
        let list = Rect::new(r.x, y, r.w, r.y + r.h - y);
        let shelf = std::mem::take(&mut self.pads.shelf);
        let n = shelf.tiles().count();
        let across = ((list.w / TILE) as usize).max(1);
        let w = list.w / across as f32;
        let fit = ((list.h / FILE_ROW) as usize).max(1);
        let rows = n.div_ceil(across);
        let scroll = shelf.scroll.clamp(0.0, rows.saturating_sub(fit) as f32 * FILE_ROW);
        let first = (scroll / FILE_ROW).round() as usize;
        for (k, tile) in shelf.tiles().enumerate().skip(first * across).take(fit * across) {
            let y = list.y + (k / across - first) as f32 * FILE_ROW;
            let b = Rect::new(list.x + (k % across) as f32 * w, y, w - S2, FILE_ROW - S1);
            let t = Target::Create(Cr::Pads(Pd::Kit(k as u16)));
            let on = shelf.on.as_ref().is_some_and(|on| *on == tile.which());
            if !on {
                p.rect(b.x, b.y, b.w, b.h, kit::R2, kit::INK2);
            }
            kit::row(p, s, b, on, t);
            let (mark, hue, name, kind) = match tile {
                Tile::Ready(_, name) => (Icon::Drum, kit::DRUMS, name.into(), "Ready kit"),
                Tile::Own(name, _) => (Icon::Star, kit::SUGAR, name.into(), "Yours"),
                Tile::Folder(dir) => {
                    (Icon::Files, kit::AUDIO, dir.file_name().unwrap_or_default().to_string_lossy(), "Folder")
                }
            };
            kit::badge(p, Rect::new(b.x + S2 - 1.0, b.y + (b.h - 28.0) * 0.5, 28.0, 28.0), mark, hue);
            let x = b.x + S2 + 28.0 + S3 - 2.0;
            p.text_in(x, b.y + b.h * 0.5 - 2.0, b.x + b.w - x - S1, Style { colour: TEXT, ..LABEL }, &name);
            p.text_in(x, b.y + b.h * 0.5 + 12.0, b.x + b.w - x - S1, SMALL, kind);
            hit(s, b, t);
        }
        self.pads.shelf = Shelf { scroll, list: Some(list), ..shelf };
    }
}
