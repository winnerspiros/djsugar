//! The SONG section's lists: tools, snaps, what is placed, and what can be done to a clip, a track, a marker or
//! the song's time. A list opens where it was asked for, in as many columns as its rows need, and is dragged along
//! when it still does not fit.

use super::playlist::{Ar, Ct, Hold, Kn, List, Lk, Mk, ROWS, SNAPS_OF_SONG, Sg, TOOLS_OF_SONG, Tm, Tr, Typed};
use super::playlist_auto::{Au, EASES, RATES, SHAPES};
use super::playlist_perf::{MOTIONS, SYNC};
use super::*;
use crate::create::look;
use crate::create::{Point, SONG_PITCH, level_at};

/// The lists that open over the song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Menu {
    Tool,
    Snap,
    Place,
    Patterns,
    Clip,
    Colour,
    Fade,
    Take,
    Track(u16),
    TrackStrip(u16),
    TrackColour(u16),
    TrackSize(u16),
    Marker(u16),
    /// A point of the tempo lane.
    Tempo(u16),
    Time,
    Look,
    Arrangement,
    Build,
    Shape,
    Rate,
    Ease,
    /// What a knob belongs to, then its knobs: for the open automation clip to ride (true), or the next one placed.
    Knobs(bool),
    KnobsOf(u16, bool, bool),
    Launch,
    /// The lists of playlist_more.
    More(playlist_more::Page),
}

/// A line of an open list: its words, lit when it is the one picked, a colour before it, what it does.
#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    pub on: bool,
    pub tint: u32,
    pub act: Cr,
}

const WORDS: [&str; 9] = ["Own colour", "Red", "Orange", "Yellow", "Green", "Teal", "Blue", "Purple", "Pink"];
/// A row's height for a pointer, and the least and most width of a column.
const SLIM: f32 = 32.0;
const NARROW: f32 = 148.0;
const BROAD: f32 = 260.0;

pub(super) fn row(label: impl Into<String>, on: bool, act: Sg) -> Row {
    Row { label: label.into(), on, tint: 0, act: Cr::Song(act) }
}

pub(super) fn more(label: impl Into<String>, menu: Menu) -> Row {
    let mut label = label.into();
    label.push_str(" >");
    row(label, false, Sg::Menu(menu))
}

fn plain(label: &str, act: Cr) -> Row {
    Row { label: label.into(), on: false, tint: 0, act }
}

impl Create {
    pub(super) fn open_menu(&mut self, menu: Menu, at: (f32, f32)) {
        let fresh = self.list.menu.is_none();
        (self.list.menu, self.list.menu_at, self.list.menu_scroll) = (Some(menu), at, 0.0);
        if fresh {
            self.list.menu_since = Some(crate::clock::now());
        }
    }

    pub(super) fn shut_menu(&mut self) {
        self.list.menu = None;
        self.list.rows.clear();
    }

    /// The menu a button opens, under the button; pressed again it shuts.
    pub(super) fn list_press(&mut self, s: &State, menu: Menu) {
        if self.list.menu == Some(menu) {
            return self.shut_menu();
        }
        let under = s.rect_of(Target::Create(Cr::Song(Sg::Menu(menu)))).map(|r| (r.x, r.y + r.h + 2.0));
        let at = if self.list.menu.is_some() { self.list.menu_at } else { under.unwrap_or(self.tap) };
        self.open_menu(menu, at);
    }

    /// Does row `n` of the open list; one that opens another list leaves it open.
    pub(super) fn menu_pick(&mut self, s: &mut State, n: usize) {
        let Some(act) = self.list.rows.get(n).map(|r| r.act) else { return };
        self.finder_picked(n);
        if let Cr::Song(Sg::Menu(m)) = act {
            return self.open_menu(m, self.list.menu_at);
        }
        // A number is typed where it stands, so its list stays.
        if !matches!(act, Cr::Song(Sg::Type(_))) {
            self.shut_menu();
        }
        self.press(s, act);
    }

    pub(super) fn rows_of(&self, s: &State, menu: Menu) -> Vec<Row> {
        let p = &self.project;
        let list: &List = &self.list;
        match menu {
            Menu::Tool => TOOLS_OF_SONG
                .iter()
                .map(|(l, t, k)| row(format!("{l}  ({})", k.to_ascii_uppercase()), list.tool == *t, Sg::Tool(*t)))
                .collect(),
            Menu::Snap => {
                SNAPS_OF_SONG.iter().enumerate().map(|(i, (l, _))| row(*l, list.snap == i, Sg::Snap(i as u8))).collect()
            }
            Menu::Place => {
                let mut v = vec![
                    more(format!("Pattern: {}", p.patterns[self.pattern].name), Menu::Patterns),
                    row(
                        self.picked
                            .as_ref()
                            .map_or("Audio: pick a sound in Browse".into(), |x| format!("Audio: {}", x.0)),
                        self.place == 1,
                        Sg::Audio,
                    ),
                    more(format!("Automation: {}", self.knob_name(self.target())), Menu::Knobs(false)),
                ];
                v[0].on = self.place == 0;
                v[2].on = self.place == 2;
                let devices = s.lights.sfx.engine.devices();
                v.extend(devices.iter().enumerate().take(64).map(|(i, d)| {
                    row(format!("FX cue: {}", d.name), self.place == 3 && self.cue == i, Sg::Cue(i as u8))
                }));
                if !self.list.copied.is_empty() {
                    v.push(row("Paste", false, Sg::Clip(Ct::Paste)));
                }
                v
            }
            Menu::Patterns => p
                .patterns
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    let mut r = row(&*x.name, i == self.pattern && self.place == 0, Sg::Pattern(i as u16));
                    r.tint = tint(x.colour);
                    r
                })
                .collect(),
            Menu::Clip => self.clip_rows(),
            Menu::More(page) => self.more_rows(s, page),
            Menu::Colour => {
                let now = self.clip.and_then(|i| p.clips.get(i)).map_or(0, |c| c.colour);
                colours(now, |n| Sg::Clip(Ct::Colour(n)))
            }
            Menu::Fade => {
                let now = self.clip.and_then(|i| p.clips.get(i)).map_or(0, |c| c.curve);
                let names = ["Straight fades", "Slow fades", "Fast fades", "S fades"];
                (0..CURVES.len() as u8)
                    .map(|n| row(names[usize::from(n) % names.len()], n == now, Sg::Clip(Ct::Curve(n))))
                    .collect()
            }
            Menu::Take => {
                let c = self.clip.and_then(|i| p.clips.get(i));
                let now = c.and_then(Clip::take_of).map_or(0, |t| t.0);
                let takes = c.map_or(&[][..], |c| &c.takes);
                takes
                    .iter()
                    .enumerate()
                    .map(|(i, t)| row(format!("{}  {}", i + 1, stem(t)), i + 1 == now, Sg::Clip(Ct::Take(i as u8))))
                    .collect()
            }
            Menu::Track(n) => {
                let t = p.track(usize::from(n));
                let strip = p.strips.get(t.strip).map_or("Master", |x| x.name.as_str());
                let mut v = vec![
                    row("Rename", false, Sg::Track(n, Tr::Rename)),
                    row("Mute", t.mute, Sg::Track(n, Tr::Mute)),
                    row("Solo", t.solo, Sg::Track(n, Tr::Solo)),
                    more(format!("Audio to: {strip}"), Menu::TrackStrip(n)),
                    more("Colour", Menu::TrackColour(n)),
                    more(format!("Height: {}%", t.size), Menu::TrackSize(n)),
                    row("Choose its clips", false, Sg::Track(n, Tr::Choose)),
                    row("Lock its clips", t.fixed, Sg::Track(n, Tr::Lock)),
                    row("Keep to what it holds", t.content, Sg::Track(n, Tr::Content)),
                    row("Insert a track", false, Sg::Track(n, Tr::Insert)),
                    row("Copy the track", false, Sg::Track(n, Tr::Clone)),
                    row("Move up", false, Sg::Track(n, Tr::Up)),
                    row("Move down", false, Sg::Track(n, Tr::Down)),
                    row("Delete the track", false, Sg::Track(n, Tr::Remove)),
                ];
                if n > 0 {
                    v.push(row("In the group above", t.under, Sg::Track(n, Tr::Under)));
                }
                if !t.under && p.track(usize::from(n) + 1).under {
                    v.push(row("Fold its group", t.folded, Sg::Track(n, Tr::Fold)));
                }
                v
            }
            Menu::TrackSize(n) => {
                let now = p.track(usize::from(n)).size;
                let sizes = [
                    (50, "Half"),
                    (75, "Three quarters"),
                    (100, "As the others"),
                    (150, "Half again"),
                    (200, "Twice"),
                    (250, "The tallest"),
                ];
                sizes.iter().map(|&(z, l)| row(l, z == now, Sg::Track(n, Tr::Size(z)))).collect()
            }
            Menu::TrackStrip(n) => {
                let now = p.track(usize::from(n)).strip;
                p.strips
                    .iter()
                    .enumerate()
                    .map(|(i, x)| row(&*x.name, i == now, Sg::Track(n, Tr::Strip(i as u8))))
                    .collect()
            }
            Menu::TrackColour(n) => colours(p.track(usize::from(n)).colour, |c| Sg::Track(n, Tr::Colour(c))),
            Menu::Marker(n) => {
                let mut v = vec![
                    row("Play from here", false, Sg::Marker(n, Mk::Go)),
                    row("Rename", false, Sg::Marker(n, Mk::Rename)),
                ];
                // A marker that only names a chord stands inside a section: it has none of its own to act on.
                if p.markers.get(usize::from(n)).is_none_or(|m| arrange::starts_section(&m.name)) {
                    v.extend([
                        row("Loop the section", false, Sg::Marker(n, Mk::Loop)),
                        row("Double the section", false, Sg::Marker(n, Mk::Double)),
                        row("Mute its clips", false, Sg::Marker(n, Mk::Mute)),
                        row("Tempo change here", false, Sg::Marker(n, Mk::Tempo)),
                        row("Metre change here", false, Sg::Marker(n, Mk::Metre)),
                        row("Move it earlier", false, Sg::Marker(n, Mk::Earlier)),
                        row("Move it later", false, Sg::Marker(n, Mk::Later)),
                        row("Delete the section", false, Sg::Marker(n, Mk::Cut)),
                    ]);
                }
                v.push(row("Delete the marker", false, Sg::Marker(n, Mk::Remove)));
                v
            }
            Menu::Tempo(i) => {
                let Some(value) = self.song_value(Typed::Tempo(i)) else { return Vec::new() };
                let mut v = vec![row(
                    format!("Tempo: {}", self.named(Named::Song(Typed::Tempo(i)), &value)),
                    false,
                    Sg::Type(Typed::Tempo(i)),
                )];
                // The song's first step has nothing before it to come from.
                if p.tempo[usize::from(i)].0 > 0 {
                    v.push(row("Change at once, no glide", false, Sg::Jump(i)));
                }
                v.push(row("Delete the point", false, Sg::Untempo(i)));
                v
            }
            Menu::Time => {
                let mut v =
                    vec![plain("Marker at the cursor", Cr::Mark), plain("Metre change at the cursor", Cr::Metre)];
                let what = if p.looped.is_some() { "the loop region" } else { "a bar at the cursor" };
                v.extend([
                    row(format!("Insert {what}"), false, Sg::Time(Tm::Insert)),
                    row(format!("Delete {what}"), false, Sg::Time(Tm::Delete)),
                    row(format!("Double {what}"), false, Sg::Time(Tm::Double)),
                    more("Choose clips", Menu::More(playlist_more::Page::Choose)),
                    row("Cut every clip at the cursor", false, Sg::Clip(Ct::SplitHere)),
                ]);
                v
            }
            Menu::Look => {
                let mut v = vec![
                    row("Whole song  (Z)", false, Sg::Look(Lk::Fit)),
                    row("Chosen clips", false, Sg::Look(Lk::Chosen)),
                    row("Closer", false, Sg::Look(Lk::In)),
                    row("Further", false, Sg::Look(Lk::Out)),
                ];
                v.extend(
                    ROWS.iter()
                        .enumerate()
                        .map(|(i, (l, h))| row(*l, (list.row - h).abs() < 1.0, Sg::Look(Lk::Row(i as u8)))),
                );
                v.push(row("Clip knobs", self.clip_knobs_shown(), Sg::Look(Lk::Knobs)));
                v.push(row("Fit audio to the tempo and key as it lands", list.matching, Sg::Look(Lk::Match)));
                v.push(row("Crossfade audio dropped over audio", list.crossfade, Sg::Look(Lk::Crossfade)));
                v.push(row("Stretch from the edge", list.stretch, Sg::Clip(Ct::Stretch)));
                v
            }
            Menu::Arrangement => {
                let arrs = p.arrangements.iter().enumerate();
                let mut v: Vec<Row> =
                    arrs.map(|(i, a)| row(&*a.name, i == p.arrangement, Sg::Arr(Ar::Open(i as u8)))).collect();
                v.extend([
                    plain("New arrangement", Cr::NewArrangement),
                    row("Copy this one", false, Sg::Arr(Ar::Clone)),
                    row("Rename", false, Sg::Arr(Ar::Rename)),
                ]);
                if p.arrangements.len() > 1 {
                    v.push(row("Delete this one", false, Sg::Arr(Ar::Remove)));
                }
                v
            }
            Menu::Build => {
                let mut v = vec![
                    plain("Whole song from the pattern", Cr::AutoArrange),
                    plain("Next section", Cr::NextSection),
                    more("Chords", Menu::More(playlist_more::Page::Chords)),
                    plain("Export, whole or each track or pattern", Cr::Export),
                ];
                if let Some(id) = list.touched {
                    v.push(row(format!("Automate {}", self.knob_name(id)), false, Sg::Automate));
                }
                v.push(row("Find an action  (Alt+K)", false, Sg::More(playlist_more::Mo::Find)));
                v
            }
            Menu::Shape => {
                let mut v = vec![more(format!("Every {}", RATES[list.rate].0.to_lowercase()), Menu::Rate)];
                v.extend(SHAPES.iter().enumerate().map(|(i, l)| row(*l, false, Sg::Auto(Au::Shape(i as u8)))));
                v.extend([
                    row("Upside down", false, Sg::Auto(Au::Flip)),
                    row("Backwards", false, Sg::Auto(Au::Back)),
                    row("Half as deep", false, Sg::Auto(Au::Halve)),
                    row("Deeper", false, Sg::Auto(Au::Grow)),
                ]);
                v
            }
            Menu::Rate => RATES
                .iter()
                .enumerate()
                .map(|(i, (l, _))| row(*l, i == list.rate, Sg::Auto(Au::Rate(i as u8))))
                .collect(),
            Menu::Ease => {
                let now = self.clip.and_then(|i| p.clips.get(i)).and_then(|c| match &c.kind {
                    Kind::Automation { points, .. } => points.get(list.point).map(|q| q.ease),
                    _ => None,
                });
                let mut v = Vec::new();
                if let Some(value) = self.song_value(Typed::Point) {
                    let value = self.named(Named::Song(Typed::Point), &value).into_owned();
                    v.push(row(format!("Value: {value}"), false, Sg::Type(Typed::Point)));
                }
                v.extend(EASES.iter().map(|(l, e)| row(*l, now == Some(*e), Sg::Auto(Au::Ease(*e)))));
                v.push(row("Delete the point", false, Sg::Auto(Au::Drop)));
                v
            }
            Menu::Knobs(ride) => {
                let pick = |id| if ride { Sg::Auto(Au::Ride(id)) } else { Sg::Knob(id) };
                let mut v = Vec::new();
                if let Some(id) = list.touched {
                    v.push(row(format!("Last touched: {}", self.knob_name(id)), false, pick(id)));
                }
                v.push(row(self.knob_name(SONG_PITCH), false, pick(SONG_PITCH)));
                let strips = p.strips.iter().enumerate();
                v.extend(strips.map(|(i, x)| more(format!("Mixer: {}", x.name), Menu::KnobsOf(i as u16, false, ride))));
                let ch = p.channels.iter().enumerate();
                v.extend(ch.map(|(i, x)| more(format!("Channel: {}", x.name), Menu::KnobsOf(i as u16, true, ride))));
                v
            }
            Menu::KnobsOf(n, channel, ride) => self
                .knobs_of(n, channel)
                .into_iter()
                .map(|id| row(self.knob_name(id), false, if ride { Sg::Auto(Au::Ride(id)) } else { Sg::Knob(id) }))
                .collect(),
            Menu::Launch => {
                let mut v: Vec<Row> = SYNC
                    .iter()
                    .enumerate()
                    .map(|(i, (l, _))| row(*l, list.perf.sync == i, Sg::Sync(i as u8)))
                    .collect();
                let motions = MOTIONS.iter().enumerate();
                v.extend(motions.map(|(i, (l, m))| row(*l, list.perf.motion == *m, Sg::Motion(i as u8))));
                v.push(row("Stop every track", false, Sg::StopAll));
                v.push(row("Write the take to an arrangement", false, Sg::WriteTake));
                v
            }
        }
    }

    fn clip_rows(&self) -> Vec<Row> {
        let v = self.chosen_clips();
        let clips = &self.project.clips;
        let Some(c) = self.clip.and_then(|i| clips.get(i)) else { return Vec::new() };
        let many = v.len() > 1;
        // What it opens first, then what every clip has done to it, then what only its kind has.
        let (mut out, mut own) = (Vec::new(), Vec::new());
        match &c.kind {
            Kind::Pattern(_) => out.push(row("Open its pattern", false, Sg::Clip(Ct::Open))),
            Kind::Automation { param, .. } => {
                out.push(more(format!("Rides {}", self.knob_name(*param)), Menu::Knobs(true)));
                out.push(more("Shapes", Menu::Shape));
            }
            Kind::Audio(path) => {
                if self.list.waves.lost(path) {
                    out.push(row("Find its file", false, Sg::Clip(Ct::Find)));
                }
                out.push(plain("Open in the editor", Cr::Edit(edit::Ed::Clip)));
                own.extend([
                    row("Backwards", c.reverse, Sg::Clip(Ct::Reverse)),
                    row("Fit to the tempo", c.fit, Sg::Clip(Ct::Fit)),
                ]);
                // Heard at twice or half of what it is, a tap sets it right.
                if c.fit && c.tempo > 0.0 {
                    own.push(row(
                        format!("It is {:.0} BPM, not {:.0}", c.tempo * 0.5, c.tempo),
                        false,
                        Sg::Clip(Ct::Halve),
                    ));
                    own.push(row(
                        format!("It is {:.0} BPM, not {:.0}", c.tempo * 2.0, c.tempo),
                        false,
                        Sg::Clip(Ct::Twice),
                    ));
                }
                own.extend([
                    row("Split into its stems", false, Sg::Clip(Ct::Stems)),
                    more("Fades", Menu::Fade),
                    row("Knobs back to plain", false, Sg::Clip(Ct::Plain)),
                ]);
                if c.takes.len() > 1 {
                    own.push(more("Takes", Menu::Take));
                }
            }
            Kind::Cue(_) => {}
        }
        out.extend([
            row("Duplicate  (Ctrl+B)", false, Sg::Clip(Ct::Double)),
            row("Copy  (Ctrl+C)", false, Sg::Clip(Ct::Copy)),
            row("Cut  (Ctrl+X)", false, Sg::Clip(Ct::Cut)),
        ]);
        if !self.list.copied.is_empty() {
            out.push(row("Paste at the cursor", false, Sg::Clip(Ct::Paste)));
        }
        out.extend([
            row("Rename", false, Sg::Clip(Ct::Rename)),
            row("Mute  (Shift+M)", c.mute, Sg::Clip(Ct::Mute)),
            row("Split in two", false, Sg::Clip(Ct::Split)),
            row("Split at the cursor", false, Sg::Clip(Ct::SplitHere)),
            more("Colour", Menu::Colour),
        ]);
        if self.box_cuts().is_some() {
            out.insert(0, row("Cut along the box", false, Sg::Clip(Ct::SplitBox)));
        }
        out.append(&mut own);
        if many {
            out.push(row("Group", c.group > 0, Sg::Clip(Ct::Group)));
        }
        if v.iter().any(|&i| matches!(clips[i].kind, Kind::Pattern(_))) {
            out.push(row("Make a pattern of its own", false, Sg::Clip(Ct::Unique)));
            out.push(row("Split by channel", false, Sg::Clip(Ct::Parts)));
            if many {
                out.push(row("Merge into one pattern", false, Sg::Clip(Ct::Merge)));
            }
        }
        if v.iter().any(|&i| matches!(clips[i].kind, Kind::Pattern(_) | Kind::Audio(_))) {
            out.push(row("Bounce to audio", false, Sg::Clip(Ct::Bounce)));
        }
        out.extend(self.more_clip_rows());
        out.push(plain("Loop it", Cr::Loop));
        out.push(row("Delete  (Del)", false, Sg::Clip(Ct::Delete)));
        out
    }

    /// Draws the open list over the song in `r`.
    pub(super) fn draw_menu(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(menu) = self.list.menu else { return };
        let rows = self.rows_of(s, menu);
        if rows.is_empty() {
            return self.shut_menu();
        }
        hit(s, r, Target::Create(Cr::Song(Sg::Shut)));
        let desk = roomy(r);
        let h = if desk { SLIM } else { TOUCH };
        // The key that does the same stands at a row's end, and only where there is a keyboard.
        let wide = rows.iter().map(|x| {
            let (label, key) = words(&x.label);
            let key = if desk { key } else { "" };
            let picture = if line_of(x.act).is_some() { PICTURE + kit::S3 } else { 0.0 };
            picture + p.text_width(BODY, label) + if key.is_empty() { 0.0 } else { p.text_width(SMALL, key) + kit::S4 }
        });
        let wide = wide.fold(0.0f32, f32::max) + 40.0;
        let cw = wide.clamp(NARROW, BROAD).min(r.w - 2.0 * kit::S3);
        let fit = (((r.h - 2.0 * kit::S2) / h) as usize).clamp(1, 16);
        let most = (((r.w - 2.0 * kit::S3) / cw) as usize).max(1);
        let cols = rows.len().div_ceil(fit).min(most);
        let deep = rows.len().div_ceil(cols);
        let shown = deep.min(fit);
        self.list.menu_scroll = self.list.menu_scroll.min((deep - shown) as f32 * h);
        let first = (self.list.menu_scroll / h).round() as usize;
        let (w, tall) = (cw * cols as f32 + kit::S2, shown as f32 * h + kit::S2);
        let at = self.list.menu_at;
        let x = at.0.min(r.x + r.w - w - kit::S1).max(r.x + kit::S1);
        let y = at.1.min(r.y + r.h - tall - kit::S1).max(r.y + kit::S1);
        p.layer();
        let mark = p.mark();
        kit::sheet(p, Rect::new(x, y, w, tall));
        for (i, q) in rows.iter().enumerate() {
            let (col, line) = (i / deep, i % deep);
            if line < first || line >= first + shown {
                continue;
            }
            let b = Rect::new(x + kit::S1 + col as f32 * cw, y + kit::S1 + (line - first) as f32 * h, cw, h);
            let t = Target::Create(Cr::Song(Sg::Row(i as u16)));
            if s.lit(t) {
                p.rect(b.x, b.y + 1.0, b.w, b.h - 2.0, kit::R2, kit::INK4);
            } else if q.on {
                p.rect(b.x, b.y + 1.0, b.w, b.h - 2.0, kit::R2, kit::INK3);
            }
            let mut tx = b.x + kit::S3;
            if q.on {
                p.rect(b.x + 3.0, b.y + b.h * 0.5 - 7.0, 3.0, 14.0, 1.5, SUGAR);
            }
            if q.tint != 0 {
                p.rect(tx, b.y + b.h * 0.5 - 6.0, 12.0, 12.0, 4.0, q.tint);
                tx += 20.0;
            }
            if let Some(points) = line_of(q.act) {
                let (at, w, tall) = (b.x + b.w - kit::S3 - PICTURE, PICTURE, h * 0.5);
                let y = |f: f32| b.y + h * 0.25 + (1.0 - level_at(&points, f)) * tall;
                for k in 0..DOTS {
                    let (f, z) = (k as f32 / DOTS as f32, (k + 1) as f32 / DOTS as f32);
                    p.line((at + f * w, y(f)), (at + z * w, y(z - 1e-4)), 1.5, kit::AUTO);
                }
            }
            let (label, key) = words(&q.label);
            let ink = match () {
                () if q.on => SUGAR,
                () if label.starts_with("Delete") => kit::REC,
                () => TEXT,
            };
            let ink = Style { colour: ink, ..BODY };
            if desk && !key.is_empty() {
                p.text(b.x + b.w - kit::S2 - p.text_width(SMALL, key), b.y + b.h * 0.5 + 3.8, SMALL, key);
            }
            // A list behind a row has its arrow at the end rather than typed after its name.
            let (label, more) = label.strip_suffix(" >").map_or((label, false), |l| (l, true));
            p.text_in(tx, b.y + b.h * 0.5 + 4.3, b.x + b.w - tx - if more { 22.0 } else { kit::S1 }, ink, label);
            if more {
                kit::icon(p, (b.x + b.w - 14.0, b.y + b.h * 0.5), 5.5, Icon::Right, kit::TEXT3);
            }
            hit(s, b, t);
        }
        // More rows above or below: a bar at the side as long as the share shown.
        if shown < deep {
            let (len, room) = (tall * shown as f32 / deep as f32, (deep - shown) as f32);
            let sy = y + (tall - len) * first as f32 / room;
            p.rect(x + w - 5.0, sy + 3.0, 3.0, len - 6.0, 1.5, kit::TEXT3);
        }
        let k = self.list.menu_since.map_or(1.0, |t| kit::ease(t, kit::OPEN));
        p.fade_since(mark, (0.0, (1.0 - k) * -kit::S2), k);
        self.list.rows = rows;
    }

    /// Whether the chosen clip's knobs stand under the song: as picked, else where there is room for them.
    pub(super) fn clip_knobs_shown(&self) -> bool {
        self.list.knobs.unwrap_or(self.list.tall)
    }

    /// The strip under the song for the chosen clip: an audio clip's knobs and switches, what an automation clip
    /// rides and how, a pattern clip's pattern.
    pub(super) fn draw_knobs(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(c) = self.clip.and_then(|i| self.project.clips.get(i)).cloned() else { return };
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, r.w, 1.0, 0.0, kit::LINE);
        let (name, tint) = self.clip_look(s, &c);
        let many = self.list.sel.len();
        let name = if many > 1 { format!("{many} clips") } else { name.into_owned() };
        let nw = (r.w * 0.16).clamp(70.0, 180.0);
        p.rect(r.x + 8.0, r.y + 14.0, 3.0, r.h - 28.0, 1.5, tint);
        p.text_in(r.x + 18.0, r.y + r.h * 0.5 - 2.0, nw - 24.0, Style { weight: Weight::Bold, ..BODY }, &name);
        // Where it starts and how long it lasts, or where alone in a narrow strip.
        let at = self.place_words(c.at_ticks());
        let both = format!("{at}, {}", self.length_words(c.len_ticks()));
        let text = if p.text_width(SMALL, &both) > nw - 24.0 { at } else { both };
        p.text_in(r.x + 18.0, r.y + r.h * 0.5 + 13.0, nw - 24.0, SMALL, &text);
        let mut x = r.x + nw;
        let y = r.y + (r.h - TOUCH) * 0.5;
        let mut items: Vec<(String, bool, Cr)> = Vec::new();
        match &c.kind {
            Kind::Audio(_) => {
                // Upright on a phone the knobs stand as near as fingers allow, for the buttons after them.
                let wide = if r.w < 500.0 { TOUCH + 2.0 } else { 62.0 };
                for k in Kn::ALL {
                    let b = Rect::new(x, r.y + 2.0, wide - 2.0, r.h - 4.0);
                    let (label, value) = k.shown(&c);
                    let value = self.named(Named::Song(Typed::Knob(k)), &value).into_owned();
                    let lit = if self.list.hold == Some(Hold::Turn(k)) { 1.0 } else { 0.0 };
                    let centre = |p: &mut Painter, y: f32, st: Style, text: &str| {
                        let w = p.text_width(st, text).min(b.w);
                        p.text_in(b.x + (b.w - w) * 0.5, y, b.w, st, text);
                    };
                    // Its name over it and its value under, lit from where it starts: the middle of each.
                    centre(p, b.y + 9.0, kit::CAPTION, label);
                    let mid = (b.x + b.w * 0.5, b.y + b.h * 0.5 + 0.5);
                    look::dial(p, mid, 13.0, (0.5, k.unit(k.of(&c))), tint, lit);
                    centre(p, b.y + b.h - 1.5, Style { colour: TEXT, ..kit::CAPTION }, &value);
                    hit(s, kit::touch(b), Target::Create(Cr::Song(Sg::Turn(k))));
                    x += wide;
                }
                items.extend([
                    ("Rev".into(), c.reverse, Cr::Song(Sg::Clip(Ct::Reverse))),
                    ("Fit".into(), c.fit, Cr::Song(Sg::Clip(Ct::Fit))),
                    ("Stretch".into(), self.list.stretch, Cr::Song(Sg::Clip(Ct::Stretch))),
                    ("Fades".into(), false, Cr::Song(Sg::Menu(Menu::Fade))),
                ]);
                if let Some((k, n)) = c.take_of().filter(|t| t.1 > 1) {
                    items.push((format!("Take {k}/{n}"), false, Cr::Song(Sg::Menu(Menu::Take))));
                    items.push(("Takes".into(), false, Cr::Rec(super::record::Rc::Takes)));
                }
            }
            Kind::Automation { param, .. } => items.extend([
                (self.knob_name(*param), true, Cr::Song(Sg::Menu(Menu::Knobs(true)))),
                ("Shapes".into(), false, Cr::Song(Sg::Menu(Menu::Shape))),
                ("Point".into(), false, Cr::Song(Sg::Menu(Menu::Ease))),
                ("Flip".into(), false, Cr::Song(Sg::Auto(Au::Flip))),
                ("Stretch".into(), self.list.stretch, Cr::Song(Sg::Clip(Ct::Stretch))),
            ]),
            Kind::Pattern(_) => items.extend([
                ("Open".into(), false, Cr::Song(Sg::Clip(Ct::Open))),
                ("Own pattern".into(), false, Cr::Song(Sg::Clip(Ct::Unique))),
            ]),
            Kind::Cue(_) => {}
        }
        items.push(("Mute".into(), c.mute, Cr::Song(Sg::Clip(Ct::Mute))));
        for (label, on, t) in &items {
            let w = (p.text_width(LABEL, label) + 20.0).clamp(TOUCH, 200.0);
            if x + w > r.x + r.w - 4.0 {
                break;
            }
            x = chip(p, s, Rect::new(x, y, w, TOUCH), label, *on, *t) + kit::S1;
        }
    }
}

/// Whether `r` is a desktop's room rather than a phone's, either way up.
pub(super) fn roomy(r: Rect) -> bool {
    r.w >= 700.0 && r.h >= 520.0
}

/// How wide the picture of a shape or an ease is at its row's end, and the strokes it is drawn in.
const PICTURE: f32 = 44.0;
const DOTS: usize = 30;

/// The line a row lays on an automation clip, for its picture: two swings of a shape, or one rise.
fn line_of(act: Cr) -> Option<Vec<Point>> {
    match act {
        Cr::Song(Sg::Auto(Au::Shape(n))) => {
            // The random ones in more turns than two, or they say nothing.
            Some(playlist_auto::shape(usize::from(n), 16, if matches!(n, 9 | 10) { 2 } else { 8 }))
        }
        Cr::Song(Sg::Auto(Au::Ease(ease))) => Some(vec![Point { ease, ..Point::new(0.0, 0.0) }, Point::new(1.0, 1.0)]),
        _ => None,
    }
}

/// A row's words, and the key in brackets after them that does the same.
fn words(label: &str) -> (&str, &str) {
    label.split_once("  (").map_or((label, ""), |(l, k)| (l, k.trim_end_matches(')')))
}

/// The clip colours as rows, `now` lit.
fn colours(now: u8, act: impl Fn(u8) -> Sg) -> Vec<Row> {
    let one = |n: u8| Row { tint: tint(n), ..row(WORDS[usize::from(n) % WORDS.len()], n == now, act(n)) };
    (0..COLOURS.len() as u8).map(one).collect()
}

/// Colour `n` of [`COLOURS`], 0 for none.
pub(super) fn tint(n: u8) -> u32 {
    match COLOURS[usize::from(n).min(COLOURS.len() - 1)] {
        0 => 0,
        c => rgb(c),
    }
}
