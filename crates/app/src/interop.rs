//! File › Import and File › Export: a dialog lists the DJ libraries found on this device; the DJ picks one (or a
//! file) and what to bring in, or the apps to write to. The work runs on a thread with progress, then a summary.
//! Sync to Other Apps writes again to the apps last exported to, with no dialog.

use std::path::PathBuf;

use sugar_interop::{Format, Library, Want, Written};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::library::Source;
use crate::state::{State, Target};
use crate::store::Saved;
use crate::sugar::{button, fade, hit};
use crate::theme;

/// A tap in the dialog.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tap {
    /// Opens it, to export (true) or import.
    Open(bool),
    /// The nth library listed.
    Row(u8),
    /// The list, between its rows, for scrolling it.
    List,
    /// What to bring in, by its place in [`PARTS`].
    Part(u8),
    /// A library file picked by hand.
    File,
    Go,
    Close,
    /// Exports again to where the last export went.
    Sync,
}

/// What an import may bring in.
pub const PARTS: [&str; 4] = ["Playlists", "Cues & loops", "Grids & keys", "Ratings & colours"];

/// A library listed: its app, where it is, and what was counted in it (or why it could not be read).
pub struct Place {
    pub format: Format,
    pub path: PathBuf,
    pub count: Option<Result<String, String>>,
}

pub struct Dialog {
    pub export: bool,
    pub places: Vec<Place>,
    /// The rows picked: one to import from, any to export to.
    pub picked: Vec<usize>,
    pub parts: [bool; 4],
    pub busy: bool,
    /// What the last run did.
    pub said: Option<String>,
    /// How far the list is scrolled, and the most it can be.
    pub scroll: f32,
    pub scroll_max: f32,
}

/// What the thread sends back.
pub enum Reply {
    /// The nth listed library was counted.
    Counted(usize, Result<String, String>),
    /// A file picked by hand, or none when the chooser was closed.
    Chosen(Option<PathBuf>),
    /// A library read, with its tracks' sample rates (none for a file that cannot be opened).
    Read(Format, Library, Vec<Option<u32>>),
    Wrote(Vec<Result<(Format, Written), String>>),
    Failed(String),
}

fn count(lib: &Library) -> String {
    let n = |v: usize, one: &str| format!("{v} {one}{}", if v == 1 { "" } else { "s" });
    format!("{} · {} · {}", n(lib.tracks.len(), "track"), n(lib.lists.len(), "list"), n(lib.marks(), "cue"))
}

/// Where apps that are handed a file get it: a folder in the music, so the DJ finds it from the app.
fn export_dir() -> Option<PathBuf> {
    crate::library::roots().into_iter().next().map(|m| m.join("DJ Sugar Export"))
}

/// Where an export to `format` goes, none when the app's library is not on this device.
fn destination(format: Format, found: &[(Format, PathBuf)]) -> Option<PathBuf> {
    if !format.in_place() {
        return export_dir().map(|d| d.join(format.file_name()));
    }
    found.iter().find(|f| f.0 == format).map(|f| f.1.clone()).or_else(|| sugar_interop::places::default_for(format))
}

/// The apps last exported to, kept for Sync.
fn synced() -> Vec<Format> {
    let text =
        crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("exports.txt")).ok()).unwrap_or_default();
    text.lines().filter_map(Format::from_word).collect()
}

fn keep_synced(formats: &[Format]) {
    if let Some(d) = crate::store::dir() {
        let text: String = formats.iter().map(|f| format!("{}\n", f.word())).collect();
        let _ = std::fs::write(d.join("exports.txt"), text);
    }
}

/// Whether there is an export to repeat.
pub fn can_sync() -> bool {
    !synced().is_empty()
}

impl State {
    pub fn interop_tap(&mut self, tap: Tap) {
        match tap {
            Tap::Open(export) => self.interop_open(export),
            Tap::Sync => {
                self.app_menu = false;
                let found = sugar_interop::places::found();
                let to: Vec<(Format, PathBuf)> =
                    synced().into_iter().filter_map(|f| Some((f, destination(f, &found)?))).collect();
                self.interop_write(to);
            }
            _ => self.interop_dialog_tap(tap),
        }
    }

    fn interop_open(&mut self, export: bool) {
        self.app_menu = false;
        self.submenu = None;
        let found = sugar_interop::places::found();
        let places: Vec<Place> = if export {
            Format::ALL
                .into_iter()
                .filter_map(|f| Some(Place { format: f, path: destination(f, &found)?, count: None }))
                .collect()
        } else {
            found.into_iter().map(|(format, path)| Place { format, path, count: None }).collect()
        };
        let last = synced();
        let picked = if export {
            (0..places.len()).filter(|&i| last.contains(&places[i].format)).collect()
        } else {
            (!places.is_empty()).then_some(0).into_iter().collect()
        };
        if !export {
            let tx = self.interop_sender();
            let read: Vec<(Format, PathBuf)> = places.iter().map(|p| (p.format, p.path.clone())).collect();
            std::thread::spawn(move || {
                for (i, (f, path)) in read.into_iter().enumerate() {
                    let counted = sugar_interop::read(f, &path, Want { file_tags: false }).map(|l| count(&l));
                    if !tx(Reply::Counted(i, counted)) {
                        return;
                    }
                }
            });
        }
        self.interop = Some(Dialog {
            export,
            places,
            picked,
            parts: [true; 4],
            busy: false,
            said: None,
            scroll: 0.0,
            scroll_max: 0.0,
        });
    }

    fn interop_dialog_tap(&mut self, tap: Tap) {
        let Some(d) = &mut self.interop else { return };
        if d.busy && tap != Tap::Close {
            return;
        }
        match tap {
            Tap::Close => self.interop = None,
            Tap::Row(n) => {
                let n = usize::from(n);
                if d.export {
                    match d.picked.iter().position(|&p| p == n) {
                        Some(i) => {
                            d.picked.remove(i);
                        }
                        None => d.picked.push(n),
                    }
                } else {
                    d.picked = vec![n];
                }
            }
            Tap::Part(n) => d.parts[usize::from(n)] ^= true,
            Tap::File => {
                d.busy = true;
                let (tx, into) = (self.interop_sender(), crate::store::dir().unwrap_or_default().join("import"));
                std::thread::spawn(move || {
                    let chosen = crate::choose::open(&into, crate::choose::Kind::Library);
                    tx(chosen.map_or_else(Reply::Failed, Reply::Chosen));
                });
            }
            Tap::Go if d.export => {
                let to = d.picked.iter().map(|&i| (d.places[i].format, d.places[i].path.clone())).collect();
                self.interop_write(to);
            }
            Tap::Go => {
                let Some(place) = d.picked.first().map(|&i| &d.places[i]) else { return };
                let (format, path, tags) = (place.format, place.path.clone(), d.parts[1] || d.parts[2]);
                d.busy = true;
                d.said = Some(format!("Reading {}…", format.title()));
                let tx = self.interop_sender();
                std::thread::spawn(move || {
                    let reply = match sugar_interop::read(format, &path, Want { file_tags: tags }) {
                        Ok(lib) => {
                            let rates = lib.tracks.iter().map(|t| sugar_decode::rate(&t.path)).collect();
                            Reply::Read(format, lib, rates)
                        }
                        Err(why) => Reply::Failed(why),
                    };
                    tx(reply);
                });
            }
            Tap::Open(_) | Tap::Sync | Tap::List => {}
        }
    }

    pub(crate) fn interop_scroll(&mut self, dy: f32) {
        if let Some(d) = &mut self.interop {
            d.scroll = (d.scroll + dy).clamp(0.0, d.scroll_max);
        }
    }

    /// Writes the library to each of `to`, on a thread.
    fn interop_write(&mut self, to: Vec<(Format, PathBuf)>) {
        if to.is_empty() {
            return;
        }
        keep_synced(&to.iter().map(|t| t.0).collect::<Vec<_>>());
        if let Some(d) = &mut self.interop {
            d.busy = true;
            d.said = Some("Writing…".into());
        } else {
            self.status = Some("Syncing to other apps…".into());
        }
        let tracks = self.interop_tracks();
        let lists = self.playlists.clone();
        let tx = self.interop_sender();
        std::thread::spawn(move || {
            let lib = library_of(tracks, &lists);
            let done = to.into_iter().map(|(f, path)| sugar_interop::write(f, &lib, &path).map(|w| (f, w))).collect();
            tx(Reply::Wrote(done));
        });
    }

    /// The collection's files, with what was measured and kept of each.
    fn interop_tracks(&self) -> Vec<Ours> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let Source::File(path) = &e.source else { return None };
                Some(Ours {
                    path: path.to_path_buf(),
                    title: e.title.to_string(),
                    artist: e.artist.to_string(),
                    meta: self.meta.get(i).copied().flatten(),
                    saved: self.store.get(&path.to_string_lossy()),
                })
            })
            .collect()
    }

    /// A reply from the thread.
    pub(crate) fn interop_reply(&mut self, reply: Reply) {
        if let Reply::Wrote(done) = &reply
            && self.interop.is_none()
        {
            self.status = Some(summary(done));
            return;
        }
        let Some(d) = &mut self.interop else { return };
        match reply {
            Reply::Counted(i, c) => {
                if let Some(p) = d.places.get_mut(i) {
                    p.count = Some(c);
                }
            }
            Reply::Chosen(None) => d.busy = false,
            Reply::Chosen(Some(path)) => {
                d.busy = false;
                match Format::of(&path) {
                    Some(format) => {
                        let counted = sugar_interop::read(format, &path, Want { file_tags: false }).map(|l| count(&l));
                        d.places.push(Place { format, path, count: Some(counted) });
                        d.picked = vec![d.places.len() - 1];
                    }
                    None => d.said = Some("That is not a library DJ Sugar can read".into()),
                }
            }
            Reply::Failed(why) => {
                d.busy = false;
                d.said = Some(why);
            }
            Reply::Wrote(done) => {
                d.busy = false;
                d.said = Some(summary(&done));
            }
            Reply::Read(format, lib, rates) => {
                let parts = d.parts;
                let said = self.take_in(format, &lib, &rates, parts);
                if let Some(d) = &mut self.interop {
                    d.busy = false;
                    d.said = Some(said);
                }
            }
        }
    }

    /// Brings a library read into ours: what `parts` asks for of each track ours has too, and its playlists.
    fn take_in(&mut self, format: Format, lib: &Library, rates: &[Option<u32>], parts: [bool; 4]) -> String {
        let [lists, cues, grids, looks] = parts;
        let mut kept = Vec::new();
        let mut changed = 0;
        for (t, rate) in lib.tracks.iter().zip(rates) {
            let key = t.path.to_string_lossy().into_owned();
            let old = self.store.get(&key).unwrap_or_default();
            let mut s = old;
            if let Some(rate) = rate.map(f64::from) {
                if cues && t.marks.iter().any(|m| m.pad.is_some_and(|p| p < 8) || m.end.is_some()) {
                    (s.cues, s.ends) = ([None; 8], [None; 8]);
                    // Hot cues and loops on their pads, then memory loops on the pads left.
                    let on_pad = |m: &&sugar_interop::Mark| m.pad.is_some_and(|p| p < 8);
                    let loose = |m: &&sugar_interop::Mark| !on_pad(m) && m.end.is_some();
                    for m in t.marks.iter().filter(on_pad).chain(t.marks.iter().filter(loose)) {
                        let free = s.cues.iter().position(Option::is_none);
                        let Some(p) = m.pad.map(usize::from).filter(|&p| p < 8).or(free) else { continue };
                        s.cues[p] = Some((m.start * rate).round());
                        s.ends[p] = m.end.map(|e| (e * rate).round());
                        s.colours[p] = m.colour.map_or(p as u8, |c| crate::state::nearest_colour(i64::from(c)) - 1);
                    }
                }
                if let Some(g) = t.grid.filter(|_| grids && !old.locked) {
                    s.grid = Some((g.bpm, g.first * rate));
                }
            }
            if grids && let Some(k) = t.key {
                s.key = Some(sugar_analysis::Key { tonic: k.tonic, minor: k.minor });
            }
            if looks {
                s.rating = if t.rating > 0 { t.rating } else { old.rating };
                s.colour = t.colour.map_or(old.colour, |c| crate::state::nearest_colour(i64::from(c)));
            }
            if s != old {
                changed += 1;
                kept.push((key, s));
            }
        }
        for (key, s) in &kept {
            if let Some(k) = s.key {
                self.know_key(key, k);
            }
        }
        self.store.put_all(kept);
        let mut made = 0;
        if lists {
            for l in lib.lists.iter().filter(|l| !l.tracks.is_empty()) {
                let name: String = l.full_name().chars().take(crate::state::NAME_MAX).collect();
                let keys = l.tracks.iter().map(|&t| lib.tracks[t].path.to_string_lossy().into_owned()).collect();
                match self.playlists.iter_mut().find(|p| p.0 == name) {
                    Some(p) => p.1 = keys,
                    None => self.playlists.push((name, keys)),
                }
                made += 1;
            }
            crate::store::save_playlists(&self.playlists);
        }
        self.restore_decks();
        let away = lib.tracks.iter().filter(|t| !t.path.is_file()).count();
        let mut said = format!("From {}: {changed} tracks updated, {made} playlists", format.title());
        if away > 0 {
            let _ = std::fmt::Write::write_fmt(&mut said, format_args!(", {away} files not on this device"));
        }
        said
    }

    /// A sender the thread hands replies to; false once the app is gone.
    fn interop_sender(&self) -> impl Fn(Reply) -> bool + Send + 'static {
        let tx = self.job_sender();
        move |r| tx.send((crate::state::Job::Interop(r), None)).is_ok()
    }
}

/// A track of ours, as the thread needs it.
struct Ours {
    path: PathBuf,
    title: String,
    artist: String,
    meta: Option<crate::library::Meta>,
    saved: Option<Saved>,
}

/// Our collection as the other apps see it: hot cues and grids in seconds, from each file's sample rate.
fn library_of(ours: Vec<Ours>, lists: &[(String, Vec<String>)]) -> Library {
    let mut lib = Library::default();
    for o in ours {
        let rate = o
            .saved
            .filter(|s| s.grid.is_some() || s.cues.iter().any(Option::is_some))
            .and_then(|_| sugar_decode::rate(&o.path));
        let i = lib.track(o.path);
        let t = &mut lib.tracks[i];
        (t.title, t.artist) = (o.title, o.artist);
        if let Some(m) = o.meta {
            t.bpm = f64::from(m.bpm);
            t.secs = f64::from(m.secs);
            t.key = m.key.map(|k| sugar_interop::Key::new(k.tonic, k.minor));
        }
        let Some(s) = o.saved else { continue };
        if let Some(k) = s.key {
            t.key = Some(sugar_interop::Key::new(k.tonic, k.minor));
        }
        t.rating = s.rating;
        t.colour = s.colour.checked_sub(1).map(|c| crate::sugar::CUE_RGB[usize::from(c)]);
        let Some(rate) = rate.map(f64::from) else { continue };
        if let Some((bpm, first)) = s.grid {
            t.grid = Some(sugar_interop::Grid { bpm, first: first / rate });
            t.bpm = bpm;
        }
        for (p, cue) in s.cues.iter().enumerate() {
            let Some(frame) = cue else { continue };
            t.marks.push(sugar_interop::Mark {
                pad: Some(p as u8),
                start: frame / rate,
                end: s.ends[p].map(|e| e / rate),
                colour: Some(crate::sugar::CUE_RGB[usize::from(s.colours[p]) % 8]),
                ..sugar_interop::Mark::default()
            });
        }
    }
    let at: std::collections::HashMap<String, usize> =
        lib.tracks.iter().enumerate().map(|(i, t)| (t.path.to_string_lossy().into_owned(), i)).collect();
    for (name, keys) in lists {
        let tracks = keys.iter().filter_map(|k| at.get(k.as_str()).copied()).collect();
        lib.lists.push(sugar_interop::List { folders: Vec::new(), name: name.clone(), tracks });
    }
    lib
}

fn summary(done: &[Result<(Format, Written), String>]) -> String {
    let parts: Vec<String> = done
        .iter()
        .map(|d| match d {
            Ok((f, w)) if w.missing > 0 => {
                format!("{}: {} tracks, {} lists ({} it does not have yet)", f.title(), w.tracks, w.lists, w.missing)
            }
            Ok((f, w)) => format!("{}: {} tracks, {} lists", f.title(), w.tracks, w.lists),
            Err(why) => format!("Not written: {why}"),
        })
        .collect();
    if parts.is_empty() { "Nothing to write".into() } else { parts.join(" · ") }
}

const TITLE: Style = Style::new(16.0, Weight::Bold, theme::TEXT);
const NAME: Style = Style::new(13.0, Weight::Semibold, theme::TEXT);
const SMALL: Style = Style::new(11.0, Weight::Regular, theme::DIM);
const ROW: f32 = 46.0;

/// The dialog, over everything.
pub fn draw(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some(d) = &s.interop else { return };
    let (export, busy) = (d.export, d.busy);
    let rows = d.places.len() + usize::from(!export);
    let parts_h = if export { 0.0 } else { 56.0 };
    let list_h = (rows.max(1) as f32 * ROW).min(h - 260.0 - parts_h).max(ROW);
    let cw = (w - 32.0).min(560.0);
    let ch = 92.0 + list_h + parts_h + 96.0;
    p.layer();
    p.rect(0.0, 0.0, w, h, 0.0, fade(rgb(0x000000), 0xb0));
    hit(s, Rect::new(0.0, 0.0, w, h), Target::Interop(Tap::Close));
    let r = Rect::new((w - cw) * 0.5, ((h - ch) * 0.5).max(8.0), cw, ch);
    theme::card(p, r, theme::ACCENT);
    hit(s, r, Target::MenuBody);
    let (x, iw) = (r.x + 20.0, r.w - 40.0);
    let (title, sub) = if export {
        ("Export to other apps", "Your tracks' cues, grids, ratings and colours, and your playlists")
    } else {
        ("Import from another app", "Libraries found on this device")
    };
    p.text(x, r.y + 34.0, TITLE, title);
    p.text_in(x, r.y + 56.0, iw, SMALL, sub);
    let (top, bottom) = (r.y + 76.0, r.y + 76.0 + list_h);
    let max = (rows as f32 * ROW - list_h).max(0.0);
    let Some(d) = &mut s.interop else { return };
    d.scroll_max = max;
    d.scroll = d.scroll.min(max);
    let mut y = top - d.scroll;
    let mut row_hits = vec![(Rect::new(x, top, iw, list_h), Target::Interop(Tap::List))];
    // Only rows wholly inside the list are drawn, so none spills over its edge.
    let inside = |y: f32| y >= top - 0.5 && y + ROW - 6.0 <= bottom + 0.5;
    for (i, place) in d.places.iter().enumerate() {
        if !inside(y) {
            y += ROW;
            continue;
        }
        let on = d.picked.contains(&i);
        let b = Rect::new(x, y, iw, ROW - 6.0);
        p.outlined(
            b.x,
            b.y,
            b.w,
            b.h,
            8.0,
            if on { fade(theme::ACCENT, 0x22) } else { theme::CONTROL },
            1.0,
            if on { fade(theme::ACCENT, 0xc0) } else { theme::BORDER },
        );
        let dot = (b.x + 18.0, b.y + b.h * 0.5);
        if export {
            p.outlined(
                dot.0 - 7.0,
                dot.1 - 7.0,
                14.0,
                14.0,
                3.0,
                if on { theme::ACCENT } else { theme::WELL },
                1.0,
                theme::BORDER,
            );
        } else {
            p.outlined(
                dot.0 - 7.0,
                dot.1 - 7.0,
                14.0,
                14.0,
                7.0,
                theme::WELL,
                1.0,
                if on { theme::ACCENT } else { theme::BORDER },
            );
            if on {
                p.rect(dot.0 - 3.5, dot.1 - 3.5, 7.0, 7.0, 3.5, theme::ACCENT);
            }
        }
        let tx = b.x + 36.0;
        let right = match &place.count {
            None if export => String::new(),
            None => "Reading…".into(),
            Some(Ok(c)) => c.clone(),
            Some(Err(_)) => "Cannot be read".into(),
        };
        let rw = p.text_width(SMALL, &right);
        p.text(b.x + b.w - 12.0 - rw, b.y + 25.0, SMALL, &right);
        p.text_in(tx, b.y + 18.0, b.w - 60.0 - rw, NAME, place.format.title());
        p.text_in(tx, b.y + 33.0, b.w - 48.0 - rw, Style { px: 10.0, ..SMALL }, &place.path.to_string_lossy());
        row_hits.push((b, Target::Interop(Tap::Row(i as u8))));
        y += ROW;
    }
    if !export && inside(y) {
        let b = Rect::new(x, y, iw, ROW - 6.0);
        p.outlined(b.x, b.y, b.w, b.h, 8.0, theme::WELL, 1.0, theme::BORDER);
        let label =
            if d.places.is_empty() { "None found here. Choose a library file…" } else { "Choose a library file…" };
        p.text_in(b.x + 36.0, b.y + 25.0, b.w - 48.0, Style { colour: theme::TEXT, ..SMALL }, label);
        p.text(b.x + 13.0, b.y + 26.0, Style::new(16.0, Weight::Bold, theme::DIM), "+");
        row_hits.push((b, Target::Interop(Tap::File)));
    }
    if max > 0.0 {
        // Where the list is scrolled to.
        let th = (list_h * list_h / (rows as f32 * ROW)).max(24.0);
        let ty = top + (list_h - th) * d.scroll / max;
        p.rect(r.x + r.w - 12.0, ty, 4.0, th, 2.0, fade(theme::TEXT, 0x50));
    }
    let parts = d.parts;
    let said = d.said.clone();
    let can_go = !d.picked.is_empty() && !busy;
    for (b, t) in row_hits {
        hit(s, b, t);
    }
    let mut y = r.y + 76.0 + list_h + 8.0;
    if !export {
        p.text(x, y + 10.0, Style { px: 10.0, ..SMALL }, "BRING IN");
        let bw = (iw - 18.0) / 4.0;
        for (n, name) in PARTS.iter().enumerate() {
            let b = Rect::new(x + n as f32 * (bw + 6.0), y + 18.0, bw, 28.0);
            button(p, s, b, name, parts[n], theme::ACCENT, Target::Interop(Tap::Part(n as u8)));
        }
        y += parts_h;
    }
    if let Some(said) = said {
        let ink = if busy { theme::DIM } else { theme::TEXT };
        p.text_in(x, y + 18.0, iw, Style { colour: ink, ..SMALL }, &said);
    }
    let bw = ((iw - 12.0) * 0.5).min(150.0);
    let by = r.y + r.h - 54.0;
    let close = if said_done(s) { "CLOSE" } else { "CANCEL" };
    button(p, s, Rect::new(x, by, bw, 36.0), close, false, theme::ACCENT, Target::Interop(Tap::Close));
    let go = match (export, busy) {
        (_, true) => "WORKING…",
        (true, _) => "EXPORT",
        (false, _) => "IMPORT",
    };
    let gr = Rect::new(x + iw - bw, by, bw, 36.0);
    if can_go {
        button(p, s, gr, go, true, theme::ACCENT, Target::Interop(Tap::Go));
    } else {
        theme::labelled(p, gr, go, 10.5, false, false, theme::ACCENT);
    }
}

fn said_done(s: &State) -> bool {
    s.interop.as_ref().is_some_and(|d| d.said.is_some() && !d.busy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_collection_goes_out_in_seconds() {
        let saved = Saved {
            grid: Some((120.0, 22_050.0)),
            cues: [Some(44_100.0), None, None, None, None, None, None, None],
            colours: [4, 0, 0, 0, 0, 0, 0, 0],
            rating: 3,
            colour: 2,
            ..Saved::default()
        };
        let ours = vec![Ours {
            path: "/nowhere/a.wav".into(),
            title: "A".into(),
            artist: "B".into(),
            meta: None,
            saved: Some(saved),
        }];
        let lib = library_of(ours, &[("Set".into(), vec!["/nowhere/a.wav".into(), "/gone.mp3".into()])]);
        let t = &lib.tracks[0];
        // The file is not there to say its rate, so its cues and grid stay out rather than land wrong.
        assert_eq!((t.rating, t.colour, t.marks.len(), t.grid), (3, Some(crate::sugar::CUE_RGB[1]), 0, None));
        assert_eq!(lib.lists[0].tracks, vec![0]);
        assert_eq!(summary(&[]), "Nothing to write");
    }
}
