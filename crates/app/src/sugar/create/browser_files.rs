//! The FILE sheet over the section shown: the project (new, open, save, hand on), its export, and the gear it is
//! played from.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::kit::Icon;
use super::{Cr, Create, Grab, MIDI_DEPTH, MIDI_LOOK, RACK, SUGAR, hit, kit, say, stem};
use crate::create::render::What;
use crate::create::{Project, bundle, file_name};
use crate::state::{State, Target};

/// What a press on the sheet touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sh {
    Tab(u8),
    /// Its ground, dragged to scroll it.
    Body,
    Close,
    /// Kept under the next version's name.
    Version,
    /// Kept among the templates new projects start from.
    Template,
    /// Kept with every sound it plays in one file.
    Bundle,
    /// The song, or the open pattern, as a MIDI file.
    MidiSong,
    MidiPattern,
    /// A kept project's channels and patterns added to this one.
    Add(usize),
    /// A MIDI file as a song of its own.
    AsSong(usize),
}

pub const PROJECT: u8 = 0;
pub const PARTS: u8 = 1;
pub const UNDO: u8 = 2;
pub const BACKUPS: u8 = 3;
pub const EXPORT: u8 = 4;
pub const DEVICES: u8 = 5;
pub const TIED: u8 = 6;
pub const SYNC: u8 = 7;
pub const AUDIO: u8 = 8;
const TABS: [&str; 9] = ["Project", "Parts", "Undo", "Backups", "Export", "Gear", "Learned", "Sync", "Audio"];
const MARKS: [Icon; 9] =
    [Icon::Song, Icon::Clone, Icon::Undo, Icon::Save, Icon::Export, Icon::Piano, Icon::Link, Icon::Metre, Icon::Volume];
/// From this wide the tabs stand in one row.
const ONE_ROW: f32 = 700.0;

type Bundled = Arc<Mutex<Option<Result<String, String>>>>;

/// The sheet's page and how far it is scrolled.
#[derive(Debug, Default)]
pub struct Sheet {
    pub tab: u8,
    pub scroll: f32,
    /// How far it can be scrolled.
    room: f32,
    bundling: Option<Bundled>,
}

impl Sheet {
    /// Lays the ground of `r` to be dragged, under what is put on it after.
    pub fn ground(&self, s: &mut State, r: Rect) {
        hit(s, r, Target::Create(Cr::Sheet(Sh::Body)));
    }

    /// Told how high what it shows is and the room it has.
    pub fn end(&mut self, high: f32, room: f32) {
        self.room = (high - room).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.room);
    }

    pub fn busy(&self) -> bool {
        self.bundling.is_some()
    }

    pub fn wheel(&mut self, dy: f32) {
        self.scroll = (self.scroll - dy).clamp(0.0, self.room);
    }
}

fn templates_dir() -> Option<PathBuf> {
    crate::create::projects_dir().map(|d| d.join("templates"))
}

impl Create {
    /// MIDI files in the projects, the exports, the music folders and downloads, newest first.
    pub(super) fn find_midis(&mut self) {
        let mut dirs: Vec<PathBuf> =
            crate::create::projects_dir().into_iter().chain([crate::prepare::mix::export::default_dir()]).collect();
        dirs.extend(crate::library::roots());
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Downloads"));
        }
        if cfg!(target_os = "android") {
            dirs.push("/storage/emulated/0/Download".into());
        }
        let (mut found, mut looked) = (Vec::new(), 0);
        let mut todo: Vec<(PathBuf, usize)> = dirs.into_iter().map(|d| (d, 0)).collect();
        while let Some((dir, depth)) = todo.pop() {
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                looked += 1;
                if looked > MIDI_LOOK {
                    break;
                }
                let path = e.path();
                if e.file_type().is_ok_and(|k| k.is_dir()) {
                    let hidden = e.file_name().to_string_lossy().starts_with('.');
                    if depth < MIDI_DEPTH && !hidden {
                        todo.push((path, depth + 1));
                    }
                } else if crate::create::browse::what(&path) == Some(crate::create::browse::What::Midi) {
                    let at = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                    found.push((at, path));
                }
            }
        }
        found.sort_by_key(|k| std::cmp::Reverse(k.0));
        let mut seen = std::collections::HashSet::new();
        self.midis = found.into_iter().map(|k| k.1).filter(|p| seen.insert(p.clone())).collect();
    }

    /// Opens the sheet at `tab`, or shuts it when it is open there.
    pub(super) fn open_sheet(&mut self, tab: Option<u8>) {
        self.bars.more = false;
        let tab = tab.unwrap_or(self.sheet.tab);
        self.files = !self.files || self.sheet.tab != tab;
        if !self.files {
            return;
        }
        self.bars.files_at = Some(crate::clock::now());
        self.show_tab(tab);
    }

    fn show_tab(&mut self, tab: u8) {
        (self.sheet.tab, self.sheet.scroll) = (tab, 0.0);
        match tab {
            PROJECT | PARTS | UNDO | BACKUPS => {
                self.open_files();
                if tab == PROJECT {
                    self.find_midis();
                }
            }
            DEVICES | SYNC => self.find_gear(),
            AUDIO => self.find_cards(),
            _ => {}
        }
    }

    /// Adds a kept project's channels, strips and patterns to this one, its song after this one's end.
    pub(super) fn add_project(&mut self, s: &mut State, path: &Path) {
        let read = if crate::create::import::reads(path) {
            crate::create::import::open(path).map(|r| r.project)
        } else {
            Project::load(path).map_err(|e| e.to_string())
        };
        let from = match read {
            Ok(p) => p,
            Err(e) => return say(s, format!("Could not open {}: {e}", stem(path))),
        };
        self.edit();
        let first = self.project.patterns.len();
        crate::create::join::add(&mut self.project, from);
        self.pattern = first.min(self.project.patterns.len() - 1);
        self.files = false;
        self.section = RACK;
        self.clamp();
        say(s, format!("{} is added, its song after this one", stem(path)));
    }

    pub(super) fn sheet_press(&mut self, s: &mut State, t: Sh) {
        match t {
            Sh::Tab(n) => self.show_tab(n),
            Sh::Body => self.grab = Some(Grab::Level(self.sheet.scroll)),
            Sh::Close => self.files = false,
            Sh::Version => self.save_version(s),
            Sh::Template => {
                let Some(d) = templates_dir() else { return };
                match self.project.save(&d.join(format!("{}.json", file_name(&self.project.name)))) {
                    Ok(()) => say(s, format!("New projects can start from {}", self.project.name)),
                    Err(e) => say(s, format!("Could not keep it: {e}")),
                }
                self.find_files();
            }
            Sh::Bundle => self.bundle(s),
            Sh::MidiSong => self.midi_out(s, What::Song),
            Sh::MidiPattern => self.midi_out(s, What::Pattern(self.pattern)),
            Sh::Add(i) => {
                if let Some(p) = self.recent(i) {
                    self.add_project(s, &p);
                }
            }
            Sh::AsSong(i) => {
                let Some(path) = self.midis.get(i).cloned() else { return };
                match std::fs::read(&path).ok().and_then(|b| crate::create::midi::song(&b, &stem(&path))) {
                    Some(p) => {
                        self.put_project(p, None);
                        (self.section, self.song) = (super::SONG, true);
                        say(s, format!("{} is a song of its own", stem(&path)));
                    }
                    None => say(s, format!("{} is not a MIDI file", path.display())),
                }
            }
        }
    }

    /// Writes the project and its sounds into one file beside the exports, off this thread.
    fn bundle(&mut self, s: &mut State) {
        if self.sheet.bundling.is_some() {
            return;
        }
        let dir = crate::prepare::mix::export::default_dir();
        let (p, put): (Project, Bundled) = (self.project.clone(), Arc::default());
        let to = put.clone();
        let made = std::thread::Builder::new().name("create-bundle".into()).spawn(move || {
            let pack = || {
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let path = crate::create::render::free(&dir, &file_name(&p.name), "zip");
                let (n, gone) = bundle::pack(&p, &path)?;
                Ok(match gone.len() {
                    0 => format!("Kept with its {n} sounds in {}", path.display()),
                    g => format!("Kept in {}, but {g} of its sounds are gone", path.display()),
                })
            };
            let got = pack();
            if let Ok(mut g) = to.lock() {
                *g = Some(got);
            }
        });
        match made {
            Ok(_) => self.sheet.bundling = Some(put),
            Err(e) => say(s, e.to_string()),
        }
    }

    pub(super) fn sheet_tick(&mut self, s: &mut State) {
        let Some(got) = self.sheet.bundling.as_ref().and_then(|b| b.lock().ok()?.take()) else { return };
        self.sheet.bundling = None;
        say(s, got.unwrap_or_else(|e| format!("It could not be kept: {e}")));
    }

    /// The sheet over the section: its pages in tabs, the page under them.
    pub(super) fn draw_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let x = Rect::new(r.x + r.w - kit::TOUCH - kit::S1, r.y + kit::S1, kit::TOUCH, kit::TOUCH);
        // Too narrow for them all, the tabs stand in two rows.
        let rows = if r.w >= ONE_ROW { 1 } else { 2 };
        let per = TABS.len().div_ceil(rows);
        let high = kit::TOUCH - 4.0;
        for k in 0..rows {
            let w = if k == 0 { x.x - r.x - kit::S3 } else { r.w - 2.0 * kit::S2 }.min(800.0);
            let bar = Rect::new(r.x + kit::S2, r.y + kit::S1 + k as f32 * (high + kit::S1), w, high);
            let on = usize::from(self.sheet.tab).checked_sub(k * per).filter(|n| *n < per).unwrap_or(usize::MAX);
            let tab = |n: usize| Target::Create(Cr::Sheet(Sh::Tab((k * per + n) as u8)));
            let items = TABS[k * per..((k + 1) * per).min(TABS.len())]
                .iter()
                .zip(&MARKS[k * per..])
                .map(|(l, m)| (Some(*m), *l));
            kit::marked_tabs(p, s, bar, items, (on, on as f32), tab);
        }
        kit::button(p, s, x, "Close", kit::Look::Quiet, Target::Create(Cr::Sheet(Sh::Close)));
        let top = rows as f32 * (high + kit::S1) + kit::S2;
        p.rect(r.x, r.y + top - 1.0, r.w, 1.0, 0.0, kit::LINE_SOFT);
        let page = Rect::new(r.x, r.y + top, r.w, r.h - top);
        self.lay_files();
        let inner = Rect::new(page.x + kit::S2, page.y + kit::S1, page.w - 2.0 * kit::S2, page.h - kit::S1);
        match self.sheet.tab {
            PROJECT => self.project_page(p, s, page),
            PARTS => self.parts_page(p, s, inner),
            UNDO => self.undo_page(p, s, inner),
            BACKUPS => self.backups_page(p, s, inner),
            EXPORT => self.export_sheet(p, s, page),
            DEVICES => self.gear_page(p, s, page),
            TIED => self.tied_page(p, s, page),
            AUDIO => self.audio_page(p, s, page),
            _ => self.sync_page(p, s, page),
        }
    }

    /// What can be done with the project, over new ones to start, those kept and MIDI files to read in.
    fn project_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = |x: Sh| Target::Create(Cr::Sheet(x));
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let packing = if self.sheet.bundling.is_some() { "Packing..." } else { "Save with its sounds" };
        let actions = [
            ("Save", false, Target::Create(Cr::Save)),
            ("Save as a new version", false, t(Sh::Version)),
            (packing, self.sheet.bundling.is_some(), t(Sh::Bundle)),
            ("Keep as a template", false, t(Sh::Template)),
            ("Song to MIDI", false, t(Sh::MidiSong)),
            ("Pattern to MIDI", false, t(Sh::MidiPattern)),
        ];
        let top = Rect::new(r.x + kit::S3, r.y + kit::S2, r.w - 2.0 * kit::S3, r.h);
        let end = kit::choices(p, s, (top, r), &self.project.name, h, actions);
        let r = Rect::new(r.x + kit::S2, end - kit::S2, r.w - 2.0 * kit::S2, r.y + r.h - end + kit::S2);
        self.open_page(p, s, r);
        if self.sheet.bundling.is_some() {
            p.rect(r.x, r.y + r.h - 2.0, r.w, 2.0, 0.0, SUGAR);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(s: &mut State, (w, h, scale): (u32, u32, f32), to: &str) {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
        p.begin(scale);
        crate::sugar::paint(&mut p, s, w as f32 / scale, h as f32 / scale);
        let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
        gpu.render(&mut p, 0);
        gpu.read(|px| {
            let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
            for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                for c in row[..px.width as usize * 4].chunks(4) {
                    out.extend_from_slice(&[c[2], c[1], c[0]]);
                }
            }
            std::fs::write(to, out).unwrap();
        });
    }

    /// The sheet's pages and the browser as pictures, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn sheet_shots() {
        use super::super::{BROWSE, RACK, browser};
        use crate::state::View;
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in
            [("phone", 2316u32, 1080u32, 2.6f32), ("tall", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
        {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.midis = ["Chords in A", "Bassline"].map(|n| format!("/Downloads/{n}.mid").into()).to_vec();
            s.create.links().arm(&crate::create::links::Tie::Do("play".into()));
            s.create.cards.outs = vec![("Built-in speakers".into(), 2), ("Scarlett 18i8".into(), 8)];
            s.outs[0].device = "Scarlett 18i8".into();
            s.create.rec.offer(&["Built-in microphone", "Scarlett 18i8"]);
            s.create.links().message("", &[0xb0, 41, 127], |_| None);
            let volume = djsugar_studio::param::ParamId::new(0, djsugar_studio::param::Slot::Strip, 0);
            s.create.links().arm(&crate::create::links::Tie::Knob(volume));
            s.create.links().message("", &[0xb0, 74, 1], |_| None);
            s.with_create(|c, s| c.midi_press(s, super::super::midi_panel::Md::AddSynth));
            for (name, tab) in [
                ("project", PROJECT),
                ("export", EXPORT),
                ("gear", DEVICES),
                ("tied", TIED),
                ("sync", SYNC),
                ("audio", AUDIO),
            ] {
                (s.create.files, s.create.sheet.tab, s.create.section) = (true, tab, RACK);
                picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-sheet-{name}.ppm"));
            }
            s.create.sheet.tab = EXPORT;
            s.create.out.made = vec!["/Music/New beat.ogg".into()];
            picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-sheet-exported.ppm"));
            s.create.sheet.tab = DEVICES;
            s.with_create(|c, s| {
                use super::super::midi_device::Zn;
                use super::super::midi_panel::Md;
                c.show_device(Some("Keystation 61 MK3".into()));
                for z in [Zn::Add(false), Zn::Add(false), Zn::To(0, -1), Zn::Shift(0, -12)] {
                    c.midi_press(s, Md::Zone(z));
                }
                c.midi_press(s, Md::Template(4));
                c.key_shown("Keystation 61 MK3", [0x90, 64, 90]);
            });
            picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-sheet-device.ppm"));
            s.create.show_device(None);
            s.create.sheet.tab = TIED;
            s.with_create(|c, s| {
                use super::super::midi_panel::Md;
                use super::super::midi_tied::Td;
                [Td::Pick(1), Td::Bend(2), Td::End(true, -20)].into_iter().for_each(|x| c.midi_press(s, Md::Tie(x)));
            });
            picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-sheet-tie.ppm"));
            (s.create.files, s.create.learning, s.create.section) = (false, true, super::super::MIXER);
            picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-learning.ppm"));
            (s.create.learning, s.create.section) = (false, super::super::SOUND);
            super::super::tests::paint_at(&mut s, w as f32 / scale, h as f32 / scale);
            s.create.channel = s.create.project.channels.len() - 1;
            picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-hardware.ppm"));
            for (name, tab) in [("sounds", browser::SOUNDS), ("files", browser::FILES)] {
                (s.create.section, s.create.browse) = (BROWSE, tab);
                super::super::tests::paint_at(&mut s, w as f32 / scale, h as f32 / scale);
                s.with_create(|c, s| c.browse_tap(s, if tab == browser::SOUNDS { 6 } else { 20 }));
                s.toast = None;
                picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-browser-{name}.ppm"));
            }
        }
    }
}
