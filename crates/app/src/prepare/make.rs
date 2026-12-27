//! Sets and playlists made from a few words: the words read by rules over moods, lengths, shapes and the
//! library's own genres and artists, then songs chosen along the energy shape by chemistry, Flow's learnt
//! transitions and taste, each with its reason. Places no owned song fits are left as songs to find online.

use super::chem::{self, Curve, key_move, tempo};
use super::set::{Pick, Shape};
use crate::flow::sequence;
use crate::library::fold;

/// What the library knows of a pooled song beyond its map: genre, tags, liked, plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub genre: String,
    pub tags: Vec<String>,
    pub liked: bool,
    pub plays: u32,
}

/// Words that set the energy, the shape or the brightness, and what each does.
const MOODS: [(&str, f32, Option<Shape>, f32); 16] = [
    ("chill", -0.3, Some(Shape::CoolDown), 0.0),
    ("sunset", -0.2, Some(Shape::CoolDown), 0.1),
    ("lounge", -0.3, None, 0.0),
    ("relaxed", -0.3, None, 0.0),
    ("dinner", -0.35, None, 0.0),
    ("warm", -0.1, Some(Shape::WarmUp), 0.0),
    ("party", 0.15, Some(Shape::Journey), 0.1),
    ("peak", 0.2, Some(Shape::Peak), 0.0),
    ("banger", 0.25, Some(Shape::Peak), 0.0),
    ("bangers", 0.25, Some(Shape::Peak), 0.0),
    ("club", 0.15, Some(Shape::Journey), 0.0),
    ("dark", 0.0, None, -0.35),
    ("darker", 0.0, None, -0.35),
    ("happy", 0.05, None, 0.3),
    ("brighter", 0.0, None, 0.3),
    ("morning", -0.2, Some(Shape::WarmUp), 0.2),
];

/// A set or playlist as asked: every field read from the words, then changed by the chips.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub words: String,
    /// Minutes wished; for a playlist without a length, its song count is [`LIST`].
    pub minutes: u32,
    pub shape: Shape,
    /// Energy moved up or down from the shape, and brightness wished (-1 dark to 1 bright).
    pub lift: f32,
    pub bright: f32,
    pub bpm: Option<(f32, f32)>,
    /// Only joins whose keys mix well.
    pub strict: bool,
    /// Genre or tag words every song must have, and those leaned to, folded; artists wanted and fewer of.
    pub likes: Vec<String>,
    pub lean: Vec<String>,
    pub artists: Vec<String>,
    pub fewer: Vec<String>,
    /// Songs of the pool the set is built around: must be in it, or what it should sound like.
    pub must: Vec<usize>,
    pub like: Vec<usize>,
    pub sung: Option<bool>,
}

/// Songs in a playlist asked without a length.
pub const LIST: usize = 30;
/// The length a set asked without one gets, in minutes.
pub const SET_MINUTES: u32 = 60;
/// What a song adds to a set's length: a song's typical time less the overlap of a join.
const SONG_SECS: f64 = 210.0;
const OVERLAP: f64 = 30.0;

impl Default for Ask {
    fn default() -> Self {
        Ask {
            words: String::new(),
            minutes: SET_MINUTES,
            shape: Shape::Journey,
            lift: 0.0,
            bright: 0.0,
            bpm: None,
            strict: false,
            likes: Vec::new(),
            lean: Vec::new(),
            artists: Vec::new(),
            fewer: Vec::new(),
            must: Vec::new(),
            like: Vec::new(),
            sung: None,
        }
    }
}

/// A length in the words: `2h`, `90 min`, `1.5 hours`, `1h30`; minutes.
fn length(w: &[String], i: usize) -> Option<u32> {
    let t = w[i].as_str();
    let unit = |u: &str| match u {
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(60.0),
        "m" | "min" | "mins" | "minute" | "minutes" => Some(1.0),
        _ => None,
    };
    let split = t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len());
    let n: f32 = t[..split].parse().ok()?;
    let rest = &t[split..];
    let (per, extra) = if rest.is_empty() {
        (unit(w.get(i + 1)?.as_str())?, 0.0)
    } else if let Some(m) = rest.strip_prefix('h').filter(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_digit())) {
        (60.0, m.parse().unwrap_or(0.0))
    } else {
        (unit(rest)?, 0.0)
    };
    let mins = n * per + extra;
    (5.0..=600.0).contains(&mins).then_some(mins.round() as u32)
}

/// A tempo range: `120-128`, `120-128bpm`, `124 bpm`, `bpm 124`.
fn tempos(w: &[String], i: usize) -> Option<(f32, f32)> {
    let t = w[i].trim_end_matches("bpm");
    if let Some((a, b)) = t.split_once('-') {
        let (a, b): (f32, f32) = (a.parse().ok()?, b.parse().ok()?);
        return (a >= 50.0 && b <= 220.0 && a < b).then_some((a, b));
    }
    let n: f32 = t.parse().ok()?;
    let said = w[i].ends_with("bpm") || w.get(i + 1).is_some_and(|x| x == "bpm") || (i > 0 && w[i - 1] == "bpm");
    (said && (50.0..=220.0).contains(&n)).then_some((n - 3.0, n + 3.0))
}

/// A shape peaking at a share of the way through: up from a warm start, down after.
fn peak_at(x: f32) -> Shape {
    let x = x.clamp(0.1, 0.95);
    Shape::Drawn(
        (0..9)
            .map(|k| {
                let t = k as f32 / 8.0;
                let v = if t <= x { 35.0 + 55.0 * t / x } else { 90.0 - 40.0 * (t - x) / (1.0 - x) };
                v.round() as u8
            })
            .collect(),
    )
}

/// The words read into an ask. `names` are the library's genres and tags and `artists` its artists; a word
/// matching one is wanted. Words not understood are kept as genre words only when the library has them.
pub fn read(words: &str, names: &[String], artists: &[String]) -> Ask {
    let mut a = Ask { words: words.trim().to_string(), ..Ask::default() };
    let text = words.to_lowercase().replace(',', " ");
    let w: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    let mut peak_mins = None;
    for i in 0..w.len() {
        if let Some(m) = length(&w, i) {
            if i >= 2 && w[i - 1] == "at" && w[i - 2] == "peak" {
                peak_mins = Some(m);
            } else {
                a.minutes = m;
            }
        }
        if let Some(b) = tempos(&w, i) {
            a.bpm = Some(b);
        }
        let word = w[i].as_str();
        if let Some(m) = MOODS.iter().find(|m| m.0 == word) {
            a.lift += m.1;
            a.bright += m.3;
            if let Some(sh) = &m.2 {
                a.shape = sh.clone();
            }
        }
        match word {
            "vocal" | "vocals" | "singalong" => a.sung = Some(true),
            "instrumental" => a.sung = Some(false),
            "harmonic" | "strict" => a.strict = true,
            "journey" => a.shape = Shape::Journey,
            "cooldown" => a.shape = Shape::CoolDown,
            "warmup" => a.shape = Shape::WarmUp,
            _ => {}
        }
    }
    if let Some(p) = peak_mins {
        a.shape = peak_at(p as f32 / a.minutes.max(1) as f32);
    }
    let padded = format!(" {} ", fold(words).split_whitespace().collect::<Vec<_>>().join(" "));
    for n in names {
        let f = fold(n);
        if f.len() >= 3 && padded.contains(&format!(" {f} ")) && !a.likes.contains(&f) {
            a.likes.push(f);
        }
    }
    for n in artists {
        let f = fold(n);
        if f.len() >= 3 && padded.contains(&format!(" {f} ")) && !a.artists.contains(&f) {
            a.artists.push(f);
        }
    }
    a.lift = a.lift.clamp(-0.45, 0.35);
    a.bright = a.bright.clamp(-1.0, 1.0);
    a
}

/// A place of a made set: the pool's song chosen and why, or a song to find online when none fitted.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub pick: Option<usize>,
    pub locked: bool,
    pub why: String,
    /// What to search for online in a place no owned song fits.
    pub wish: Option<String>,
}

/// What a place is asked for beyond the ask: more energy, a voice, or anything but what it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Want {
    pub lift: f32,
    pub sung: bool,
    pub not: Option<usize>,
}

/// The library as the maker sees it: the pool, what is known of each song, and Flow's learnt state.
#[derive(Debug)]
pub struct Library<'a> {
    pub pool: &'a [Pick],
    pub known: &'a [Known],
    pub learnt: Option<&'a sequence::State>,
}

impl Library<'_> {
    fn known(&self, i: usize) -> Option<&Known> {
        self.known.get(i)
    }

    /// The first of `words` song `i`'s genre or tags hold.
    fn of(&self, words: &[String], i: usize) -> Option<String> {
        let k = self.known(i)?;
        let g = fold(&k.genre);
        words.iter().find(|l| g.contains(l.as_str()) || k.tags.iter().any(|t| fold(t) == **l)).cloned()
    }

    fn liked(&self, ask: &Ask, i: usize) -> Option<String> {
        self.of(&ask.likes, i)
    }

    fn artist(&self, i: usize) -> String {
        fold(&self.pool[i].song.artist)
    }
}

/// How many places a set of `minutes` has; a playlist without a length has [`LIST`].
pub fn places(ask: &Ask) -> usize {
    if ask.minutes == 0 {
        return LIST;
    }
    ((f64::from(ask.minutes) * 60.0 - OVERLAP) / (SONG_SECS - OVERLAP)).round().max(2.0) as usize
}

/// The energy wished at place `k` of `n`.
fn wished(ask: &Ask, k: usize, n: usize, want: Want) -> f32 {
    (ask.shape.at(k as f32 / (n.max(2) - 1) as f32) + ask.lift + want.lift).clamp(0.05, 1.0)
}

/// The words a place no owned song fits is searched for online by.
fn wish_words(ask: &Ask, energy: f32, bpm: Option<f32>) -> String {
    let mut w: Vec<String> = ask.likes.iter().chain(&ask.artists).take(2).cloned().collect();
    w.push(if energy > 0.66 {
        "dance".into()
    } else if energy < 0.4 {
        "chill".into()
    } else {
        "groove".into()
    });
    if let Some(b) = bpm.filter(|b| *b > 0.0) {
        w.push(format!("{b:.0} bpm"));
    }
    w.join(" ")
}

/// The song best for place `k`: each free song scored by the join from the song before, Flow's learnt view
/// of it, the energy wished, the words asked and taste; None when nothing passes the hard limits.
fn choose(
    lib: &Library,
    ask: &Ask,
    order: &[Option<usize>],
    k: usize,
    want: Want,
    salt: u64,
) -> (Option<(usize, String)>, f32) {
    let n = order.len();
    let e = wished(ask, k, n, want);
    let before = order[..k].iter().rev().find_map(|x| *x);
    let used: Vec<usize> = order.iter().flatten().copied().collect();
    let near: Vec<String> =
        order[k.saturating_sub(3)..(k + 4).min(n)].iter().flatten().map(|&j| lib.artist(j)).collect();
    let curve = if k + 1 < n && wished(ask, k + 1, n, want) > e + 0.02 { Curve::Rising } else { Curve::Hold };
    let flow = |a: usize, b: usize| {
        lib.learnt.map(|st| {
            sequence::follows(st, &super::arrange::flow_song(&lib.pool[a]), &super::arrange::flow_song(&lib.pool[b]))
        })
    };
    let mut best: Option<(f32, usize)> = None;
    for (i, p) in lib.pool.iter().enumerate() {
        if used.contains(&i) || want.not == Some(i) {
            continue;
        }
        let t = &p.traits;
        if let Some((lo, hi)) = ask.bpm
            && !(lo..=hi).contains(&t.bpm)
            && !(lo..=hi).contains(&(t.bpm * 2.0))
            && !(lo..=hi).contains(&(t.bpm / 2.0))
        {
            continue;
        }
        let join = before.map(|b| (b, key_move(lib.pool[b].traits.key, t.key).1));
        if (ask.strict && join.is_some_and(|(_, m)| m < 0.8))
            || (!ask.likes.is_empty() && lib.liked(ask, i).is_none())
            || (want.sung && t.sung < 0.5)
        {
            continue;
        }
        let mut s = 1.2 * (1.0 - (t.energy - e).abs() * 2.5).max(-1.0);
        if let Some((b, _)) = join {
            s += 1.5 * chem::quick(&lib.pool[b].traits, t, curve) + 0.8 * flow(b, i).unwrap_or(0.5);
        }
        if lib.of(&ask.lean, i).is_some() {
            s += 1.0;
        }
        let who = lib.artist(i);
        if ask.artists.iter().any(|a| who.contains(a.as_str())) {
            s += 1.2;
        }
        if ask.fewer.contains(&who) {
            s -= 2.5;
        }
        s -= 0.9 * near.iter().filter(|a| **a == who).count() as f32;
        s -= 0.6 * (t.bright - (0.5 + ask.bright * 0.5)).abs() * ask.bright.abs().min(1.0) * 2.0;
        match (ask.sung == Some(true), ask.sung == Some(false)) {
            (true, _) => s += 1.5 * t.sung - 0.4,
            (_, true) => s -= 1.2 * t.sung,
            _ => {}
        }
        if !ask.like.is_empty() {
            let close = ask.like.iter().map(|&l| chem::quick(&lib.pool[l].traits, t, Curve::Hold)).fold(0.0, f32::max);
            s += 1.2 * close;
        }
        if let Some(kn) = lib.known(i) {
            s += if kn.liked { 0.35 } else { 0.0 } + (kn.plays.min(20) as f32 / 20.0) * 0.2;
        }
        // A little of the salt, so asking again offers other songs of near the same worth.
        let h = (i as u64 ^ salt).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
        s += (h % 1000) as f32 / 1000.0 * if salt == 0 { 0.0 } else { 0.6 };
        if best.is_none_or(|(b, _)| s > b) {
            best = Some((s, i));
        }
    }
    let Some((_, i)) = best else { return (None, e) };
    (Some((i, reason(lib, ask, before, i, e, want))), e)
}

/// Why a song is in its place, in a few plain words.
fn reason(lib: &Library, ask: &Ask, before: Option<usize>, i: usize, e: f32, want: Want) -> String {
    let t = &lib.pool[i].traits;
    let mut why: Vec<String> = Vec::new();
    if let Some(g) = lib.liked(ask, i).or_else(|| lib.of(&ask.lean, i)) {
        why.push(g);
    }
    let lvl = (t.energy * 10.0).round();
    why.push(if (t.energy - e).abs() < 0.12 {
        format!("energy {lvl:.0} fits here")
    } else {
        format!("energy {lvl:.0}")
    });
    if let Some(b) = before {
        let bt = &lib.pool[b].traits;
        let (name, m) = key_move(bt.key, t.key);
        if m >= 0.8 {
            why.push(name.to_string());
        }
        if tempo(bt.bpm, t.bpm).0 > 0.8 {
            why.push(format!("{:.0} BPM", t.bpm));
        }
        if let Some(st) = lib.learnt
            && sequence::follows(st, &super::arrange::flow_song(&lib.pool[b]), &super::arrange::flow_song(&lib.pool[i]))
                > 0.85
        {
            why.push("you let songs like it follow".into());
        }
    }
    if want.sung && t.sung > 0.5 {
        why.push("a vocal moment".into());
    }
    if lib.known(i).is_some_and(|k| k.liked) {
        why.push("liked".into());
    }
    why.join(", ")
}

/// A set or playlist made for the ask. Locked slots of `keep` stay where they are; the songs that must be in
/// go to the places whose wished energy is nearest theirs; `salt` 0 gives the best, others offer alternatives.
pub fn build(lib: &Library, ask: &Ask, keep: &[Slot], salt: u64) -> Vec<Slot> {
    let n = places(ask).max(ask.must.len());
    let mut order: Vec<Option<usize>> = vec![None; n];
    let mut locked = vec![false; n];
    for (k, s) in keep.iter().enumerate().filter(|(_, s)| s.locked) {
        let at = k.min(n - 1);
        order[at] = s.pick;
        locked[at] = true;
    }
    for &m in &ask.must {
        if m >= lib.pool.len() || order.contains(&Some(m)) {
            continue;
        }
        let e = lib.pool[m].traits.energy;
        let free = (0..n).filter(|&k| order[k].is_none());
        if let Some(k) = free.min_by(|&a, &b| {
            (wished(ask, a, n, Want::default()) - e).abs().total_cmp(&(wished(ask, b, n, Want::default()) - e).abs())
        }) {
            order[k] = Some(m);
            locked[k] = true;
        }
    }
    let mut out: Vec<Slot> = (0..n)
        .map(|k| Slot {
            pick: order[k],
            locked: locked[k],
            why: if locked[k] { "kept".into() } else { String::new() },
            wish: None,
        })
        .collect();
    for k in 0..n {
        if out[k].pick.is_some() {
            continue;
        }
        let (got, e) = choose(lib, ask, &order, k, Want::default(), salt);
        place(&mut out[k], &mut order[k], got, ask, e, lib, k);
    }
    out
}

fn place(
    slot: &mut Slot,
    at: &mut Option<usize>,
    got: Option<(usize, String)>,
    ask: &Ask,
    e: f32,
    lib: &Library,
    k: usize,
) {
    match got {
        Some((i, why)) => {
            *at = Some(i);
            *slot = Slot { pick: Some(i), locked: slot.locked, why, wish: None };
        }
        None => {
            let bpm = ask.bpm.map(|(a, b)| (a + b) * 0.5).or_else(|| lib.pool.first().map(|p| p.traits.bpm));
            *at = None;
            let words = wish_words(ask, e, bpm);
            *slot = Slot {
                pick: None,
                locked: false,
                why: format!("no owned song fits place {}", k + 1),
                wish: Some(words),
            };
        }
    }
}

/// A change asked with a chip.
#[derive(Clone, Debug, PartialEq)]
pub enum Tweak {
    /// More or less energy at and around a place.
    Energy(usize, f32),
    Swap(usize),
    Vocal(usize),
    Lock(usize),
    /// Fewer songs by an artist, more of a genre or tag (folded words).
    Fewer(String),
    More(String),
    /// The set longer or shorter by a quarter hour, or the whole thing again with other songs.
    Longer,
    Shorter,
    Again,
}

/// Applies a chip's change to the ask and the slots; locked slots stay as they are. `salt` varies the redo.
pub fn tweak(lib: &Library, ask: &mut Ask, slots: &mut Vec<Slot>, t: &Tweak, salt: u64) {
    let one = |slots: &mut Vec<Slot>, ask: &Ask, k: usize, want: Want| {
        if k >= slots.len() || slots[k].locked {
            return;
        }
        let mut order: Vec<Option<usize>> = slots.iter().map(|s| s.pick).collect();
        order[k] = None;
        let (got, e) = choose(lib, ask, &order, k, want, salt);
        place(&mut slots[k], &mut order[k], got, ask, e, lib, k);
    };
    match t {
        Tweak::Energy(k, by) => {
            let from = k.saturating_sub(1);
            for j in from..=(k + 1).min(slots.len().saturating_sub(1)) {
                let lift = if j == *k { *by } else { by * 0.5 };
                let not = slots.get(j).and_then(|s| s.pick);
                one(slots, ask, j, Want { lift, not, ..Want::default() });
            }
        }
        Tweak::Swap(k) => {
            let not = slots.get(*k).and_then(|s| s.pick);
            one(slots, ask, *k, Want { not, ..Want::default() });
        }
        Tweak::Vocal(k) => {
            let not = slots.get(*k).and_then(|s| s.pick);
            one(slots, ask, *k, Want { sung: true, not, ..Want::default() });
        }
        Tweak::Lock(k) => {
            if let Some(s) = slots.get_mut(*k) {
                s.locked = !s.locked;
            }
        }
        Tweak::Fewer(a) => {
            if !ask.fewer.contains(a) {
                ask.fewer.push(a.clone());
            }
            *slots = build(lib, ask, slots, salt);
        }
        Tweak::More(g) => {
            if !ask.lean.contains(g) && !ask.likes.contains(g) {
                ask.lean.push(g.clone());
            }
            *slots = build(lib, ask, slots, salt);
        }
        Tweak::Longer | Tweak::Shorter => {
            let step: i64 = if *t == Tweak::Longer { 15 } else { -15 };
            ask.minutes = (i64::from(ask.minutes.max(15)) + step).clamp(15, 600) as u32;
            *slots = build(lib, ask, slots, salt);
        }
        Tweak::Again => *slots = build(lib, ask, slots, salt.max(1)),
    }
}

/// The artist met most often among the slots, folded, when it is more than one song.
pub fn most_artist(lib: &Library, slots: &[Slot]) -> Option<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for i in slots.iter().filter_map(|s| s.pick) {
        let a = lib.artist(i);
        match seen.iter_mut().find(|x| x.0 == a) {
            Some(x) => x.1 += 1,
            None => seen.push((a, 1)),
        }
    }
    seen.into_iter().filter(|x| x.1 > 1 && !x.0.is_empty()).max_by_key(|x| x.1).map(|x| x.0)
}

/// The genres of the library, most songs first, as the chips offer them.
pub fn genres(known: &[Known]) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for g in known.iter().map(|k| k.genre.trim()).filter(|g| !g.is_empty()) {
        match seen.iter_mut().find(|x| x.0.eq_ignore_ascii_case(g)) {
            Some(x) => x.1 += 1,
            None => seen.push((g.to_string(), 1)),
        }
    }
    seen.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    seen.into_iter().map(|x| x.0).collect()
}

/// A playlist made the same way as a set, kept by its words and made again whenever the library changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Smart {
    pub name: String,
    pub words: String,
    /// A song the list is built around, by its file: "songs that mix well with" it.
    pub seed: Option<String>,
}

impl Smart {
    /// The ask the list is made from: its words over the library, a list's length, its seed.
    pub fn ask(&self, lib: &Library, names: &[String], artists: &[String]) -> Ask {
        let mut a = read(&self.words, names, artists);
        if !self.words.chars().any(|c| c.is_ascii_digit()) {
            a.minutes = 0;
        }
        if let Some(seed) = &self.seed
            && let Some(i) = lib.pool.iter().position(|p| p.song.path == *seed)
        {
            a.like.push(i);
            a.must.push(i);
        }
        a
    }
}

/// Lists made for the owner from what he plays and likes: his most played genre's bangers, a warm-up, and
/// songs that mix well with the song he plays most.
pub fn suggested(lib: &Library) -> Vec<Smart> {
    let mut out = Vec::new();
    let heard = |k: &Known| k.liked || k.plays > 0;
    let loved: Vec<Known> = lib.known.iter().filter(|k| heard(k)).cloned().collect();
    let top = genres(if loved.is_empty() { lib.known } else { &loved }).into_iter().next();
    if let Some(g) = &top {
        out.push(Smart { name: format!("Your {g} bangers"), words: format!("{g} bangers"), seed: None });
    }
    out.push(Smart {
        name: "Warm-up for tonight".into(),
        words: format!("warm up 1h {}", top.as_deref().unwrap_or("")).trim().to_string(),
        seed: None,
    });
    let most = (0..lib.pool.len().min(lib.known.len()))
        .filter(|&i| heard(&lib.known[i]))
        .max_by_key(|&i| (lib.known[i].plays, u8::from(lib.known[i].liked)));
    if let Some(i) = most.or(if lib.pool.is_empty() { None } else { Some(0) }) {
        let s = &lib.pool[i].song;
        out.push(Smart {
            name: format!("Mixes well with {}", s.title),
            words: String::new(),
            seed: Some(s.path.clone()),
        });
    }
    if lib.known.iter().any(|k| k.liked) {
        out.push(Smart { name: "Liked, chill".into(), words: "chill".into(), seed: None });
    }
    out
}

/// Smart lists kept as text: one per line, name, words and seed by tabs.
pub fn write_smart(lists: &[Smart]) -> String {
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    lists
        .iter()
        .map(|l| {
            format!("{}\t{}\t{}\n", clean(&l.name), clean(&l.words), l.seed.as_deref().map_or(String::new(), clean))
        })
        .collect()
}

pub fn read_smart(text: &str) -> Vec<Smart> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let name = f.next()?.trim();
            let words = f.next().unwrap_or("").trim();
            let seed = f.next().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            (!name.is_empty()).then(|| Smart { name: name.into(), words: words.into(), seed })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::chem::Traits;
    use crate::prepare::set::Song;
    use djsugar_engine::key::Key;

    fn lib(n: usize) -> (Vec<Pick>, Vec<Known>) {
        let pool = (0..n)
            .map(|i| Pick {
                song: Song::new(&format!("/m/{i}.mp3"), &format!("Artist {}", i % 5), &format!("Song {i}")),
                traits: Traits {
                    bpm: 118.0 + (i % 10) as f32,
                    key: Some(Key { tonic: (i % 12) as u8, minor: i % 2 == 0 }),
                    energy: (i % 10) as f32 / 10.0,
                    sung: if i % 3 == 0 { 0.9 } else { 0.1 },
                    ..Traits::default()
                },
                map: None,
                seconds: 200.0,
            })
            .collect();
        let known = (0..n)
            .map(|i| Known {
                genre: if i % 4 == 0 { "Greek".into() } else { "House".into() },
                liked: i % 7 == 0,
                plays: (i % 6) as u32,
                ..Known::default()
            })
            .collect();
        (pool, known)
    }

    fn names() -> Vec<String> {
        vec!["Greek".into(), "House".into()]
    }

    #[test]
    fn words_read_into_length_shape_mood_tempo_and_genre() {
        let a = read("Greek party 2h peak at 1h", &names(), &[]);
        assert_eq!(a.minutes, 120);
        assert_eq!(a.likes, vec!["greek".to_string()]);
        let Shape::Drawn(p) = &a.shape else { panic!("a drawn peak: {:?}", a.shape) };
        let top = p.iter().enumerate().max_by_key(|x| x.1).unwrap().0;
        assert_eq!(top, 4, "the peak half way, at 1h of 2h");
        let c = read("chill sunset 45 min", &names(), &[]);
        assert_eq!(c.minutes, 45);
        assert!(c.lift < -0.2 && c.shape == Shape::CoolDown);
        let d = read("darker 120-126 bpm vocal", &names(), &["Artist 3".into()]);
        assert_eq!(d.bpm, Some((120.0, 126.0)));
        assert!(d.bright < 0.0 && d.sung == Some(true));
        assert_eq!(read("1h30 house", &names(), &[]).minutes, 90);
        assert_eq!(read("artist 3 night", &names(), &["Artist 3".into()]).artists, vec!["artist 3".to_string()]);
    }

    #[test]
    fn a_set_follows_the_ask_with_reasons_and_tweaks_keep_locks() {
        let (pool, known) = lib(80);
        let l = Library { pool: &pool, known: &known, learnt: None };
        let mut ask = read("greek 30 min", &names(), &[]);
        let mut slots = build(&l, &ask, &[], 0);
        assert_eq!(slots.len(), places(&ask));
        assert!(slots.iter().all(|s| s.pick.is_some_and(|i| known[i].genre == "Greek")), "{slots:?}");
        assert!(slots.iter().all(|s| s.why.starts_with("greek")));
        let mut picks: Vec<usize> = slots.iter().filter_map(|s| s.pick).collect();
        picks.sort_unstable();
        picks.dedup();
        assert_eq!(picks.len(), slots.len(), "no song twice");
        tweak(&l, &mut ask, &mut slots, &Tweak::Lock(0), 0);
        let kept = slots[0].pick;
        tweak(&l, &mut ask, &mut slots, &Tweak::Longer, 3);
        assert_eq!(ask.minutes, 45);
        assert_eq!(slots[0].pick, kept, "a locked song stays");
        assert_eq!(slots.len(), places(&ask));
        let was = slots[2].pick;
        tweak(&l, &mut ask, &mut slots, &Tweak::Swap(2), 0);
        assert_ne!(slots[2].pick, was);
        tweak(&l, &mut ask, &mut slots, &Tweak::Vocal(3), 0);
        assert!(slots[3].pick.map_or(slots[3].wish.is_some(), |i| pool[i].traits.sung > 0.5), "a voice there");
        let was = slots[4].pick;
        tweak(&l, &mut ask, &mut slots, &Tweak::Energy(4, 0.3), 0);
        assert_ne!(slots[4].pick, was, "another song for more energy");
        let a = most_artist(&l, &slots).expect("a repeated artist");
        tweak(&l, &mut ask, &mut slots, &Tweak::Fewer(a.clone()), 0);
        tweak(&l, &mut ask, &mut slots, &Tweak::More("house".into()), 0);
        assert!(
            ask.lean.contains(&"house".to_string())
                && slots.iter().all(|s| s.pick.is_none_or(|i| known[i].genre == "Greek"))
        );
        let after =
            slots.iter().filter(|s| s.pick.is_some_and(|i| fold(&pool[i].song.artist) == a && !s.locked)).count();
        assert!(after <= 1, "fewer of {a}: {after}");
    }

    #[test]
    fn places_nothing_fits_are_left_to_find_online_and_must_songs_are_in() {
        let (pool, known) = lib(12);
        let l = Library { pool: &pool, known: &known, learnt: None };
        let ask = Ask { must: vec![5], ..read("greek 1h", &names(), &[]) };
        let slots = build(&l, &ask, &[], 0);
        assert!(slots.iter().any(|s| s.pick == Some(5) && s.locked));
        let wish = slots.iter().find_map(|s| s.wish.clone()).expect("a song to find online");
        assert!(wish.contains("greek"), "{wish}");
    }

    #[test]
    fn suggestions_come_from_taste_and_smart_lists_keep() {
        let (pool, known) = lib(40);
        let l = Library { pool: &pool, known: &known, learnt: None };
        let s = suggested(&l);
        assert!(s.iter().any(|x| x.name.ends_with("bangers")));
        assert!(s.iter().any(|x| x.seed.is_some()));
        assert_eq!(read_smart(&write_smart(&s)), s);
        let seeded = s.iter().find(|x| x.seed.is_some()).unwrap();
        let ask = seeded.ask(&l, &names(), &[]);
        assert_eq!(places(&ask), LIST);
        let made = build(&l, &ask, &[], 0);
        assert_eq!(made.len(), LIST);
        assert_eq!(genres(&known)[0], "House");
    }
}
