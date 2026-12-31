//! The FILE sheet over the section shown: the project (new, open, save, hand on), its export, and the gear it is
//! played from.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::{
    AUTOSAVE_NAME, BODY, Cr, Create, Grab, MIDI_DEPTH, MIDI_LOOK, RACK, ROW, SMALL, SUGAR, TEMPLATES, hit, kit, say,
    stem,
};
use crate::create::render::What;
use crate::create::{Project, bundle};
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
    /// One of the player's own templates.
    Own(usize),
}

pub const PROJECT: u8 = 0;
pub const EXPORT: u8 = 1;
pub const DEVICES: u8 = 2;
pub const TIED: u8 = 3;
pub const SYNC: u8 = 4;
const TABS: [&str; 5] = ["PROJECT", "EXPORT", "MIDI GEAR", "TIED", "SYNC"];

type Bundled = Arc<Mutex<Option<Result<String, String>>>>;

/// The sheet's page and how far it is scrolled.
#[derive(Debug, Default)]
pub struct Sheet {
    pub tab: u8,
    pub scroll: f32,
    /// How far it can be scrolled.
    room: f32,
    /// The player's own templates, as last looked for.
    own: Vec<PathBuf>,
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

/// The name after `name`: a number at its end goes up, or it is the second.
pub fn next_version(name: &str) -> String {
    let head = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match name[head.len()..].parse::<u32>() {
        Ok(n) if !head.is_empty() => format!("{head}{}", n + 1),
        _ => format!("{name} 2"),
    }
}

/// A project's name as a file's.
fn safe(name: &str) -> String {
    crate::prepare::mix::export::file_name("{name}", name, "", "")
}

impl Create {
    pub(super) fn save(&mut self, s: &mut State) {
        let Some(dir) = crate::create::projects_dir() else {
            return say(s, "There is nowhere to keep projects".into());
        };
        let path = self.path.clone().unwrap_or_else(|| dir.join(format!("{}.json", safe(&self.project.name))));
        // The file saved over is kept once as a backup beside it.
        if path.exists() {
            let _ = std::fs::copy(&path, path.with_extension("json.bak"));
        }
        match self.project.save(&path) {
            Ok(()) => {
                say(s, format!("Saved {}", self.project.name));
                self.path = Some(path);
                self.find_recent();
            }
            Err(e) => say(s, format!("Could not save: {e}")),
        }
    }

    /// The kept projects, newest first, the autosave among them.
    pub(super) fn find_recent(&mut self) {
        let newest = |d: PathBuf| -> Vec<PathBuf> {
            let mut kept: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(d)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json" || x == "zip"))
                .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
                .collect();
            kept.sort_by_key(|k| std::cmp::Reverse(k.0));
            kept.into_iter().map(|k| k.1).collect()
        };
        self.recent = crate::create::projects_dir().map(newest).unwrap_or_default();
        self.sheet.own = templates_dir().map(newest).unwrap_or_default();
    }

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
        self.files_scroll = [0.0; 3];
        match tab {
            PROJECT => {
                self.find_recent();
                self.find_midis();
            }
            DEVICES | SYNC => self.find_gear(),
            _ => {}
        }
    }

    /// Puts `p` in place of the project open, one step back away.
    fn put_project(&mut self, p: Project, path: Option<PathBuf>) {
        self.edit();
        self.project = p;
        (self.path, self.files, self.cursor) = (path, false, 0);
        self.clamp();
    }

    /// Opens a kept project; one kept with its sounds is unpacked first.
    pub(super) fn open_file(&mut self, s: &mut State, path: PathBuf) {
        if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")) {
            let Some(dir) = crate::create::projects_dir() else { return };
            return match bundle::open(&path, &dir.join("unpacked")) {
                Ok((p, file)) => {
                    say(s, format!("Opened {} with its sounds", p.name));
                    self.put_project(p, Some(file));
                }
                Err(e) => say(s, format!("{}: {e}", path.display())),
            };
        }
        match Project::load(&path) {
            Ok(p) => {
                say(s, format!("Opened {}", p.name));
                // The autosave opens as itself, to be saved under its own name.
                let own = (path.file_name() != Some(std::ffi::OsStr::new(AUTOSAVE_NAME))).then_some(path);
                self.put_project(p, own);
            }
            Err(e) => say(s, format!("Could not open {}: {e}", stem(&path))),
        }
    }

    /// Adds a kept project's channels, strips and patterns to this one, its song after this one's end.
    pub(super) fn add_project(&mut self, s: &mut State, path: &Path) {
        let from = match Project::load(path) {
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
            Sh::Version => {
                self.project.name = next_version(&self.project.name);
                self.path = None;
                self.save(s);
            }
            Sh::Template => {
                let Some(d) = templates_dir() else { return };
                match self.project.save(&d.join(format!("{}.json", safe(&self.project.name)))) {
                    Ok(()) => say(s, format!("New projects can start from {}", self.project.name)),
                    Err(e) => say(s, format!("Could not keep it: {e}")),
                }
                self.find_recent();
            }
            Sh::Bundle => self.bundle(s),
            Sh::MidiSong => self.midi_out(s, What::Song),
            Sh::MidiPattern => self.midi_out(s, What::Pattern(self.pattern)),
            Sh::Add(i) => {
                if let Some(p) = self.recent.get(i).cloned() {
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
            Sh::Own(i) => {
                if let Some(p) = self.sheet.own.get(i).and_then(|p| Project::load(p).ok()) {
                    self.put_project(p, None);
                    self.section = RACK;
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
                let path = crate::create::render::free(&dir, &safe(&p.name), "zip");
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
        let bar = Rect::new(r.x + kit::S2, r.y + kit::S1, (x.x - r.x - kit::S3).min(640.0), kit::TOUCH - 4.0);
        let on = usize::from(self.sheet.tab);
        kit::tabs(p, s, bar, &TABS, (on, on as f32), |n| Target::Create(Cr::Sheet(Sh::Tab(n as u8))));
        kit::button(p, s, x, "CLOSE", kit::Look::Quiet, Target::Create(Cr::Sheet(Sh::Close)));
        let top = kit::TOUCH + kit::S2;
        p.rect(r.x, r.y + top - 1.0, r.w, 1.0, 0.0, kit::LINE_SOFT);
        let page = Rect::new(r.x, r.y + top, r.w, r.h - top);
        match self.sheet.tab {
            PROJECT => self.project_page(p, s, page),
            EXPORT => self.export_sheet(p, s, page),
            DEVICES => self.gear_page(p, s, page),
            TIED => self.tied_page(p, s, page),
            _ => self.sync_page(p, s, page),
        }
    }

    /// What can be done with the project, over new ones to start, those kept and MIDI files to read in.
    fn project_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = |x: Sh| Target::Create(Cr::Sheet(x));
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let packing = if self.sheet.bundling.is_some() { "PACKING..." } else { "SAVE WITH ITS SOUNDS" };
        let actions = [
            ("SAVE", false, Target::Create(Cr::Save)),
            ("SAVE AS A NEW VERSION", false, t(Sh::Version)),
            (packing, self.sheet.bundling.is_some(), t(Sh::Bundle)),
            ("KEEP AS A TEMPLATE", false, t(Sh::Template)),
            ("SONG TO MIDI", false, t(Sh::MidiSong)),
            ("PATTERN TO MIDI", false, t(Sh::MidiPattern)),
        ];
        let top = Rect::new(r.x + kit::S3, r.y + kit::S2, r.w - 2.0 * kit::S3, r.h);
        let end = kit::choices(p, s, (top, r), &self.project.name.to_uppercase(), h, actions);
        let r = Rect::new(r.x, end - kit::S2, r.w, r.y + r.h - end + kit::S2);
        let w = (r.w - 32.0) / 3.0;
        for (k, head) in ["NEW FROM", "KEPT PROJECTS", "MIDI FILES"].iter().enumerate() {
            let x = r.x + 8.0 + k as f32 * (w + 8.0);
            p.text(x + 4.0, r.y + 12.0, kit::CAPTION, head);
            let list = Rect::new(x, r.y + 18.0, w, r.h - 20.0);
            let own = self.sheet.own.iter().map(|p| (stem(p), String::new()));
            let names: Vec<(String, String)> = match k {
                0 => TEMPLATES.iter().map(|t| ((*t).to_owned(), String::new())).chain(own).collect(),
                1 => self.recent.iter().map(|p| (stem(p), String::new())).collect(),
                _ => self.midis.iter().map(|p| (stem(p), p.parent().map(stem).unwrap_or_default())).collect(),
            };
            if names.is_empty() {
                let why = if k == 1 { "Nothing kept yet: Save keeps a project" } else { "No .mid files found" };
                p.text_in(x + 4.0, list.y + 20.0, w - 8.0, SMALL, why);
                continue;
            }
            let room = (names.len() as f32 * ROW - list.h).max(0.0);
            self.files_scroll[k] = self.files_scroll[k].min(room);
            let first = (self.files_scroll[k] / ROW).ceil() as usize;
            for (i, (name, from)) in names.iter().enumerate().skip(first) {
                let ry = list.y + i as f32 * ROW - self.files_scroll[k];
                if ry + ROW > list.y + list.h {
                    break;
                }
                let b = Rect::new(x, ry + 2.0, w, ROW - 4.0);
                let main = match k {
                    0 if i < TEMPLATES.len() => Cr::Template(i as u8),
                    0 => Cr::Sheet(Sh::Own(i - TEMPLATES.len())),
                    1 => Cr::Recent(i),
                    _ => Cr::MidiFile(i),
                };
                let ground = if s.pressed(Target::Create(main)) { kit::INK4 } else { kit::INK3 };
                p.rect(b.x, b.y, b.w, b.h, kit::R2, ground);
                hit(s, Rect::new(b.x, ry, b.w, ROW), Target::Create(main));
                // A second way to take it in, at the row's end.
                let zip = k == 1 && self.recent[i].extension().is_some_and(|x| x == "zip");
                let other = match k {
                    1 if !zip => Some(("ADD", Sh::Add(i))),
                    2 => Some(("AS SONG", Sh::AsSong(i))),
                    _ => None,
                };
                let mut wide = b.w - 20.0;
                if let Some((label, x)) = other.filter(|_| b.w > 150.0) {
                    let bw = (p.text_width(kit::LABEL, label) + 16.0).max(kit::TOUCH);
                    let o = Rect::new(b.x + b.w - bw, ry, bw, ROW);
                    p.rect(o.x, b.y + 8.0, 1.0, b.h - 16.0, 0.0, kit::LINE);
                    kit::small(p, s, o, label, kit::Look::Quiet, t(x));
                    wide -= bw;
                }
                let y = if from.is_empty() { b.y + b.h * 0.5 + 5.0 } else { b.y + 19.0 };
                p.text_in(b.x + 10.0, y, wide, BODY, name);
                if !from.is_empty() {
                    p.text_in(b.x + 10.0, b.y + 36.0, wide, Style { colour: kit::TEXT2, ..SMALL }, from);
                }
            }
        }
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
            s.create.recent = ["Night Drive", "Beat 12", "Autosave"].map(|n| format!("/p/{n}.json").into()).to_vec();
            s.create.midis = ["Chords in A", "Bassline"].map(|n| format!("/Downloads/{n}.mid").into()).to_vec();
            s.create.links().arm(&crate::create::links::Tie::Do("play".into()));
            s.create.links().message(&[0xb0, 41, 127], |_| None);
            let volume = djsugar_studio::param::ParamId::new(0, djsugar_studio::param::Slot::Strip, 0);
            s.create.links().arm(&crate::create::links::Tie::Knob(volume));
            s.create.links().message(&[0xb0, 74, 1], |_| None);
            s.with_create(|c, s| c.midi_press(s, super::super::midi_panel::Md::AddSynth));
            for (name, tab) in
                [("project", PROJECT), ("export", EXPORT), ("gear", DEVICES), ("tied", TIED), ("sync", SYNC)]
            {
                (s.create.files, s.create.sheet.tab, s.create.section) = (true, tab, RACK);
                picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-sheet-{name}.ppm"));
            }
            s.create.files = false;
            for (name, tab) in [("sounds", browser::SOUNDS), ("files", browser::FILES)] {
                (s.create.section, s.create.browse) = (BROWSE, tab);
                super::super::tests::paint_at(&mut s, w as f32 / scale, h as f32 / scale);
                s.with_create(|c, s| c.browse_tap(s, if tab == browser::SOUNDS { 6 } else { 20 }));
                s.toast = None;
                picture(&mut s, (w, h, scale), &format!("{dir}/{tag}-browser-{name}.ppm"));
            }
        }
    }

    #[test]
    fn versions_count_up() {
        assert_eq!(next_version("Beat"), "Beat 2");
        assert_eq!(next_version("Beat 9"), "Beat 10");
        assert_eq!(next_version("2024"), "2024 2");
    }
}
