//! Flow's set planner: from the seed song and the owner's taste it picks the songs to come, looking a few songs
//! ahead for a run that flows (tempo, key, an energy arc, variety). The scorer's weights start from priors and
//! learn from what the owner lets play and what he skips.

use super::audience::{self, Crowd};
use crate::prepare::chem::{key_move, tempo};
use djsugar_engine::key::Key;

/// The features a song is placed by for taste: tempo, energy, brightness, density, singing, dynamics.
const DIMS: usize = 6;
/// The features of one song following another; see [`pair`].
const F: usize = 23;
/// Starting weights per feature of [`pair`], moved by feedback: related songs, style (genre family, artist,
/// scene) and sound (embedding) lead, tempo is a soft second; then the audience's eight (audience.md).
const PRIOR: [f32; F] = [
    0.6, 0.8, 0.6, 0.9, 0.8, 3.0, 0.5, 0.3, -1.0, 0.4, -1.5, 0.3, -0.4, 0.5, 0.4, 0.6, 0.5, 0.3, 0.3, 0.4, 0.1, 2.0,
    1.5,
];
/// Priors from DJ craft, all moved by feedback: songs per block, set length in songs, where its deep dip is.
const BLOCK: f32 = 5.0;
const SET: f32 = 20.0;
const DIP_AT: f32 = 0.6;
/// How fast the weights follow feedback.
const RATE: f32 = 0.05;
/// Songs kept per step of the lookahead, and the candidates it chooses among.
const BEAM: usize = 8;
const SHORTLIST: usize = 120;
/// How much the learned selector's log share counts against the rule scores.
const LEARNT: f32 = 0.5;
/// A play's weight in the taste halves over this many days.
const HALF_LIFE: f32 = 30.0;

/// A song the planner may choose: its library key and what is known of its sound and of the owner's use of it.
#[derive(Clone, Debug, Default)]
pub struct Song {
    pub key: String,
    pub artist: String,
    pub genre: String,
    pub bpm: f32,
    pub tone: Option<Key>,
    pub energy: f32,
    pub bright: f32,
    pub dense: f32,
    pub sung: f32,
    pub dynamic: f32,
    /// Liked, or on one of the owner's playlists.
    pub liked: bool,
    pub listed: bool,
    pub plays: u32,
    pub skips: u32,
    /// Days since it was last played, if ever.
    pub age: Option<f32>,
    /// Keys of songs it was linked to by hand, played after, or found related to online.
    pub related: Vec<String>,
    /// What the charts and its lyrics and form say of it, see [`audience::A`].
    pub crowd: Crowd,
    /// The song it is, whatever the file: its title and artist as they sound, its ISRC and length (0 unknown),
    /// and whether it is another cut (live, sped up), see [`crate::related::a_cut`].
    pub title: String,
    pub who: String,
    pub isrc: String,
    pub secs: f32,
    pub cut: bool,
    /// Its genre family ([`family`]) from its tags, the Greek table or the owner's genre, and its embedding.
    pub family: Option<&'static str>,
    pub sound: Option<super::perceive::Embedding>,
}

impl Song {
    fn vec(&self) -> [f32; DIMS] {
        // Tempo folded into one octave so half and double time sit together.
        let mut b = self.bpm.max(1.0);
        while b > 160.0 {
            b /= 2.0;
        }
        while b < 80.0 {
            b *= 2.0;
        }
        [(b - 80.0) / 80.0, self.energy, self.bright, self.dense, self.sung, self.dynamic]
    }

    /// The same song in another file or source, or a remix or edit of it: one ISRC, or one title by one
    /// artist (a channel's name may hold the artist's), or one title at one length.
    pub fn same(&self, o: &Song) -> bool {
        if !self.isrc.is_empty() && self.isrc == o.isrc {
            return true;
        }
        if self.title.is_empty() || self.title != o.title {
            return false;
        }
        let (a, b) = (self.who.as_str(), o.who.as_str());
        let named = !a.is_empty() && !b.is_empty() && (a.contains(b) || b.contains(a));
        named || (self.secs > 0.0 && o.secs > 0.0 && (self.secs - o.secs).abs() <= 3.0)
    }
}

/// The family a genre tag is of, so drum and bass and nu-disco never pass as one; None for one not known.
pub fn family(tag: &str) -> Option<&'static str> {
    const FAMILIES: [(&str, &[&str]); 9] = [
        ("dnb", &["drum and bass", "drum & bass", "drum n bass", "dnb", "jungle", "liquid", "neurofunk"]),
        ("rap", &["rap", "hip hop", "hiphop", "hip-hop", "trap", "drill", "grime"]),
        ("latin", &["reggaeton", "latin", "dancehall", "reggae"]),
        ("dance", &["house", "disco", "techno", "dance", "edm", "trance", "club", "garage"]),
        ("bass", &["dubstep", "bass music", "riddim"]),
        ("greek", &["rebetiko", "laiko", "entexno", "entechno", "kapsoura", "folk", "greek"]),
        ("rnb", &["r&b", "rnb", "soul", "funk"]),
        ("rock", &["rock", "metal", "punk", "indie"]),
        ("pop", &["pop"]),
    ];
    let t = tag.to_lowercase();
    FAMILIES.iter().find(|(_, words)| words.iter().any(|w| t.contains(w))).map(|f| f.0)
}

/// How much `b` is of `a`'s style, -1 to 1: one artist 1, else the mean of its genre family (one or another)
/// and the radios' scene where those are known; 0 where nothing is.
fn style(st: &State, a: &Song, b: &Song) -> f32 {
    if !a.who.is_empty() && a.who == b.who {
        return 1.0;
    }
    let fam = a.family.zip(b.family).map(|(x, y)| if x == y { 1.0 } else { -1.0 });
    let scene = st.scenes.knows(&a.who).then(|| 2.0 * st.scenes.fit(&a.who, &b.who) - 1.0);
    let known: Vec<f32> = fam.into_iter().chain(scene).collect();
    if known.is_empty() { 0.0 } else { known.iter().sum::<f32>() / known.len() as f32 }
}

/// The tempo fit; half or double time counts only within one genre family (a 170 drum and bass song and an
/// 85 rap one are not a match), else only the tempos as read.
fn tempo_fit(a: &Song, b: &Song) -> f32 {
    let (m, _, half) = tempo(a.bpm, b.bpm);
    if !half || (a.family.is_some() && a.family == b.family) {
        return m;
    }
    (((10.0 - (a.bpm / b.bpm - 1.0).abs() * 100.0) / 8.0).clamp(0.0, 1.0)).min(m)
}

/// How near `b` sounds to `a`, -1 to 1 by the share of random pairs of its model it beats; 0 where either is
/// not heard, they were heard by different models, or that model's random pairs are not known.
fn sound(st: &State, a: &Song, b: &Song) -> f32 {
    let (Some(x), Some(y)) = (a.sound.as_ref(), b.sound.as_ref()) else { return 0.0 };
    if x.model != y.model || x.values.len() != y.values.len() || x.values.is_empty() {
        return 0.0;
    }
    let fit = if x.model == super::perceive::Model::Sugar {
        super::embed::fit(&x.values, &y.values)
    } else {
        let Some((_, q)) = st.calib.iter().find(|c| c.0 == x.model) else { return 0.0 };
        super::embed::fit_on(q, &x.values, &y.values)
    };
    2.0 * fit - 1.0
}

/// Sets each pool song's embedding by `of` (they come in as songs are heard) and each other model's random
/// pairs from the pool.
pub fn hear(st: &mut State, of: impl Fn(&str) -> Option<super::perceive::Embedding>) {
    st.pool.iter_mut().for_each(|s| s.sound = of(&s.key));
    let mut models: Vec<super::perceive::Model> =
        st.pool.iter().filter_map(|s| s.sound.as_ref()).map(|e| e.model).collect();
    models.sort_by_key(|m| m.name());
    models.dedup();
    st.calib = models
        .into_iter()
        .filter(|&m| m != super::perceive::Model::Sugar)
        .filter_map(|m| {
            let v: Vec<&[f32]> =
                st.pool.iter().filter_map(|s| s.sound.as_ref()).filter(|e| e.model == m).map(|e| &*e.values).collect();
            Some((m, super::embed::calibrate(&v)?))
        })
        .collect();
}

/// A song chosen: its key, its score, and whether it is only a hint to fetch ahead rather than the next song.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub key: String,
    pub score: f32,
    pub prefetch: bool,
}

/// The planner's memory across picks.
#[derive(Clone, Debug)]
pub struct State {
    pub pool: Vec<Song>,
    seed: Option<[f32; DIMS]>,
    /// The songs of this set so far, the newest last, and the energy the set started at.
    set: Vec<usize>,
    start: f32,
    modes: Vec<([f32; DIMS], f32)>,
    weights: [f32; F],
    /// How far the energy rises over the lookahead; learnt like the weights.
    lift: f32,
    block: f32,
    dip_at: f32,
    /// The features each pick was chosen by, for its feedback.
    chosen: Vec<(String, [f32; F])>,
    /// The set's state as the audience reads it, set before each choice; see [`audience::state`].
    pub room: [f32; audience::Z],
    /// Which artists the radios offer together, set before each choice.
    pub scenes: super::station::Scenes,
    /// The random pairs' cosines of each model but DJ Sugar's (whose are fixed), from the pool; see [`hear`].
    calib: Vec<(super::perceive::Model, Vec<f32>)>,
}

impl Default for State {
    fn default() -> Self {
        State {
            pool: Vec::new(),
            seed: None,
            set: Vec::new(),
            start: 0.5,
            modes: Vec::new(),
            weights: PRIOR,
            lift: 0.15,
            block: BLOCK,
            dip_at: DIP_AT,
            chosen: Vec::new(),
            room: [0.0; audience::Z],
            scenes: Default::default(),
            calib: Vec::new(),
        }
    }
}

fn dist(a: &[f32; DIMS], b: &[f32; DIMS]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}

/// How much a song counts for the owner's taste: likes and lists most, plays fading with age, skips against.
fn taste_weight(s: &Song) -> f32 {
    let recent = s.age.map_or(0.0, |d| 0.5f32.powf(d / HALF_LIFE));
    let w = if s.liked { 1.0 } else { 0.0 } + if s.listed { 0.6 } else { 0.0 } + recent * (s.plays as f32).sqrt() * 0.5;
    w - 0.3 * s.skips as f32
}

/// The owner's taste as a few weighted modes: a weighted k-means over the songs he favours, 3 to 8 of them.
pub fn modes(pool: &[Song]) -> Vec<([f32; DIMS], f32)> {
    let liked: Vec<([f32; DIMS], f32)> =
        pool.iter().map(|s| (s.vec(), taste_weight(s))).filter(|v| v.1 > 0.0).collect();
    if liked.is_empty() {
        return Vec::new();
    }
    let k = ((liked.len() as f32 / 2.0).sqrt() as usize).clamp(3, 8).min(liked.len());
    // Farthest-first starts, then a few rounds of weighted means.
    let mut centres = vec![liked[0].0];
    while centres.len() < k {
        let far = liked
            .iter()
            .max_by(|a, b| {
                let d = |v: &[f32; DIMS]| centres.iter().map(|c| dist(c, v)).fold(f32::MAX, f32::min);
                d(&a.0).total_cmp(&d(&b.0))
            })
            .map_or(liked[0].0, |v| v.0);
        centres.push(far);
    }
    let mut mass = vec![0.0f32; k];
    for _ in 0..8 {
        let mut sum = vec![[0.0; DIMS]; k];
        mass.iter_mut().for_each(|m| *m = 0.0);
        for (v, w) in &liked {
            let c = (0..k).min_by(|&a, &b| dist(&centres[a], v).total_cmp(&dist(&centres[b], v))).unwrap_or(0);
            for (s, x) in sum[c].iter_mut().zip(v) {
                *s += x * w;
            }
            mass[c] += w;
        }
        for ((c, s), m) in centres.iter_mut().zip(&sum).zip(&mass) {
            if *m > 0.0 {
                *c = s.map(|x| x / m);
            }
        }
    }
    let total: f32 = mass.iter().sum();
    centres.into_iter().zip(mass).filter(|m| m.1 > 0.0).map(|(c, m)| (c, m / total)).collect()
}

/// The features of song `b` following `a` at `depth` songs into the lookahead, with `gap` songs since the
/// same artist last played (None if not in the set) and `streak` songs in a row of its genre.
fn pair(st: &State, a: &Song, b: &Song, depth: usize, gap: Option<usize>, streak: usize) -> [f32; F] {
    let (va, vb) = (a.vec(), b.vec());
    // Peaks and dips a block long, with a deeper dip some way in, rather than a steady climb.
    let pos = (st.set.len() + depth) as f32;
    let wave = (std::f32::consts::TAU * pos / (2.0 * st.block)).sin();
    let dip = (-((pos / SET - st.dip_at) * 8.0).powi(2)).exp();
    let target = (st.start + st.lift * wave - 1.5 * st.lift * dip).clamp(0.05, 1.0);
    let big = (f32::from(b.liked) + (b.plays as f32).sqrt() / 4.0).min(1.0) * b.energy;
    let taste = st.modes.iter().map(|(c, w)| w.sqrt() * (-4.0 * dist(c, &vb)).exp()).fold(0.0, f32::max);
    // The seed's pull fades the further the set goes, so its genre and mood may drift.
    let seed = st.seed.map_or(0.0, |s| (-3.0 * dist(&s, &vb)).exp() * 0.85f32.powi((st.set.len() + depth) as i32));
    let related = a.related.contains(&b.key) || b.related.contains(&a.key);
    let (c, r) = (&b.crowd, &st.room);
    [
        tempo_fit(a, b),
        key_move(a.tone, b.tone).1,
        1.0 - ((b.energy - target).abs() * 2.0).min(1.0),
        taste,
        seed,
        f32::from(related),
        f32::from(b.liked) + 0.6 * f32::from(b.listed),
        1.0 / (1.0 + b.plays as f32 * b.age.map_or(0.0, |d| 0.5f32.powf(d / 7.0))),
        b.skips as f32 / (b.plays + b.skips + 1) as f32,
        1.0 - (va[2] - vb[2]).abs() - (va[4] - vb[4]).abs(),
        gap.map_or(0.0, |g| (-(g as f32) / 3.0).exp()),
        // Genres rotate in blocks: a run of one is kept up to about a block, then turned from.
        if b.genre.is_empty() {
            0.0
        } else if (streak as f32) < st.block {
            streak as f32 / st.block
        } else {
            -1.0
        },
        // The biggest songs held back early in the set.
        big * (1.0 - pos / (SET * 0.4)).max(0.0),
        c[audience::TREND] + 0.3 * c[audience::PEAK],
        c[audience::RISING],
        c[audience::FAMOUS] * (r[2] + depth as f32 / 6.0).min(1.0),
        c[audience::FAMOUS] * (-r[3]).max(0.0),
        c[audience::THROWBACK] * r[4],
        c[audience::SING] * (0.7 + 0.3 * c[audience::HOOK]) * c[audience::KNOWN].max(c[audience::OWNER]) * r[0],
        c[audience::HYPE] * r[1],
        // Unknown to the owner and the charts: what the learnt weight of trying new songs applies to.
        f32::from(u8::from(c[audience::OWNER] == 0.0 && c[audience::KNOWN] < 0.2)) * (0.5 + 0.5 * r[3].max(0.0)),
        style(st, a, b),
        sound(st, a, b),
    ]
}

fn dot(w: &[f32; F], f: &[f32; F]) -> f32 {
    w.iter().zip(f).map(|(a, b)| a * b).sum()
}

/// How well `b` follows `a` by the weights learnt from the owner's plays and skips, 0 to 1.
pub fn follows(st: &State, a: &Song, b: &Song) -> f32 {
    1.0 / (1.0 + (-dot(&st.weights, &pair(st, a, b, 0, None, 0))).exp())
}

/// Starts the set over from `song`: the song playing when Flow is switched on, or one the owner picked.
pub fn reseed(st: &mut State, song: &str) {
    st.set.clear();
    st.modes = modes(&st.pool);
    match st.pool.iter().position(|s| s.key == song) {
        Some(i) => {
            st.seed = Some(st.pool[i].vec());
            st.start = st.pool[i].energy;
            st.set.push(i);
        }
        None => st.seed = None,
    }
}

/// How a song chosen went: `heard` the part of it played, so a skip early teaches against how it was chosen.
pub fn feedback(st: &mut State, song: &str, heard: f32) {
    let Some(at) = st.chosen.iter().position(|c| c.0 == song) else { return };
    let (_, f) = st.chosen.remove(at);
    let y = if heard >= 0.8 {
        1.0
    } else if heard < 0.25 {
        0.0
    } else {
        return;
    };
    let p = 1.0 / (1.0 + (-dot(&st.weights, &f)).exp());
    for (w, x) in st.weights.iter_mut().zip(f) {
        *w += RATE * (y - p) * x;
    }
    // An energy step kept to the end says the arc may rise more; one skipped, less.
    st.lift = (st.lift + RATE * (y - 0.5) * (f[2] - 0.5)).clamp(0.0, 0.4);
    // A genre run skipped late says blocks run shorter; kept, longer.
    st.block = (st.block + (y - 0.5) * f[11].signum() * 0.2).clamp(2.0, 10.0);
    st.dip_at = (st.dip_at + RATE * (y - 0.5) * (f[2] - 0.5)).clamp(0.3, 0.85);
}

/// The next `n` songs, the first to play and the rest hints to fetch ahead, from a lookahead of 4 to 8 songs;
/// `skip` are keys not to choose (the queue, songs just heard).
pub fn next_songs(st: &mut State, n: usize, skip: &[String]) -> Vec<Pick> {
    let Some(&last) = st.set.last() else { return Vec::new() };
    // Not the songs played, playing or skipped, nor another file, remix or edit of one; another cut (live, sped
    // up) only after one, as for the songs picked for the listener.
    let heard: Vec<usize> =
        st.set.iter().copied().chain((0..st.pool.len()).filter(|&i| skip.contains(&st.pool[i].key))).collect();
    let titles: std::collections::HashSet<&str> = heard
        .iter()
        .flat_map(|&j| [st.pool[j].title.as_str(), st.pool[j].isrc.as_str()])
        .filter(|t| !t.is_empty())
        .collect();
    let cuts_too = st.pool[last].cut;
    let taken = |i: usize| {
        let s = &st.pool[i];
        (s.cut && !cuts_too)
            || heard.contains(&i)
            || ((titles.contains(s.title.as_str()) || titles.contains(s.isrc.as_str()))
                && heard.iter().any(|&j| s.same(&st.pool[j])))
    };
    // Retrieval: the songs that best follow the last one alone, then the lookahead runs over those.
    let mut short: Vec<(f32, usize)> = (0..st.pool.len())
        .filter(|&i| !taken(i))
        .map(|i| (dot(&st.weights, &pair(st, &st.pool[last], &st.pool[i], 0, None, 0)), i))
        .collect();
    short.sort_by(|a, b| b.0.total_cmp(&a.0));
    short.truncate(SHORTLIST);
    let w = &st.weights;
    let parts: Vec<String> = short
        .iter()
        .take(4)
        .map(|&(score, i)| {
            let f = pair(st, &st.pool[last], &st.pool[i], 0, None, 0);
            let (r, y, t, e) = (w[5] * f[5], w[21] * f[21], w[0] * f[0], w[22] * f[22]);
            format!("{} {score:.2} (related {r:.2}, style {y:.2}, tempo {t:.2}, embed {e:.2})", st.pool[i].key)
        })
        .collect();
    crate::log::note(&format!("flow set: best after {}: {}", st.pool[last].key, parts.join("; ")));
    // The learned selector's log share of each shortlisted song coming next, added to the first step.
    let recent: Vec<&Song> = st.set.iter().rev().map(|&i| &st.pool[i]).collect();
    let cands: Vec<&Song> = short.iter().map(|&(_, i)| &st.pool[i]).collect();
    let learnt = super::select::next(&recent, &st.pool[last].genre, &cands).unwrap_or_default();
    let depth = n.clamp(4, 8).min(short.len());
    let mut beams: Vec<(f32, Vec<usize>)> = vec![(0.0, Vec::new())];
    for step in 0..depth {
        let mut grown = Vec::new();
        for (score, path) in &beams {
            let prev = path.last().copied().unwrap_or(last);
            let run: Vec<usize> = st.set.iter().chain(path).copied().collect();
            for &(_, c) in &short {
                if path.iter().any(|&p| p == c || st.pool[p].same(&st.pool[c])) {
                    continue;
                }
                let (song, back) = (&st.pool[c], run.iter().rev());
                let gap = back.clone().position(|&r| st.pool[r].artist == song.artist && !song.artist.is_empty());
                let streak = back.take_while(|&&r| st.pool[r].genre == song.genre).count();
                let f = pair(st, &st.pool[prev], song, step, gap, streak);
                let mut p = path.clone();
                p.push(c);
                let boost =
                    if step == 0 { short.iter().position(|s| s.1 == c).and_then(|k| learnt.get(k)) } else { None };
                grown.push((score + dot(&st.weights, &f) + LEARNT * boost.copied().unwrap_or(0.0), p));
            }
        }
        grown.sort_by(|a, b| b.0.total_cmp(&a.0));
        grown.truncate(BEAM);
        if grown.is_empty() {
            break;
        }
        beams = grown;
    }
    let Some((_, best)) = beams.into_iter().next() else { return Vec::new() };
    let mut picks = Vec::new();
    let mut prev = last;
    for (k, &c) in best.iter().take(n.max(1)).enumerate() {
        let f = pair(st, &st.pool[prev], &st.pool[c], k, None, 0);
        if k == 0 {
            st.chosen.push((st.pool[c].key.clone(), f));
            if st.chosen.len() > 16 {
                st.chosen.remove(0);
            }
        }
        picks.push(Pick { key: st.pool[c].key.clone(), score: dot(&st.weights, &f), prefetch: k > 0 });
        prev = c;
    }
    if let Some(first) = best.first() {
        st.set.push(*first);
    }
    picks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_heard_by_another_model_still_sound_near_or_far() {
        use super::super::perceive::{Embedding, Model};
        let e = |m, k: usize| {
            let mut v = vec![0.0f32; 8];
            v[k % 8] = 1.0;
            v[(k + 1) % 8] = 0.3;
            Embedding { model: m, values: v.into() }
        };
        let mut st =
            State { pool: (0..12).map(|i| song(&format!("s{i}"), "A", 120.0, 0.5)).collect(), ..State::default() };
        hear(&mut st, |k| {
            let i: usize = k[1..].parse().ok()?;
            Some(e(if i == 11 { Model::EffNetDiscogs } else { Model::Clap }, i / 2))
        });
        let (a, near, far, other) = (&st.pool[0], &st.pool[1], &st.pool[8], &st.pool[11]);
        assert!(sound(&st, a, near) > sound(&st, a, far), "same-model songs are told apart");
        assert!(sound(&st, a, near) > 0.0);
        assert_eq!(sound(&st, a, other), 0.0, "another model's embedding is not compared");
    }

    fn song(key: &str, artist: &str, bpm: f32, energy: f32) -> Song {
        Song { key: key.into(), artist: artist.into(), bpm, energy, bright: 0.5, ..Default::default() }
    }

    fn cut(key: &str, title: &str, who: &str, secs: f32) -> Song {
        let mut s = song(key, who, 124.0, 0.6);
        (s.title, s.who, s.secs) = (crate::related::song_key(title), crate::related::sound(who), secs);
        s.cut = crate::related::a_cut(title);
        s
    }

    #[test]
    fn one_song_in_two_files_a_remix_or_a_live_cut_is_not_picked_again() {
        let mut st = State {
            pool: vec![
                cut("seed.mp3", "Madalena", "GS", 200.0),
                cut("seed.webm", "GS - Madalena (Official Video)", "GS Topic", 0.0),
                cut("remix.flac", "Madalena (GS Club Mix)", "GS", 340.0),
                cut("live.mp3", "Fresh (Live)", "B", 200.0),
                cut("ep.mp3", "Fake Tales", "AM", 178.0),
                cut("album.mp3", "Fake Tales", "Arctic", 178.5),
                cut("other.mp3", "Other", "C", 210.0),
            ],
            ..Default::default()
        };
        st.pool[2].isrc = "X1".into();
        reseed(&mut st, "seed.mp3");
        let picks = next_songs(&mut st, 6, &[]);
        let keys: Vec<&str> = picks.iter().map(|p| p.key.as_str()).collect();
        for k in ["seed.mp3", "seed.webm", "remix.flac", "live.mp3"] {
            assert!(!keys.contains(&k), "{k} is the seed again or a cut: {keys:?}");
        }
        assert!(!(keys.contains(&"ep.mp3") && keys.contains(&"album.mp3")), "one song from two folders: {keys:?}");
        // A song skipped by key keeps its other files out too, ISRC alone enough.
        let mut st2 = State { pool: st.pool.clone(), ..Default::default() };
        st2.pool[6].isrc = "X1".into();
        reseed(&mut st2, "ep.mp3");
        let keys: Vec<String> = next_songs(&mut st2, 6, &["remix.flac".into()]).into_iter().map(|p| p.key).collect();
        assert!(!keys.iter().any(|k| k == "album.mp3" || k == "other.mp3" || k == "remix.flac"), "{keys:?}");
    }

    #[test]
    fn a_drum_and_bass_seed_keeps_to_related_drum_and_bass_over_tempo_matches() {
        // The owner's chain: Bonnie, then Greek rap read at 2x, nu-disco near 172.8 and a Greek song at 174.
        let fam = |mut s: Song, f: &'static str, who: &str| {
            s.family = Some(f);
            s.who = who.into();
            s
        };
        let mut seed = fam(song("bonnie", "a", 170.0, 0.8), "dnb", "a");
        seed.related = vec!["liquid".into(), "roller".into()];
        let mut st = State {
            pool: vec![
                seed,
                fam(song("drugs", "b", 168.8, 0.8), "rap", "b"),
                fam(song("golden", "c", 172.8, 0.8), "dance", "c"),
                fam(song("greek", "d", 174.0, 0.8), "greek", "d"),
                fam(song("liquid", "e", 176.0, 0.6), "dnb", "e"),
                fam(song("roller", "f", 174.0, 0.7), "dnb", "f"),
                fam(song("rap85", "g", 85.0, 0.8), "rap", "g"),
            ],
            ..Default::default()
        };
        reseed(&mut st, "bonnie");
        for want in [["liquid", "roller"], ["liquid", "roller"]] {
            let p = next_songs(&mut st, 4, &[]);
            assert!(want.contains(&p[0].key.as_str()), "picked {:?}", p[0].key);
        }
        // Half time counts only within a family: an 85 rap song is no tempo match for a 170 one.
        let (a, b) = (&st.pool[0], &st.pool[6]);
        assert!(tempo_fit(a, b) < 0.1);
        let mut dnb85 = b.clone();
        dnb85.family = Some("dnb");
        assert!(tempo_fit(a, &dnb85) > 0.8);
    }

    #[test]
    fn follows_the_seed_and_spaces_artists() {
        let mut st = State {
            pool: vec![
                song("seed", "A", 124.0, 0.6),
                song("near", "A", 125.0, 0.62),
                song("near2", "B", 124.0, 0.6),
                song("far", "C", 70.0, 0.1),
                song("mid", "D", 126.0, 0.65),
            ],
            ..Default::default()
        };
        reseed(&mut st, "seed");
        let picks = next_songs(&mut st, 3, &[]);
        assert_eq!(picks.len(), 3);
        assert!(!picks[0].prefetch && picks[1].prefetch);
        assert_ne!(picks[0].key, "far", "a song far from the seed is not next: {picks:?}");
        assert_ne!(picks[0].key, "near", "the seed's artist again at once is avoided: {picks:?}");
        assert!(!picks.iter().any(|p| p.key == "seed"));
    }

    #[test]
    fn skip_list_and_reseed() {
        let mut st =
            State { pool: (0..6).map(|i| song(&i.to_string(), "", 120.0, 0.5)).collect(), ..Default::default() };
        assert!(next_songs(&mut st, 2, &[]).is_empty(), "no seed, no set");
        reseed(&mut st, "0");
        let picks = next_songs(&mut st, 5, &["1".into(), "2".into()]);
        assert!(picks.iter().all(|p| p.key != "1" && p.key != "2" && p.key != "0"));
        reseed(&mut st, "3");
        assert!(next_songs(&mut st, 1, &[]).iter().all(|p| p.key != "3"));
    }

    #[test]
    fn learns_from_skips() {
        let mut st = State { pool: vec![song("a", "", 120.0, 0.5), song("b", "", 120.0, 0.5)], ..Default::default() };
        reseed(&mut st, "a");
        let pick = next_songs(&mut st, 1, &[]).remove(0);
        let before = st.weights;
        feedback(&mut st, &pick.key, 0.05);
        assert!(st.weights[0] < before[0], "a skipped tempo match counts less after");
    }

    #[test]
    fn taste_has_three_to_eight_modes() {
        let pool: Vec<Song> = (0..60)
            .map(|i| Song { liked: true, ..song(&i.to_string(), "", 80.0 + i as f32, (i % 10) as f32 / 10.0) })
            .collect();
        let m = modes(&pool);
        assert!((3..=8).contains(&m.len()));
        assert!((m.iter().map(|x| x.1).sum::<f32>() - 1.0).abs() < 1e-3);
    }
}
