//! Make a set or a playlist from a few words: a field and chips for the length, the shape, the tempo and the
//! keys on the left; the songs made, each with its reason, and chips to change them on the right.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::browse::Typing;
use super::{ACCENT, AMBER, DIM, Prep, Prepare, SETS, TEXT, empty, fade, hit};
use crate::prepare::make::{self, Ask, Known, Library, Slot, Smart, Tweak};
use crate::prepare::set::Shape;
use crate::state::{State, Target, View};
use crate::theme;

const ROW: f32 = 48.0;
const GAP: f32 = 6.0;
const WORDS: Style = Style::new(15.0, Weight::Regular, TEXT);
const CHIP: Style = Style::new(13.0, Weight::Semibold, TEXT);
const NAME: Style = Style::new(14.0, Weight::Semibold, TEXT);
const WHY: Style = Style::new(13.0, Weight::Regular, DIM);
const HEAD: Style = Style::new(13.0, Weight::Bold, DIM);
/// Words to start from, a tap each: the chip's name and the words it puts in the field.
const PROMPTS: [(&str, &str); 5] = [
    ("Chill sunset", "chill sunset 45 min"),
    ("Party 2h", "party 2h peak at 1h"),
    ("Warm up", "warm up 1h"),
    ("Peak 1h", "peak time 1h"),
    ("Darker", "darker"),
];
const LENGTHS: [(&str, u32); 6] = [("30 min", 30), ("45 min", 45), ("1 h", 60), ("2 h", 120), ("3 h", 180), ("Any", 0)];
const SHAPES: [&str; 4] = ["Warm up", "Peak", "Journey", "Cool down"];
const TEMPOS: [(&str, Option<(f32, f32)>); 5] = [
    ("Any BPM", None),
    ("90-110", Some((90.0, 110.0))),
    ("118-126", Some((118.0, 126.0))),
    ("124-130", Some((124.0, 130.0))),
    ("128-140", Some((128.0, 140.0))),
];
/// The tweaks a chip offers, by its number in [`Mk::Tweak`].
const MORE: u8 = 0;
const LESS: u8 = 1;
const SWAP: u8 = 2;
const VOCAL: u8 = 3;
const FEWER: u8 = 4;
const LEAN: u8 = 5;
const LONGER: u8 = 6;
const SHORTER: u8 = 7;
const AGAIN: u8 = 8;

/// What a press in the maker touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mk {
    /// Opened from the home: a set, or a playlist.
    Start(bool),
    Kind(bool),
    Field,
    Go,
    Prompt(u8),
    Genre(u8),
    Length(u8),
    Shape(u8),
    Tempo(u8),
    Strict,
    /// The song open in the library must be in it; the set open is what it should sound like.
    Must,
    LikeSet,
    Rows,
    Slot(usize),
    Lock(usize),
    /// A place no owned song fits: searched for on every service.
    Online(usize),
    Tweak(u8),
    Keep,
    /// A suggested list, or one of the owner's kept smart lists, made again.
    Suggest(usize),
    Kept(usize),
}

/// The maker's own state, one field of [`Prepare`].
#[derive(Debug, Default)]
pub(super) struct Maker {
    pub(super) open: bool,
    list: bool,
    ask: Option<Ask>,
    slots: Vec<Slot>,
    at: Option<usize>,
    salt: u64,
    scroll: f32,
    /// The chips chosen, over what the words say.
    minutes: Option<u32>,
    shape: Option<u8>,
    tempo: Option<u8>,
    strict: bool,
    must: Vec<String>,
    like_set: bool,
    /// What is known of each pooled song, the genres and artists the words are read against, worked out once.
    known: Vec<Known>,
    names: Vec<String>,
    artists: Vec<String>,
    known_at: (u64, usize, usize),
    pub(super) suggested: Vec<Smart>,
    kept: Vec<Smart>,
    kept_loaded: bool,
    seed: Option<String>,
}

impl Maker {
    /// Making a playlist, not a set.
    pub(super) fn list(&self) -> bool {
        self.list
    }
}

fn shape_of(n: u8) -> Shape {
    match n {
        0 => Shape::WarmUp,
        1 => Shape::Peak,
        3 => Shape::CoolDown,
        _ => Shape::Journey,
    }
}

fn kept_path() -> Option<std::path::PathBuf> {
    super::folder().map(|d| d.join("smart.tsv"))
}

/// A chip as wide as its words; returns its width.
fn chip(p: &mut Painter, s: &mut State, x: f32, y: f32, words: &str, on: bool, t: Mk) -> f32 {
    let w = (p.text_width(CHIP, words) + 28.0).max(ROW);
    let r = Rect::new(x, y, w, ROW);
    let round = 18.0;
    let face = Rect::new(r.x, r.y + 4.0, r.w, r.h - 8.0);
    if on {
        p.gradient(face.x, face.y, face.w, face.h, round, rgb(0xff6fba), ACCENT, 0.0, 0);
    } else {
        let fill = if s.pressed(Target::Prepare(Prep::Make(t))) { 0x2a } else { 0x10 };
        p.outlined(face.x, face.y, face.w, face.h, round, fade(rgb(0xffffff), fill), 1.0, fade(rgb(0xffffff), 0x26));
    }
    theme::centred(p, r, Style { colour: if on { rgb(0x151329) } else { TEXT }, ..CHIP }, words);
    hit(s, r, Target::Prepare(Prep::Make(t)));
    w
}

/// A row of chips that stops before the edge; returns the row's foot.
fn chip_row(p: &mut Painter, s: &mut State, r: Rect, y: f32, items: &[(String, bool, Mk)]) -> f32 {
    let mut x = r.x;
    for (words, on, t) in items {
        if x + p.text_width(CHIP, words) + 28.0 > r.x + r.w {
            break;
        }
        x += chip(p, s, x, y, words, *on, *t) + GAP;
    }
    y + ROW + GAP
}

/// Chips wrapped onto as many rows as `rows`; returns the foot.
fn chip_wrap(p: &mut Painter, s: &mut State, r: Rect, y: f32, rows: usize, items: &[(String, bool, Mk)]) -> f32 {
    let (mut x, mut y, mut row) = (r.x, y, 1);
    for (words, on, t) in items {
        let w = (p.text_width(CHIP, words) + 28.0).max(ROW);
        if x > r.x && x + w > r.x + r.w {
            if row == rows {
                break;
            }
            row += 1;
            x = r.x;
            y += ROW + GAP;
        }
        x += chip(p, s, x, y, words, *on, *t) + GAP;
    }
    y + ROW + GAP
}

impl Prepare {
    /// What the maker reads the library by: each pooled song's genre, tags, likes and plays, kept per pool.
    pub(super) fn make_known(&mut self, s: &mut State) {
        let at = (self.rev, s.entries.len(), s.plays.all.len());
        if at == self.maker.known_at {
            return;
        }
        self.maker.known_at = at;
        s.genres_ready();
        let by: std::collections::HashMap<String, &crate::library::Entry> =
            s.entries.iter().filter_map(|e| Some((e.path()?.to_string_lossy().into_owned(), e))).collect();
        let liked: std::collections::HashSet<&str> = (s.playlists.iter())
            .filter(|l| l.0 == crate::listen::LIKED)
            .flat_map(|l| l.1.iter().map(String::as_str))
            .collect();
        self.maker.known = (self.pool.iter())
            .map(|p| {
                let Some(e) = by.get(&p.song.path) else { return Known::default() };
                let key = crate::state::entry_key(e);
                Known {
                    genre: s.genre_of(&key).unwrap_or_default().to_string(),
                    tags: self
                        .find
                        .marks
                        .get(&p.song.path)
                        .map_or_else(Vec::new, |m| m.tags.iter().map(|t| t.to_string()).collect()),
                    liked: liked.contains(key.as_str()),
                    plays: s.plays.count(&key),
                }
            })
            .collect();
        let mut names = make::genres(&self.maker.known);
        for t in self.maker.known.iter().flat_map(|k| &k.tags) {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(t)) {
                names.push(t.clone());
            }
        }
        self.maker.names = names;
        let mut artists: Vec<String> =
            self.pool.iter().map(|p| p.song.artist.clone()).filter(|a| !a.is_empty()).collect();
        artists.sort();
        artists.dedup();
        self.maker.artists = artists;
        let lib = Library { pool: &self.pool, known: &self.maker.known, learnt: Some(&s.flow_seq) };
        self.maker.suggested = make::suggested(&lib);
        if !self.maker.kept_loaded {
            self.maker.kept_loaded = true;
            if !cfg!(test) {
                self.maker.kept = kept_path()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .map_or_else(Vec::new, |t| make::read_smart(&t));
            }
        }
        self.smart_refresh(s);
    }

    /// The owner's kept smart lists made again over the library as it is now, each its playlist of that name.
    fn smart_refresh(&mut self, s: &mut State) {
        if self.maker.kept.is_empty() {
            return;
        }
        let lib = Library { pool: &self.pool, known: &self.maker.known, learnt: Some(&s.flow_seq) };
        let mut changed = false;
        for l in &self.maker.kept {
            let ask = l.ask(&lib, &self.maker.names, &self.maker.artists);
            let keys = keys_of(s, &self.pool, &make::build(&lib, &ask, &[], 0));
            match s.playlists.iter_mut().find(|p| p.0 == l.name) {
                Some(p) if p.1 == keys => continue,
                Some(p) => p.1 = keys,
                None => s.playlists.push((l.name.clone(), keys)),
            }
            changed = true;
        }
        if changed && !cfg!(test) {
            crate::store::save_playlists(&s.playlists);
        }
    }

    fn make_ask(&self) -> Ask {
        let m = &self.maker;
        let mut a = make::read(&self.find.ask_words, &m.names, &m.artists);
        if m.list && !self.find.ask_words.chars().any(|c| c.is_ascii_digit()) {
            a.minutes = 0;
        }
        if let Some(n) = m.minutes {
            a.minutes = n;
        }
        if let Some(n) = m.shape {
            a.shape = shape_of(n);
        }
        if let Some(n) = m.tempo {
            a.bpm = TEMPOS[usize::from(n)].1;
        }
        a.strict |= m.strict;
        let at = |path: &str| self.pool.iter().position(|p| p.song.path == path);
        a.must.extend(m.must.iter().filter_map(|p| at(p)));
        if let Some(seed) = m.seed.as_deref().and_then(at) {
            a.like.push(seed);
            a.must.push(seed);
        }
        if m.like_set
            && let Some(st) = self.set()
        {
            a.like.extend(st.songs.iter().filter_map(|x| crate::prepare::set::find(x, &self.pool)));
        }
        a
    }

    fn make_go(&mut self, s: &mut State) {
        let ask = self.make_ask();
        let lib = Library { pool: &self.pool, known: &self.maker.known, learnt: Some(&s.flow_seq) };
        self.maker.slots = make::build(&lib, &ask, &self.maker.slots, self.maker.salt);
        self.maker.ask = Some(ask);
        self.maker.at = None;
        self.maker.scroll = 0.0;
        self.find.typing = None;
    }

    fn make_tweak(&mut self, s: &mut State, t: Tweak) {
        let Some(mut ask) = self.maker.ask.take() else { return };
        self.maker.salt += 1;
        let lib = Library { pool: &self.pool, known: &self.maker.known, learnt: Some(&s.flow_seq) };
        make::tweak(&lib, &mut ask, &mut self.maker.slots, &t, self.maker.salt);
        self.maker.ask = Some(ask);
    }

    /// Opens the maker; the home button closes it.
    fn make_open(&mut self, list: bool) {
        let m = &mut self.maker;
        (m.open, m.list, m.slots, m.ask, m.at, m.seed) = (true, list, Vec::new(), None, None, None);
        (m.minutes, m.shape, m.tempo, m.strict, m.like_set) = (None, None, None, false, false);
        m.must.clear();
        self.find.ask_words.clear();
        self.home.out = true;
        self.sheet = false;
    }

    pub(super) fn make_press(&mut self, s: &mut State, t: Mk) {
        self.make_known(s);
        let rebuild = self.maker.ask.is_some();
        match t {
            Mk::Start(list) => {
                self.hint_read();
                self.make_open(list);
            }
            Mk::Kind(list) => {
                self.maker.list = list;
                self.maker.minutes = None;
                if rebuild {
                    self.make_go(s);
                }
            }
            Mk::Field => self.find.typing = Some(Typing::Ask),
            Mk::Go => self.make_go(s),
            Mk::Prompt(n) => {
                self.find.ask_words = PROMPTS[usize::from(n)].1.into();
                self.maker.slots.clear();
                self.make_go(s);
            }
            Mk::Genre(n) => {
                if let Some(g) = self.maker.names.get(usize::from(n)) {
                    let w = &mut self.find.ask_words;
                    if !crate::library::fold(w).contains(&crate::library::fold(g)) {
                        *w = format!("{w} {g}").trim().to_string();
                    }
                    self.maker.slots.clear();
                    self.make_go(s);
                }
            }
            Mk::Length(n) => {
                self.maker.minutes = Some(LENGTHS[usize::from(n)].1);
                if rebuild {
                    self.make_go(s);
                }
            }
            Mk::Shape(n) => {
                self.maker.shape = if self.maker.shape == Some(n) { None } else { Some(n) };
                if rebuild {
                    self.make_go(s);
                }
            }
            Mk::Tempo(n) => {
                self.maker.tempo = Some(n);
                if rebuild {
                    self.maker.slots.clear();
                    self.make_go(s);
                }
            }
            Mk::Strict => {
                self.maker.strict = !self.maker.strict;
                if rebuild {
                    self.maker.slots.clear();
                    self.make_go(s);
                }
            }
            Mk::Must => match self.picked.clone() {
                Some(p) if !self.maker.must.contains(&p) => {
                    self.maker.must.push(p);
                    if rebuild {
                        self.make_go(s);
                    }
                }
                Some(_) => self.maker.must.clear(),
                None => s.toast = Some(("Pick a song in the library first".into(), crate::clock::now())),
            },
            Mk::LikeSet => {
                self.maker.like_set = !self.maker.like_set;
                if rebuild {
                    self.maker.slots.clear();
                    self.make_go(s);
                }
            }
            Mk::Rows => {}
            Mk::Slot(k) => self.maker.at = if self.maker.at == Some(k) { None } else { Some(k) },
            Mk::Lock(k) => self.make_tweak(s, Tweak::Lock(k)),
            Mk::Online(k) => {
                if let Some(w) = self.maker.slots.get(k).and_then(|x| x.wish.clone()) {
                    s.hub.switch_all();
                    s.hub.query = w;
                    s.hub.search();
                    s.view = View::Stream;
                }
            }
            Mk::Tweak(n) => self.make_chip(s, n),
            Mk::Keep => self.make_keep(s),
            Mk::Suggest(n) => {
                if let Some(l) = self.maker.suggested.get(n).cloned() {
                    self.make_smart(s, &l);
                }
            }
            Mk::Kept(n) => {
                if let Some(l) = self.maker.kept.get(n).cloned() {
                    self.make_smart(s, &l);
                }
            }
        }
    }

    /// A smart list opened to look at and change: its words in the field, made at once.
    fn make_smart(&mut self, s: &mut State, l: &Smart) {
        self.make_open(true);
        self.find.ask_words.clone_from(&l.words);
        self.maker.seed.clone_from(&l.seed);
        self.maker.minutes = None;
        self.make_go(s);
    }

    fn make_chip(&mut self, s: &mut State, n: u8) {
        let at = self.maker.at;
        let lib = Library { pool: &self.pool, known: &self.maker.known, learnt: None };
        let t = match (n, at) {
            (MORE, Some(k)) => Tweak::Energy(k, 0.25),
            (LESS, Some(k)) => Tweak::Energy(k, -0.25),
            (SWAP, Some(k)) => Tweak::Swap(k),
            (VOCAL, Some(k)) => Tweak::Vocal(k),
            (FEWER, Some(k)) => match self.maker.slots.get(k).and_then(|x| x.pick) {
                Some(i) => Tweak::Fewer(crate::library::fold(&self.pool[i].song.artist)),
                None => return,
            },
            (FEWER, None) => match make::most_artist(&lib, &self.maker.slots) {
                Some(a) => Tweak::Fewer(a),
                None => return,
            },
            (LEAN, _) => match self.lean() {
                Some(g) => Tweak::More(crate::library::fold(&g)),
                None => return,
            },
            (LONGER, _) => Tweak::Longer,
            (SHORTER, _) => Tweak::Shorter,
            _ => Tweak::Again,
        };
        self.make_tweak(s, t);
    }

    /// The genre "More of" offers: the library's biggest not yet asked for.
    fn lean(&self) -> Option<String> {
        let ask = self.maker.ask.as_ref()?;
        let asked = |g: &str| {
            let f = crate::library::fold(g);
            ask.likes.contains(&f) || ask.lean.contains(&f)
        };
        make::genres(&self.maker.known).into_iter().find(|g| !asked(g))
    }

    /// The set made kept as a set and opened in Sets; a playlist kept as a smart list and a playlist.
    fn make_keep(&mut self, s: &mut State) {
        let Some(ask) = self.maker.ask.clone() else { return };
        let name = if ask.words.is_empty() { "Made for you".to_string() } else { ask.words.clone() };
        if self.maker.list {
            let l = Smart { name: name.clone(), words: ask.words.clone(), seed: self.maker.seed.clone() };
            self.maker.kept.retain(|k| k.name != l.name);
            self.maker.kept.push(l);
            if !cfg!(test)
                && let Some(p) = kept_path()
            {
                let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
                let _ = std::fs::write(p, make::write_smart(&self.maker.kept));
            }
            let keys = keys_of(s, &self.pool, &self.maker.slots);
            match s.playlists.iter_mut().find(|p| p.0 == name) {
                Some(p) => p.1 = keys,
                None => s.playlists.push((name.clone(), keys)),
            }
            if !cfg!(test) {
                crate::store::save_playlists(&s.playlists);
            }
            s.toast =
                Some((format!("Kept as the playlist \"{name}\"; it stays fresh as songs come"), crate::clock::now()));
            return;
        }
        let i = self.sets.new_set(&name);
        for k in self.maker.slots.iter().filter_map(|x| x.pick) {
            self.sets.add(i, self.pool[k].song.clone(), None);
        }
        self.sets.edit(i, &ask.words, ask.minutes, ask.shape.clone());
        self.open = i;
        self.maker.open = false;
        self.touched();
        self.press(s, Prep::Section(SETS));
    }

    pub(super) fn make_drag(&mut self, t: Mk, dy: f32) {
        if matches!(t, Mk::Rows | Mk::Slot(_)) {
            self.maker.scroll = (self.maker.scroll - dy).max(0.0);
        }
    }

    pub(super) fn make_wheel(&mut self, dy: f32) {
        self.maker.scroll = (self.maker.scroll - dy).max(0.0);
    }

    pub(super) fn make_paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.make_known(s);
        let pad = 12.0;
        let lw = (r.w * 0.42).clamp(330.0, 540.0);
        let left = Rect::new(r.x + pad, r.y + 8.0, lw, r.h - 16.0);
        let right = Rect::new(left.x + lw + pad, r.y + 8.0, r.w - lw - pad * 3.0, r.h - 16.0);
        self.make_left(p, s, left);
        if self.maker.ask.is_some() {
            self.make_list(p, s, right);
        } else {
            self.make_ideas(p, s, right);
        }
    }

    fn make_left(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let list = self.maker.list;
        // The words, typed or tapped, and the button that makes it.
        let go_w = 104.0;
        let field = Rect::new(r.x, r.y, r.w - go_w - GAP, ROW);
        let typing = self.find.typing == Some(Typing::Ask);
        p.outlined(
            field.x,
            field.y,
            field.w,
            field.h,
            14.0,
            theme::WELL,
            1.0,
            if typing { ACCENT } else { theme::BORDER },
        );
        let words = &self.find.ask_words;
        let shown = if words.is_empty() && !typing {
            if list { "Say it: Greek bangers, chill sunset" } else { "Say it: Greek party 2h peak at 1h" }
        } else {
            words.as_str()
        };
        let ink = if words.is_empty() { Style { colour: DIM, ..WORDS } } else { WORDS };
        let tw = p.text_in(field.x + 14.0, field.y + 30.0, field.w - 28.0, ink, shown);
        if typing {
            p.rect(field.x + 14.0 + tw.min(field.w - 28.0) + 2.0, field.y + 13.0, 2.0, 22.0, 1.0, ACCENT);
        }
        hit(s, field, Target::Prepare(Prep::Make(Mk::Field)));
        let go = Rect::new(field.x + field.w + GAP, r.y, go_w, ROW);
        p.glow(go.x, go.y + 4.0, go.w, go.h, 18.0, 10.0, fade(ACCENT, 0x50));
        p.gradient(go.x, go.y + 2.0, go.w, go.h - 4.0, 18.0, rgb(0xff6fba), ACCENT, 0.0, 0);
        theme::centred(
            p,
            go,
            Style { colour: rgb(0x151329), ..NAME },
            if self.maker.ask.is_some() { "Again" } else { "Make it" },
        );
        hit(s, go, Target::Prepare(Prep::Make(Mk::Go)));
        let mut y = r.y + ROW + GAP;
        let mut ideas: Vec<(String, bool, Mk)> = Vec::new();
        for (n, g) in self.maker.names.iter().take(2).enumerate() {
            ideas.push((
                g.clone(),
                crate::library::fold(&self.find.ask_words).contains(&crate::library::fold(g)),
                Mk::Genre(n as u8),
            ));
        }
        ideas.extend(
            PROMPTS.iter().enumerate().map(|(n, w)| (w.0.to_string(), self.find.ask_words == w.1, Mk::Prompt(n as u8))),
        );
        y = chip_row(p, s, r, y, &ideas);
        // Each row of chips is named where the screen has room for the names.
        let named = r.h >= 6.0 * (ROW + GAP) + 5.0 * 18.0;
        let label = |p: &mut Painter, y: &mut f32, words: &str| {
            if named {
                p.text(r.x + 4.0, *y + 13.0, HEAD, words);
                *y += 18.0;
            }
        };
        label(p, &mut y, "LENGTH");
        let lengths: Vec<(String, bool, Mk)> = (LENGTHS.iter().enumerate())
            .filter(|(_, l)| list || l.1 > 0)
            .map(|(n, l)| (l.0.to_string(), self.maker.minutes == Some(l.1), Mk::Length(n as u8)))
            .collect();
        y = chip_row(p, s, r, y, &lengths);
        label(p, &mut y, "ENERGY SHAPE");
        let shapes: Vec<(String, bool, Mk)> = (SHAPES.iter().enumerate())
            .map(|(n, w)| ((*w).to_string(), self.maker.shape == Some(n as u8), Mk::Shape(n as u8)))
            .collect();
        y = chip_row(p, s, r, y, &shapes);
        label(p, &mut y, "KEYS AND TEMPO");
        let mut tempos: Vec<(String, bool, Mk)> = vec![("Strict keys".into(), self.maker.strict, Mk::Strict)];
        tempos.extend(
            (TEMPOS.iter().enumerate())
                .map(|(n, t)| (t.0.to_string(), self.maker.tempo.unwrap_or(0) == n as u8, Mk::Tempo(n as u8))),
        );
        y = chip_row(p, s, r, y, &tempos);
        label(p, &mut y, "MAKE A");
        let must = match self.maker.must.len() {
            0 => "+ Song".to_string(),
            n => format!("{n} must be in"),
        };
        let mut last: Vec<(String, bool, Mk)> = vec![
            ("Set".into(), !list, Mk::Kind(false)),
            ("Playlist".into(), list, Mk::Kind(true)),
            (must, !self.maker.must.is_empty(), Mk::Must),
        ];
        if self.set().is_some_and(|st| !st.songs.is_empty()) {
            last.push(("Like open set".into(), self.maker.like_set, Mk::LikeSet));
        }
        chip_row(p, s, r, y, &last);
    }

    /// Before anything is made: what to start from, the owner's kept lists and the lists made for him.
    fn make_ideas(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 14.0, theme::PANEL);
        let mut y = r.y + 24.0;
        let say = if self.maker.list {
            "Say what the playlist is, or tap one below. It is made again as songs come."
        } else {
            "Say what the set is, or tap a chip. Songs are chosen to mix well, in your energy shape."
        };
        p.text_in(r.x + 14.0, y, r.w - 28.0, WHY, say);
        y += 14.0;
        let inner = Rect::new(r.x + 12.0, y, r.w - 24.0, r.h);
        if !self.maker.kept.is_empty() {
            p.text(inner.x, y + 16.0, HEAD, "YOUR SMART PLAYLISTS");
            y += 22.0;
            let items: Vec<(String, bool, Mk)> =
                self.maker.kept.iter().enumerate().map(|(n, l)| (l.name.clone(), false, Mk::Kept(n))).collect();
            y = chip_wrap(p, s, inner, y, 2, &items);
        }
        if !self.maker.suggested.is_empty() {
            p.text(inner.x, y + 16.0, HEAD, "SUGGESTED FOR YOU");
            y += 22.0;
            let items: Vec<(String, bool, Mk)> =
                self.maker.suggested.iter().enumerate().map(|(n, l)| (l.name.clone(), false, Mk::Suggest(n))).collect();
            y = chip_wrap(p, s, inner, y, 3, &items);
        }
        let rest = Rect::new(r.x, y + 16.0, r.w, r.y + r.h - y - 16.0);
        if rest.h > 120.0 {
            let say =
                "Words, a length and a shape are enough: songs come from your library in an order that mixes well.";
            empty(p, rest, "Nothing made yet", say);
        }
    }

    /// The songs made, each with its reason, and the chips that change them.
    fn make_list(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 14.0, theme::PANEL);
        let m = &self.maker;
        let n = m.slots.len();
        let owned = m.slots.iter().filter(|x| x.pick.is_some()).count();
        let secs: f64 = m.slots.iter().filter_map(|x| x.pick).map(|k| self.pool[k].seconds - 30.0).sum::<f64>() + 30.0;
        let mut head = format!("{n} songs, {:.0} min", secs.max(0.0) / 60.0);
        if owned < n {
            head.push_str(&format!(", {} to find online", n - owned));
        }
        // A short screen keeps one line of chips, one-line rows and the length in the keep chip, so five fit.
        let short = r.h < 420.0;
        if !short {
            let hw = p.text_in(r.x + 14.0, r.y + 22.0, r.w - 28.0, HEAD, &head);
            // The energy of each song made, left to right: the set's shape at a glance.
            let ew = (r.w - hw - 56.0).min(260.0);
            if ew > 60.0 && n > 1 {
                let (ex, step) = (r.x + r.w - 14.0 - ew, ew / n as f32);
                for (k, x) in m.slots.iter().enumerate() {
                    let e = x.pick.and_then(|i| self.pool[i].map.as_ref()).map_or(0.0, |m| f32::from(m.energy) / 100.0);
                    let h = 3.0 + 15.0 * e.clamp(0.0, 1.0);
                    let on = m.at == Some(k);
                    let ink = if on { ACCENT } else { fade(ACCENT, 0x90) };
                    p.rect(ex + k as f32 * step, r.y + 26.0 - h, (step - 1.0).max(1.0), h, 1.0, ink);
                }
            }
        }
        let keep = match (short, m.list) {
            (true, list) => format!("Keep {}: {head}", if list { "playlist" } else { "set" }),
            (false, true) => "Keep playlist".into(),
            (false, false) => "Keep as set".into(),
        };
        // The chips at the foot: for the song chosen, else for the whole.
        let chips: Vec<(String, bool, Mk)> = match m.at {
            Some(k) => {
                let mut c: Vec<(String, bool, Mk)> = vec![
                    ("More energy here".into(), false, Mk::Tweak(MORE)),
                    ("Less energy".into(), false, Mk::Tweak(LESS)),
                    ("Swap this".into(), false, Mk::Tweak(SWAP)),
                    ("Add a vocal moment".into(), false, Mk::Tweak(VOCAL)),
                ];
                if let Some(i) = m.slots.get(k).and_then(|x| x.pick) {
                    c.push((format!("Fewer {}", self.pool[i].song.artist), false, Mk::Tweak(FEWER)));
                }
                c.push(("Done".into(), false, Mk::Slot(k)));
                c
            }
            None => {
                let lib = Library { pool: &self.pool, known: &m.known, learnt: None };
                let mut c: Vec<(String, bool, Mk)> = vec![(keep, true, Mk::Keep)];
                if let Some(a) = make::most_artist(&lib, &m.slots) {
                    let name = (self.pool.iter())
                        .find(|x| crate::library::fold(&x.song.artist) == a)
                        .map_or(a.clone(), |x| x.song.artist.clone());
                    c.push((format!("Fewer {name}"), false, Mk::Tweak(FEWER)));
                }
                if let Some(g) = self.lean() {
                    c.push((format!("More {g}"), false, Mk::Tweak(LEAN)));
                }
                if !m.list || m.minutes.is_some_and(|x| x > 0) {
                    c.push(("Longer".into(), false, Mk::Tweak(LONGER)));
                    c.push(("Shorter".into(), false, Mk::Tweak(SHORTER)));
                }
                c.push(("Other songs".into(), false, Mk::Tweak(AGAIN)));
                c
            }
        };
        let inner = Rect::new(r.x + 10.0, r.y, r.w - 20.0, r.h);
        let foot_h = if short { ROW + GAP } else { 2.0 * (ROW + GAP) };
        let rows = (foot_h / (ROW + GAP)).round() as usize;
        chip_wrap(p, s, inner, r.y + r.h - foot_h, rows, &chips);
        let (top, under) = if short { (4.0, 0.0) } else { (34.0, 4.0) };
        let area = Rect::new(r.x, r.y + top, r.w, r.h - top - foot_h - under);
        hit(s, area, Target::Prepare(Prep::Make(Mk::Rows)));
        let rh = if short { ROW + 2.0 } else { 54.0 };
        self.maker.scroll = self.maker.scroll.min((n as f32 * rh - area.h).max(0.0));
        let mut y = area.y - self.maker.scroll;
        for k in 0..n {
            if y + rh <= area.y || y >= area.y + area.h {
                y += rh;
                continue;
            }
            let slot = self.maker.slots[k].clone();
            let row = Rect::new(area.x + 8.0, y, area.w - 16.0, rh - 2.0);
            if row.y < area.y - 0.5 || row.y + row.h > area.y + area.h + 0.5 {
                y += rh;
                continue;
            }
            let on = self.maker.at == Some(k);
            p.rect(row.x, row.y, row.w, row.h, 10.0, if on { fade(ACCENT, 0x2a) } else { fade(rgb(0xffffff), 0x06) });
            theme::centred(
                p,
                Rect::new(row.x, row.y, 34.0, row.h),
                Style { colour: DIM, ..NAME },
                &format!("{}", k + 1),
            );
            let side = Rect::new(row.x + row.w - 52.0, row.y + (row.h - ROW) * 0.5, 48.0, ROW);
            let tx = row.x + 38.0;
            let room = side.x - tx - 8.0;
            match slot.pick {
                Some(i) => {
                    let song = &self.pool[i].song;
                    let name = format!("{} - {}", song.title, song.artist);
                    if short {
                        let nw = p.text_width(NAME, &name).min(room * 0.6);
                        p.text_in(tx, row.y + row.h * 0.5 + 6.0, nw, NAME, &name);
                        p.text_in(tx + nw + 12.0, row.y + row.h * 0.5 + 5.0, room - nw - 12.0, WHY, &slot.why);
                    } else {
                        p.text_in(tx, row.y + 21.0, room, NAME, &name);
                        p.text_in(tx, row.y + 40.0, room, WHY, &slot.why);
                    }
                    hit(s, Rect::new(row.x, row.y, side.x - row.x, row.h), Target::Prepare(Prep::Make(Mk::Slot(k))));
                    let lock = if slot.locked { fade(ACCENT, 0x60) } else { fade(rgb(0xffffff), 0x10) };
                    p.outlined(
                        side.x + 4.0,
                        side.y + 6.0,
                        side.w - 8.0,
                        side.h - 12.0,
                        12.0,
                        lock,
                        1.0,
                        fade(rgb(0xffffff), 0x26),
                    );
                    theme::centred(p, side, CHIP, if slot.locked { "Kept" } else { "Lock" });
                    hit(s, side, Target::Prepare(Prep::Make(Mk::Lock(k))));
                }
                None => {
                    let wish = slot.wish.clone().unwrap_or_default();
                    let (top, foot) = if short { (row.h * 0.5 - 2.0, row.h * 0.5 + 14.0) } else { (21.0, 40.0) };
                    p.text_in(tx, row.y + top, room, Style { colour: AMBER, ..NAME }, "Not in your library");
                    p.text_in(tx, row.y + foot, room, WHY, &format!("Find \"{wish}\" online"));
                    let find = Rect::new(side.x - 20.0, side.y, 68.0, ROW);
                    p.outlined(
                        find.x,
                        find.y + 6.0,
                        find.w,
                        find.h - 12.0,
                        12.0,
                        fade(AMBER, 0x24),
                        1.0,
                        fade(AMBER, 0x80),
                    );
                    theme::centred(p, find, CHIP, "Find");
                    hit(s, find, Target::Prepare(Prep::Make(Mk::Online(k))));
                }
            }
            y += rh;
        }
    }
}

/// The library keys of the songs made, for a playlist.
fn keys_of(s: &State, pool: &[crate::prepare::set::Pick], slots: &[Slot]) -> Vec<String> {
    slots
        .iter()
        .filter_map(|x| x.pick)
        .filter_map(|k| s.entries.iter().find(|e| e.path().is_some_and(|p| p.to_string_lossy() == pool[k].song.path)))
        .map(crate::state::entry_key)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{frame, shoot, spot, state, tap};
    use super::*;

    const PHONE: (f32, f32) = (915.0, 412.0);

    #[test]
    fn a_set_is_made_from_the_home_in_one_tap_tweaked_and_kept() {
        for size in [PHONE, (1366.0, 768.0), (1920.0, 1080.0)] {
            let (mut s, mut p) = state(40, size.0, size.1);
            tap(&mut s, &mut p, Prep::Home, size);
            tap(&mut s, &mut p, Prep::Make(Mk::Start(false)), size);
            assert!(s.prepare.maker.open);
            tap(&mut s, &mut p, Prep::Make(Mk::Prompt(2)), size);
            assert_eq!(s.prepare.find.ask_words, "warm up 1h");
            let n = s.prepare.maker.slots.len();
            assert!(n >= 10 && s.prepare.maker.slots.iter().all(|x| x.pick.is_some()), "{size:?}: {n}");
            for t in [Mk::Slot(1), Mk::Tweak(SWAP), Mk::Tweak(MORE), Mk::Lock(1), Mk::Slot(1), Mk::Tweak(LONGER)] {
                tap(&mut s, &mut p, Prep::Make(t), size);
            }
            assert!(s.prepare.maker.slots[1].locked && s.prepare.maker.slots.len() > n, "{size:?}");
            for (t, h) in
                s.hits.iter().filter(|h| matches!(h.target, Target::Prepare(Prep::Make(_)))).map(|h| (h.target, h.rect))
            {
                assert!(h.w >= 48.0 && h.h >= 48.0, "{size:?}: {t:?} is {h:?}");
                assert!(
                    h.x >= 0.0 && h.x + h.w <= size.0 + 0.5 && h.y + h.h <= size.1 + 0.5,
                    "{size:?}: {t:?} off screen at {h:?}"
                );
            }
            let sets = s.prepare.sets.sets.len();
            tap(&mut s, &mut p, Prep::Make(Mk::Keep), size);
            assert_eq!(s.prepare.sets.sets.len(), sets + 1);
            assert_eq!(s.prepare.set().map(|x| x.songs.len()), Some(s.prepare.maker.slots.len()));
            assert!(!s.prepare.maker.open && s.prepare.section == SETS);
        }
    }

    #[test]
    fn a_playlist_is_kept_as_one_and_suggestions_open_made() {
        let size = PHONE;
        let (mut s, mut p) = state(40, size.0, size.1);
        tap(&mut s, &mut p, Prep::Home, size);
        tap(&mut s, &mut p, Prep::Make(Mk::Start(true)), size);
        tap(&mut s, &mut p, Prep::Make(Mk::Suggest(0)), size);
        assert!(s.prepare.maker.list && !s.prepare.maker.slots.is_empty());
        tap(&mut s, &mut p, Prep::Make(Mk::Field), size);
        assert!(s.typing(), "the field takes the keys");
        s.prepare.find.ask_words = "chill".into();
        tap(&mut s, &mut p, Prep::Make(Mk::Go), size);
        assert_eq!(s.prepare.maker.slots.len(), make::LIST.min(40));
        tap(&mut s, &mut p, Prep::Make(Mk::Keep), size);
        let kept = s.playlists.iter().find(|l| l.0 == "chill").expect("a playlist");
        assert_eq!(kept.1.len(), s.prepare.maker.slots.len());
        frame(&mut s, &mut p, size.0, size.1);
        let _ = spot(&s, Prep::Make(Mk::Keep));
    }

    /// Pictures of the home, the maker before and after making and a set kept, phone and desk; /tmp/prep/.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_making() {
        std::fs::create_dir_all("/tmp/prep").unwrap();
        for (name, w, h) in [("phone", 915.0, 412.0), ("laptop", 1366.0, 768.0), ("desk", 1920.0, 1080.0)] {
            let size = (w, h);
            let (mut s, mut p) = state(40, w, h);
            tap(&mut s, &mut p, Prep::Home, size);
            crate::clock::pass(std::time::Duration::from_millis(1500));
            shoot(&mut s, &mut p, (w, h, 1.0), &format!("{name}-make-home"));
            tap(&mut s, &mut p, Prep::Make(Mk::Start(false)), size);
            shoot(&mut s, &mut p, (w, h, 1.0), &format!("{name}-make-ask"));
            tap(&mut s, &mut p, Prep::Make(Mk::Prompt(1)), size);
            shoot(&mut s, &mut p, (w, h, 1.0), &format!("{name}-make-set"));
            tap(&mut s, &mut p, Prep::Make(Mk::Slot(0)), size);
            shoot(&mut s, &mut p, (w, h, 1.0), &format!("{name}-make-slot"));
            tap(&mut s, &mut p, Prep::Make(Mk::Slot(0)), size);
            tap(&mut s, &mut p, Prep::Make(Mk::Keep), size);
            crate::clock::pass(std::time::Duration::from_millis(500));
            shoot(&mut s, &mut p, (w, h, 1.0), &format!("{name}-make-kept"));
            tap(&mut s, &mut p, Prep::Home, size);
            tap(&mut s, &mut p, Prep::Make(Mk::Start(true)), size);
            shoot(&mut s, &mut p, (w, h, 1.0), &format!("{name}-make-list"));
        }
    }
}
