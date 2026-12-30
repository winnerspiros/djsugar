//! Sets: songs in order with the planned way across between each pair, a name, notes, a wished length and energy
//! curve. Every change can be undone; sets are kept as text and travel as m3u8 with the plans in comments.

use std::sync::Arc;

use super::chem::{self, Chem, Curve, Curves, Join, Style, Tempo, Traits};
use super::steer;
use djsugar_engine::songmap::SongMap;

/// A song in a set, found again by its path or, once moved or rescanned, by its artist and title.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub path: String,
    pub artist: String,
    pub title: String,
    pub pinned: bool,
    /// The way to the next song.
    pub join: Option<Join>,
}

impl Song {
    pub fn new(path: &str, artist: &str, title: &str) -> Self {
        Song { path: path.into(), artist: artist.into(), title: title.into(), ..Song::default() }
    }
}

/// The energy the set should have along it.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    WarmUp,
    Peak,
    CoolDown,
    /// Up to a peak two thirds in, then down.
    Journey,
    /// Points from 0 to 100, spread evenly over the set.
    Drawn(Vec<u8>),
}

impl Shape {
    /// The wished energy, 0 to 1, a share `x` of the way through.
    pub fn at(&self, x: f32) -> f32 {
        match self {
            Shape::WarmUp => 0.3 + 0.4 * x,
            Shape::Peak => 0.75,
            Shape::CoolDown => 0.7 - 0.4 * x,
            Shape::Journey => {
                if x < 0.66 {
                    0.35 + 0.5 * x / 0.66
                } else {
                    0.85 - 0.4 * (x - 0.66) / 0.34
                }
            }
            Shape::Drawn(p) if p.len() >= 2 => {
                let f = x.clamp(0.0, 1.0) * (p.len() - 1) as f32;
                let i = (f as usize).min(p.len() - 2);
                (f32::from(p[i]) + (f32::from(p[i + 1]) - f32::from(p[i])) * (f - i as f32)) / 100.0
            }
            Shape::Drawn(p) => p.first().map_or(0.5, |&v| f32::from(v) / 100.0),
        }
    }

    fn word(&self) -> String {
        match self {
            Shape::WarmUp => "warm up".into(),
            Shape::Peak => "peak".into(),
            Shape::CoolDown => "cool down".into(),
            Shape::Journey => "journey".into(),
            Shape::Drawn(p) => format!("drawn {}", p.iter().map(u8::to_string).collect::<Vec<_>>().join(",")),
        }
    }

    fn read(s: &str) -> Shape {
        match s {
            "warm up" => Shape::WarmUp,
            "peak" => Shape::Peak,
            "cool down" => Shape::CoolDown,
            "journey" => Shape::Journey,
            d => {
                Shape::Drawn(d.strip_prefix("drawn ").unwrap_or("").split(',').filter_map(|x| x.parse().ok()).collect())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Set {
    pub name: String,
    pub notes: String,
    /// The wished length in minutes, 0 for none.
    pub minutes: u32,
    pub shape: Shape,
    pub songs: Vec<Song>,
}

impl Set {
    pub fn new(name: &str) -> Self {
        Set { name: name.into(), notes: String::new(), minutes: 0, shape: Shape::Journey, songs: Vec::new() }
    }

    /// Where the set wants the energy to go between place `i` and the next.
    pub fn curve(&self, i: usize) -> Curve {
        let n = self.songs.len().max(2) as f32 - 1.0;
        let step = self.shape.at((i + 1) as f32 / n) - self.shape.at(i as f32 / n);
        if step > 0.02 {
            Curve::Rising
        } else if step < -0.02 {
            Curve::Falling
        } else {
            Curve::Hold
        }
    }
}

/// A song the library offers: its traits and map, worked out once.
#[derive(Clone, Debug)]
pub struct Pick {
    pub song: Song,
    pub traits: Traits,
    pub map: Option<Arc<SongMap>>,
    pub seconds: f64,
}

/// The song in `pool` a set's song stands for: by path, else by artist and title.
pub fn find(song: &Song, pool: &[Pick]) -> Option<usize> {
    let same = |a: &str, b: &str| crate::library::fold(a) == crate::library::fold(b);
    pool.iter()
        .position(|p| !song.path.is_empty() && p.song.path == song.path)
        .or_else(|| pool.iter().position(|p| same(&p.song.artist, &song.artist) && same(&p.song.title, &song.title)))
}

fn pair(pool: &[Pick], a: usize, b: usize, curve: Curve) -> Chem {
    let (x, y) = (&pool[a], &pool[b]);
    chem::chem(&x.traits, &y.traits, x.map.as_deref(), y.map.as_deref(), None, curve)
}

/// A weak join and what would help.
#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    /// The join after this place.
    pub at: usize,
    pub kind: Clash,
    pub what: String,
    pub fix: String,
}

/// What is wrong with a join, so the set's chart can mark it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    Key,
    Tempo,
    Voice,
    Energy,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    /// With each join's overlap taken off.
    pub seconds: f64,
    pub energy: Vec<f32>,
    pub keys: Vec<String>,
    /// The sum of each join's chemistry.
    pub chemistry: f32,
}

/// All sets, with undo and redo.
#[derive(Clone, Debug, Default)]
pub struct Sets {
    pub sets: Vec<Set>,
    undo: Vec<Vec<Set>>,
    redo: Vec<Vec<Set>>,
}

/// How many steps can be undone.
const UNDO_STEPS: usize = 64;

impl Sets {
    fn change<R>(&mut self, f: impl FnOnce(&mut Vec<Set>) -> R) -> R {
        self.undo.push(self.sets.clone());
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
        f(&mut self.sets)
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.sets, s));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.sets, s));
        true
    }

    pub fn new_set(&mut self, name: &str) -> usize {
        self.change(|s| {
            s.push(Set::new(name));
            s.len() - 1
        })
    }

    pub fn rename(&mut self, set: usize, name: &str) {
        self.change(|s| s[set].name = name.into());
    }

    pub fn edit(&mut self, set: usize, notes: &str, minutes: u32, shape: Shape) {
        self.change(|s| {
            s[set].notes = notes.into();
            s[set].minutes = minutes;
            s[set].shape = shape;
        });
    }

    pub fn duplicate(&mut self, set: usize) -> usize {
        self.change(|s| {
            let mut copy = s[set].clone();
            copy.name.push_str(" (copy)");
            s.push(copy);
            s.len() - 1
        })
    }

    pub fn delete(&mut self, set: usize) {
        self.change(|s| {
            s.remove(set);
        });
    }

    /// Adds a song at `at`, or at the end.
    pub fn add(&mut self, set: usize, song: Song, at: Option<usize>) {
        self.change(|s| {
            let songs = &mut s[set].songs;
            songs.insert(at.unwrap_or(songs.len()).min(songs.len()), song);
        });
    }

    pub fn remove(&mut self, set: usize, at: usize) {
        self.change(|s| {
            s[set].songs.remove(at);
        });
    }

    pub fn move_song(&mut self, set: usize, from: usize, to: usize) {
        self.change(|s| {
            let songs = &mut s[set].songs;
            let x = songs.remove(from);
            songs.insert(to.min(songs.len()), x);
        });
    }

    pub fn pin(&mut self, set: usize, at: usize, pinned: bool) {
        self.change(|s| s[set].songs[at].pinned = pinned);
    }

    /// Plans the way from the song at `at` to the next; `Join::DECIDE` leaves it to when playing.
    pub fn plan(&mut self, set: usize, at: usize, join: Join) {
        self.change(|s| s[set].songs[at].join = Some(join));
    }

    /// Plans the joins with the player's planner, all of them or the one after `only`: those set by hand stay
    /// unless `redo`. Each one planned, by place, with why; one step to undo.
    pub fn auto(&mut self, set: usize, pool: &[Pick], only: Option<usize>, redo: bool) -> Vec<(usize, String)> {
        let st = &self.sets[set];
        let at: Vec<Option<usize>> = st.songs.iter().map(|s| find(s, pool)).collect();
        let mut out = Vec::new();
        let mut last = None;
        for i in 0..st.songs.len().saturating_sub(1) {
            let kept = st.songs[i].join.filter(|j| j.hand && !redo);
            let wanted = only.is_none_or(|o| o == i) && kept.is_none();
            let planned = match (at[i], at[i + 1]) {
                (Some(a), Some(b)) if wanted => match steer::auto(&pool[a], &pool[b], last) {
                    Some(got) => Some((got.join, got.why)),
                    None => {
                        let j = pair(pool, a, b, st.curve(i)).join;
                        Some((j, format!("{} from the maps: the player plans this pair as it plays", j.style.name())))
                    }
                },
                _ => None,
            };
            let now = planned.as_ref().map(|p| p.0).or(st.songs[i].join);
            last = now.map(|j| steer::kind_of(j.style));
            if let Some((j, why)) = planned {
                out.push((i, j, why));
            }
        }
        if out.is_empty() {
            return Vec::new();
        }
        self.change(|s| {
            for (i, j, _) in &out {
                s[set].songs[*i].join = Some(*j);
            }
        });
        out.into_iter().map(|(i, _, why)| (i, why)).collect()
    }

    /// Another join's way, length, tempo and moves given to the joins at `to`, as one step.
    pub fn paste(&mut self, set: usize, to: &[usize], from: Join, pool: &[Pick]) -> usize {
        let plans = joins(&self.sets[set], pool);
        let last = self.sets[set].songs.len().saturating_sub(1);
        let to: Vec<usize> = to.iter().copied().filter(|&i| i < last).collect();
        self.change(|s| {
            for &i in &to {
                let j = s[set].songs[i].join.unwrap_or(plans[i]);
                s[set].songs[i].join = Some(j.take(&from));
            }
        });
        to.len()
    }

    /// Puts the set's songs in a new order worked out elsewhere, as one step to undo.
    pub fn reorder(&mut self, set: usize, songs: Vec<Song>) {
        self.change(|s| s[set].songs = songs);
    }

    /// Adds the best next songs until the set is as long as wished.
    pub fn fill(&mut self, set: usize, pool: &[Pick]) {
        let mut copy = self.sets[set].clone();
        let wish = f64::from(copy.minutes) * 60.0;
        while totals(&copy, pool).seconds < wish {
            let Some((p, _)) = suggest(&copy, copy.songs.len(), pool, 1).into_iter().next() else { break };
            copy.songs.push(Song { pinned: false, join: None, ..pool[p].song.clone() });
        }
        self.change(|s| s[set] = copy);
    }

    /// Puts the bridge songs between places `at` and `at + 1`.
    pub fn bridge(&mut self, set: usize, at: usize, pool: &[Pick]) -> usize {
        let s = &self.sets[set];
        let (Some(a), Some(b)) =
            (s.songs.get(at).and_then(|x| find(x, pool)), s.songs.get(at + 1).and_then(|x| find(x, pool)))
        else {
            return 0;
        };
        let used: Vec<usize> = s.songs.iter().filter_map(|x| find(x, pool)).collect();
        let way = route(pool, a, b, 2, |i| used.contains(&i));
        let n = way.len();
        self.change(|s| {
            for (k, p) in way.into_iter().enumerate() {
                s[set].songs.insert(at + 1 + k, pool[p].song.clone());
            }
        });
        n
    }
}

/// The songs of `pool` best placed at `gap` (between `gap - 1` and `gap`), best first, with the chemistry on the
/// way in (and on the way out where a song follows).
pub fn suggest(set: &Set, gap: usize, pool: &[Pick], n: usize) -> Vec<(usize, Chem)> {
    let at = |i: usize| set.songs.get(i).and_then(|s| find(s, pool));
    let (before, after) = (gap.checked_sub(1).and_then(at), at(gap));
    let used: Vec<usize> = set.songs.iter().filter_map(|s| find(s, pool)).collect();
    let curve = set.curve(gap.saturating_sub(1));
    let mut out: Vec<(usize, Chem, f32)> = (0..pool.len())
        .filter(|i| !used.contains(i))
        .filter(|&i| {
            before.is_none_or(|b| pool[b].traits.artist.is_empty() || pool[b].traits.artist != pool[i].traits.artist)
        })
        .map(|i| {
            let into = before.map(|b| pair(pool, b, i, curve));
            let onto = after.map(|a| pair(pool, i, a, set.curve(gap)));
            let score = match (&into, &onto) {
                (Some(x), Some(y)) => x.score.min(y.score) * 0.6 + (x.score + y.score) * 0.2,
                (Some(x), None) => x.score,
                (None, Some(y)) => y.score,
                (None, None) => 0.5,
            };
            let mut c = into.or(onto).unwrap_or_else(|| pair(pool, i, i, curve));
            c.score = score;
            (i, c, score)
        })
        .collect();
    out.sort_by(|x, y| y.2.total_cmp(&x.2).then(x.0.cmp(&y.0)));
    out.truncate(n);
    out.into_iter().map(|(i, c, _)| (i, c)).collect()
}

/// The way from song `from` to song `to` through at most `most` songs between, each join as good as can be:
/// the path whose weakest join is strongest.
pub fn route(pool: &[Pick], from: usize, to: usize, most: usize, skip: impl Fn(usize) -> bool) -> Vec<usize> {
    let link = |a: usize, b: usize| chem::quick(&pool[a].traits, &pool[b].traits, Curve::Hold);
    let mut best = (link(from, to), Vec::new());
    let free: Vec<usize> = (0..pool.len()).filter(|&i| i != from && i != to && !skip(i)).collect();
    for &c in &free {
        let w = link(from, c).min(link(c, to));
        if w > best.0 + 0.02 {
            best = (w, vec![c]);
        }
    }
    if most >= 2 {
        // The thirty best first steps are enough to look two deep.
        let mut firsts: Vec<(usize, f32)> = free.iter().map(|&c| (c, link(from, c))).collect();
        firsts.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
        for &(c, w1) in firsts.iter().take(30) {
            for &d in free.iter().filter(|&&d| d != c) {
                let w = w1.min(link(c, d)).min(link(d, to));
                if w > best.0 + 0.02 {
                    best = (w, vec![c, d]);
                }
            }
        }
    }
    best.1
}

/// The planned joins, from the maps where both songs have them.
pub fn joins(set: &Set, pool: &[Pick]) -> Vec<Join> {
    let at: Vec<Option<usize>> = set.songs.iter().map(|s| find(s, pool)).collect();
    (0..set.songs.len())
        .map(|i| match (at[i], at.get(i + 1).copied().flatten()) {
            (Some(a), Some(b)) => pair(pool, a, b, set.curve(i)).join,
            _ => Join::DECIDE,
        })
        .collect()
}

/// Flags the weak joins: a key clash, a tempo jump, singing over singing, an energy fall where the set rises.
pub fn check(set: &Set, pool: &[Pick]) -> Vec<Flag> {
    let mut out = Vec::new();
    for i in 0..set.songs.len().saturating_sub(1) {
        let (Some(a), Some(b)) = (find(&set.songs[i], pool), find(&set.songs[i + 1], pool)) else { continue };
        let c = pair(pool, a, b, set.curve(i));
        let mut flag = |kind: Clash, what: String, fix: String| out.push(Flag { at: i, kind, what, fix });
        if chem::key_move(pool[a].traits.key, pool[b].traits.key).1 < 0.3 {
            let fix = if c.shift != 0 {
                format!("shift the second {:+} semitones, or put a bridge song between", c.shift)
            } else {
                "put a bridge song between".into()
            };
            flag(Clash::Key, format!("{} ({} to {})", c.key_move, key_name(&pool[a]), key_name(&pool[b])), fix);
        }
        if c.parts.tempo < 0.3 {
            flag(
                Clash::Tempo,
                format!("tempo jump, {:.0} to {:.0} bpm", pool[a].traits.bpm, pool[b].traits.bpm),
                "put a bridge song between, or cut on a phrase".into(),
            );
        }
        let planned = set.songs[i].join.filter(|j| j.style.overlaps() && j.style != Style::StemSwap);
        if let (Some(j), Some(x), Some(y)) = (planned, &pool[a].map, &pool[b].map) {
            {
                let voice = |m: &SongMap, from: u32| {
                    m.bars.iter().skip(from as usize).take(j.bars as usize).map(|b| b.forward).max().unwrap_or(0)
                };
                let soft = djsugar_engine::songmap::SOFT_VOICE;
                if voice(x, j.out_bar) >= soft && voice(y, j.in_bar) >= soft {
                    flag(
                        Clash::Voice,
                        "singing over singing in the planned blend".into(),
                        format!("use the planned {}", c.join.style.name()),
                    );
                }
            }
        }
        if set.curve(i) == Curve::Rising && c.energy_step < -0.15 {
            flag(
                Clash::Energy,
                format!("energy falls by {:.0} where the set rises", -c.energy_step * 100.0),
                "move a stronger song here".into(),
            );
        }
    }
    out
}

fn key_name(p: &Pick) -> String {
    p.traits.key.map_or_else(|| "?".into(), |k| k.name())
}

pub fn totals(set: &Set, pool: &[Pick]) -> Totals {
    let mut t = Totals::default();
    let plans = joins(set, pool);
    for (i, s) in set.songs.iter().enumerate() {
        let Some(p) = find(s, pool) else { continue };
        let pick = &pool[p];
        t.seconds += pick.seconds;
        let join = s.join.unwrap_or(plans[i]);
        if i + 1 < set.songs.len() {
            let bar = pick.map.as_ref().map_or(0.0, |m| m.bar_seconds());
            t.seconds -= f64::from(join.bars) * bar;
            if let Some(q) = find(&set.songs[i + 1], pool) {
                t.chemistry += pair(pool, p, q, set.curve(i)).score;
            }
        }
        t.energy.push(pick.traits.energy);
        t.keys.push(key_name(pick));
    }
    t
}

/// The sets as text, kept in the app's folder; a version line first.
pub fn write(sets: &[Set]) -> String {
    let mut s = String::from("djsugar-sets 1\n");
    for set in sets {
        let clean = |x: &str| x.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', " ");
        s += &format!("set\t{}\t{}\t{}\t{}\n", clean(&set.name), clean(&set.notes), set.minutes, set.shape.word());
        for song in &set.songs {
            s += &format!(
                "song\t{}\t{}\t{}\t{}\t{}\n",
                clean(&song.path),
                clean(&song.artist),
                clean(&song.title),
                u8::from(song.pinned),
                join_word(song.join)
            );
        }
    }
    s
}

fn join_word(j: Option<Join>) -> String {
    j.map_or("-".into(), |j| {
        let mut s = format!(
            "{} {} {} {} {} {} {}",
            j.style.name().replace(' ', "_"),
            j.out_bar,
            j.in_bar,
            j.bars,
            j.tempo.word(),
            j.shift,
            if j.hand { "h" } else { "a" }
        );
        if let Some(c) = j.curves {
            s += &format!(" {}", c.word());
        }
        s
    })
}

/// A join as written, the older four words still read.
fn read_join(s: &str) -> Option<Join> {
    let f: Vec<&str> = s.split(' ').collect();
    let n = |i: usize| f.get(i).and_then(|x| x.parse().ok()).unwrap_or(0);
    (f.len() >= 4).then(|| Join {
        tempo: f.get(4).map_or(Tempo::Ramp(0), |t| Tempo::read(t)),
        shift: f.get(5).and_then(|x| x.parse().ok()).unwrap_or(0),
        hand: f.get(6) == Some(&"h"),
        curves: f.get(7).and_then(|c| Curves::read(c)),
        ..Join::new(n(1), n(2), n(3), Style::from_name(&f[0].replace('_', " ")))
    })
}

pub fn read(text: &str) -> Vec<Set> {
    let unclean = |x: &str| {
        let mut out = String::new();
        let mut it = x.chars();
        while let Some(c) = it.next() {
            match (c, c == '\\') {
                (_, true) => out.push(if it.next() == Some('n') { '\n' } else { '\\' }),
                (c, false) => out.push(c),
            }
        }
        out
    };
    let mut sets: Vec<Set> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "set" if f.len() >= 5 => sets.push(Set {
                name: unclean(f[1]),
                notes: unclean(f[2]),
                minutes: f[3].parse().unwrap_or(0),
                shape: Shape::read(f[4]),
                songs: Vec::new(),
            }),
            "song" if f.len() >= 6 => {
                if let Some(set) = sets.last_mut() {
                    set.songs.push(Song {
                        path: unclean(f[1]),
                        artist: unclean(f[2]),
                        title: unclean(f[3]),
                        pinned: f[4] == "1",
                        join: read_join(f[5]),
                    });
                }
            }
            _ => {}
        }
    }
    sets
}

fn kept_path() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("sets.txt"))
}

/// The kept sets.
pub fn load() -> Sets {
    let sets = kept_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| read(&t)).unwrap_or_default();
    Sets { sets, ..Sets::default() }
}

pub fn save(sets: &Sets) {
    let Some(p) = kept_path() else { return };
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, write(&sets.sets)).is_ok() {
        let _ = std::fs::rename(tmp, p);
    }
}

/// A set as an m3u8 playlist; the plan rides in comments that other players skip.
pub fn to_m3u8(set: &Set, seconds: impl Fn(&Song) -> f64) -> String {
    let mut s = format!("#EXTM3U\n#DJSUGAR-SET {}\t{}\t{}\n", set.name, set.notes.replace('\n', "\\n"), set.minutes);
    s += &format!("#DJSUGAR-SHAPE {}\n", set.shape.word());
    for song in &set.songs {
        s += &format!("#EXTINF:{:.0},{} - {}\n", seconds(song), song.artist, song.title);
        s += &format!("#DJSUGAR-SONG {}\t{}\n", u8::from(song.pinned), join_word(song.join));
        s += &format!("{}\n", song.path);
    }
    s
}

/// One song's line of a printed set list: where it starts in the set, its tempo and its key on the wheel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub start: f64,
    pub bpm: f32,
    pub key: String,
}

/// The set as a list to print or pin by the decks: its name, length and notes, then a numbered line per song
/// with its start, tempo, key and the way into the next.
pub fn to_text(set: &Set, lines: &[Line], total: f64) -> String {
    let clock = |s: f64| format!("{}:{:02}", s.max(0.0) as u64 / 60, s.max(0.0) as u64 % 60);
    let mut s = format!("{}\n{} songs, {}", set.name, set.songs.len(), clock(total));
    if set.minutes > 0 {
        s += &format!(" of {}:00 wished", set.minutes);
    }
    s += "\n";
    if !set.notes.trim().is_empty() {
        s += &format!("\n{}\n", set.notes.trim());
    }
    s += "\n";
    for (i, song) in set.songs.iter().enumerate() {
        let l = lines.get(i).cloned().unwrap_or_default();
        let tempo = if l.bpm > 0.0 { format!("{:.0} BPM", l.bpm) } else { "-".into() };
        s += &format!("{:>2}  {:>6}  {} - {}   {tempo}  {}", i + 1, clock(l.start), song.artist, song.title, l.key);
        if i + 1 < set.songs.len()
            && let Some(j) = song.join
        {
            s += &match j.style {
                Style::Decide => String::new(),
                Style::Cut | Style::Brake => format!("   then {} at bar {}", j.style.name(), j.out_bar + 1),
                w => format!("   then {} over {} bars from bar {}", w.name(), j.bars, j.out_bar + 1),
            };
        }
        s += "\n";
    }
    s
}

pub fn from_m3u8(text: &str) -> Set {
    let mut set = Set::new("");
    let mut song = Song::default();
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("#DJSUGAR-SET ") {
            let f: Vec<&str> = h.split('\t').collect();
            set.name = f[0].into();
            set.notes = f.get(1).unwrap_or(&"").replace("\\n", "\n");
            set.minutes = f.get(2).and_then(|m| m.parse().ok()).unwrap_or(0);
        } else if let Some(h) = line.strip_prefix("#DJSUGAR-SHAPE ") {
            set.shape = Shape::read(h);
        } else if let Some(h) = line.strip_prefix("#EXTINF:") {
            let who = h.split_once(',').map_or("", |x| x.1);
            let (a, t) = who.split_once(" - ").unwrap_or(("", who));
            (song.artist, song.title) = (a.into(), t.into());
        } else if let Some(h) = line.strip_prefix("#DJSUGAR-SONG ") {
            let (pin, join) = h.split_once('\t').unwrap_or((h, "-"));
            song.pinned = pin == "1";
            song.join = read_join(join);
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            song.path = line.into();
            set.songs.push(std::mem::take(&mut song));
        }
    }
    if set.name.is_empty() {
        set.name = "Imported".into();
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::chem::tests::traits;

    fn pool() -> Vec<Pick> {
        // Songs round the key wheel and up the tempo, given in a muddled order.
        let mut out = Vec::new();
        for i in 0..12u32 {
            let k = (i * 7 % 12) as u8;
            let t =
                Traits { artist: format!("a{i}"), ..traits(120.0 + (i % 4) as f32, k, false, 0.3 + i as f32 * 0.05) };
            out.push(Pick {
                song: Song::new(&format!("/m/{i}.mp3"), &format!("a{i}"), &format!("t{i}")),
                traits: t,
                map: None,
                seconds: 200.0,
            });
        }
        out.reverse();
        out.swap(2, 9);
        out
    }

    fn made(p: &[Pick], n: usize) -> (Sets, usize) {
        let mut s = Sets::default();
        let i = s.new_set("Friday");
        for x in p.iter().take(n) {
            s.add(i, x.song.clone(), None);
        }
        (s, i)
    }

    #[test]
    fn every_change_is_undone() {
        let p = pool();
        let (mut s, i) = made(&p, 3);
        let before = s.sets.clone();
        s.rename(i, "Saturday");
        s.move_song(i, 0, 2);
        s.pin(i, 1, true);
        s.remove(i, 0);
        let d = s.duplicate(i);
        s.delete(d);
        s.edit(i, "late", 60, Shape::Peak);
        assert_eq!(s.sets[i].name, "Saturday");
        for _ in 0..7 {
            assert!(s.undo());
        }
        assert_eq!(s.sets, before);
        assert!(s.redo());
        assert_eq!(s.sets[i].name, "Saturday");
    }

    #[test]
    fn ordering_beats_the_given_order_and_keeps_pins() {
        let p = pool();
        let (mut s, i) = made(&p, 10);
        s.pin(i, 4, true);
        let pinned = s.sets[i].songs[4].clone();
        let before = totals(&s.sets[i], &p).chemistry;
        let (songs, _) = super::super::arrange::arrange(&s.sets[i], &p, None);
        s.reorder(i, songs);
        let after = totals(&s.sets[i], &p).chemistry;
        assert_eq!(s.sets[i].songs[4], pinned);
        assert_eq!(s.sets[i].songs.len(), 10);
        assert!(after >= before + 0.3, "ordered {after} against given {before}");
    }

    #[test]
    fn suggestions_bridges_fill_and_checks() {
        let p = pool();
        let (mut s, i) = made(&p, 2);
        let sug = suggest(&s.sets[i], 1, &p, 3);
        assert_eq!(sug.len(), 3);
        assert!(sug.windows(2).all(|w| w[0].1.score >= w[1].1.score));
        assert!(!sug[0].1.reasons.is_empty());
        // A clash between two songs half the wheel apart gets flagged, and a bridge mends it.
        let (a, b) = (
            p.iter().position(|x| x.song.path == "/m/0.mp3").unwrap(),
            p.iter().position(|x| x.song.path == "/m/6.mp3").unwrap(),
        );
        let mut c = Sets::default();
        let j = c.new_set("clash");
        c.add(j, p[a].song.clone(), None);
        c.add(j, p[b].song.clone(), None);
        let flags = check(&c.sets[j], &p);
        assert!(flags.iter().any(|f| f.what.contains("clash")), "{flags:?}");
        assert!(c.bridge(j, 0, &p) >= 1);
        assert!(check(&c.sets[j], &p).iter().all(|f| !f.what.contains("clash")), "{:?}", check(&c.sets[j], &p));
        s.edit(i, "", 15, Shape::WarmUp);
        s.fill(i, &p);
        assert!(totals(&s.sets[i], &p).seconds >= 900.0);
        let t = totals(&s.sets[i], &p);
        assert_eq!(t.keys.len(), s.sets[i].songs.len());
    }

    #[test]
    fn a_printed_set_list_numbers_each_song_with_its_start_tempo_key_and_way_on() {
        let mut set = Set::new("Friday");
        set.minutes = 60;
        set.notes = "start soft".into();
        set.songs = vec![Song::new("/a.mp3", "A", "One"), Song::new("/b.mp3", "B", "Two")];
        set.songs[0].join = Some(Join::new(48, 0, 16, Style::Blend));
        let lines =
            [Line { start: 0.0, bpm: 124.0, key: "8A".into() }, Line { start: 185.0, bpm: 126.0, key: "9A".into() }];
        let text = to_text(&set, &lines, 400.0);
        assert!(text.starts_with("Friday\n2 songs, 6:40 of 60:00 wished\n\nstart soft\n"), "{text}");
        assert!(text.contains(" 1    0:00  A - One   124 BPM  8A   then blend over 16 bars from bar 49\n"), "{text}");
        assert!(text.contains(" 2    3:05  B - Two   126 BPM  9A\n"), "the last song has no way on: {text}");
    }

    #[test]
    fn a_join_written_in_the_older_four_words_is_still_read() {
        let j = read_join("loop_out 56 0 16").unwrap();
        assert_eq!(j, Join::new(56, 0, 16, Style::LoopOut));
        assert_eq!(
            read_join("bass_swap 8 0 16 j 1 h").map(|j| (j.style, j.tempo, j.shift, j.hand)),
            Some((Style::BassSwap, Tempo::Jump, 1, true))
        );
    }

    #[test]
    fn pasted_settings_keep_each_joins_own_points() {
        let p = pool();
        let (mut s, i) = made(&p, 4);
        s.plan(i, 0, Join::new(40, 4, 8, Style::Blend));
        s.plan(i, 1, Join::new(30, 2, 4, Style::Cut));
        let from = Join { tempo: Tempo::Jump, ..Join::new(0, 0, 32, Style::FilterSweep) };
        assert_eq!(s.paste(i, &[0, 1, 3], from, &p), 2, "the last song has no join after it");
        let (a, b) = (s.sets[i].songs[0].join.unwrap(), s.sets[i].songs[1].join.unwrap());
        assert_eq!(
            (a.out_bar, a.in_bar, a.style, a.bars, a.tempo, a.hand),
            (40, 4, Style::FilterSweep, 32, Tempo::Jump, true)
        );
        assert_eq!((b.out_bar, b.in_bar, b.style), (30, 2, Style::FilterSweep));
        assert!(s.undo() && s.sets[i].songs[0].join.unwrap().style == Style::Blend, "one step");
    }

    #[test]
    fn sets_survive_the_disk_and_m3u8_and_a_moved_file() {
        let p = pool();
        let (mut s, i) = made(&p, 3);
        s.edit(i, "two lines\nof notes", 45, Shape::Drawn(vec![20, 80, 40]));
        s.pin(i, 2, true);
        s.plan(i, 0, Join::new(56, 0, 16, Style::LoopOut));
        let mut drawn = Join { tempo: Tempo::Keep, shift: -2, hand: true, ..Join::new(40, 8, 8, Style::StemSwap) };
        let mut c = Curves::of(Style::StemSwap);
        c.pts[0][1] = [0, 10, 20, 30, 100];
        c.bend[0] = chem::Bend::Step;
        drawn.curves = Some(c);
        s.plan(i, 1, drawn);
        let back = read(&write(&s.sets));
        assert_eq!(back, s.sets);
        let m = from_m3u8(&to_m3u8(&s.sets[i], |_| 200.0));
        assert_eq!(m, s.sets[i]);
        // Moved: the path no longer matches, the artist and title still do.
        let mut moved = s.sets[i].songs[1].clone();
        moved.path = "/elsewhere/x.mp3".into();
        assert_eq!(find(&moved, &p), find(&s.sets[i].songs[1], &p));
        assert!(find(&moved, &p).is_some());
    }
}
