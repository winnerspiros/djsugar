//! Flow's pick of the next song offered online: not the radio's order but a learnt ranking, the scene after
//! this song first, then tempo, key, an energy arc and the listener's taste, a few songs ahead. Genres come
//! only from data: his history, the radios and the Greek set prior ([`super::greek`]).

use crate::prepare::chem::{key_move, tempo};
use djsugar_engine::key::Key;

/// The features of a song following another; see [`features`].
pub const F: usize = 10;
/// What each feature is, for the log.
const NAMES: [&str; F] =
    ["style", "tempo", "key", "radio", "liked", "skipped", "history", "artist again", "arc", "jump"];
/// Starting weights from DJ craft: what fits after this song (its scene, as the radios say) above all, then
/// tempo and key, the radio's own order a tie-breaker, the listener's
/// likes and skips strong, an artist again or a tempo jump no mix can bridge (only a cut) heavily against.
const PRIOR: [f32; F] = [2.0, 1.2, 0.6, 0.6, 0.8, -1.2, 0.8, -2.5, 0.5, -2.0];
/// How fast the weights follow feedback.
const RATE: f32 = 0.08;
/// Songs looked ahead on the set's energy curve, the paths kept a step, and the most candidates weighed.
pub const DEPTH: usize = 5;
const BEAM: usize = 6;
const SHORTLIST: usize = 40;
/// Songs a block of the set rises over before it eases off a step.
const BLOCK: usize = 5;
/// An artist heard within this many songs counts as again.
const SPACING: usize = 3;
/// The file the weights are kept in, under the store.
const FILE: &str = "flow-station-weights-3";
/// The weights kept before the arc term ran -1 to 1: all but the arc's are taken over.
const OLD_FILE: &str = "flow-station-weights-2";
/// An offered song's tempo before it is fetched: the catalogue's (TIDAL, else Deezer), else the tempo Flow heard
/// in it when it was played before; 0 where none knows.
pub fn known_tempo(tidal: f32, deezer: Option<f32>, heard: Option<f64>) -> f32 {
    [tidal, deezer.unwrap_or(0.0), heard.unwrap_or(0.0) as f32].into_iter().find(|b| *b > 0.0).unwrap_or(0.0)
}

/// Real DJs' neighbour tempo jumps and set drift, from `flow-train/data/transition_prior.json`.
const TRANSITIONS: &str = include_str!("../../../../flow-train/data/transition_prior.json");

/// A song offered: its tempo and key where the catalogue gave them before it is fetched, its artist as it
/// sounds, and what the owner's histories and his session say of it.
#[derive(Clone, Debug, Default)]
pub struct Cand {
    pub bpm: f32,
    pub key: Option<Key>,
    pub artist: String,
    /// Its place in the offer, 0 first, of `of`.
    pub at: usize,
    pub of: usize,
    /// His artists let play or skipped this session.
    pub liked: bool,
    pub skipped: bool,
    /// From his histories: how much it is liked, 0 to 1, and his plays of it.
    pub credit: f32,
    pub plays: f32,
    /// Its sound's embedding ([`super::embed`]), where Flow has heard it.
    pub sound: Option<Box<[f32]>>,
    /// Its genre and meter as the Greek song table knows them.
    pub genre: Option<&'static str>,
    pub odd: bool,
    /// The listener's thumbs and hearts on it and its artist, -1 to 1 ([`super::taste`]).
    pub word: f32,
    /// Its energy as analysed, 0 to 1, where Flow has heard it.
    pub energy: Option<f32>,
}

/// Which artists' songs are offered together, learnt from the radios gathered this session: a radio is a
/// listening scene, so two artists met in many of the same radios are of one scene, and one met in few of the
/// seed's is of another (modern pop beside laiko, rap beside entechno) whatever their tempo. Data only.
#[derive(Clone, Debug, Default)]
pub struct Scenes {
    /// Each artist as it sounds, with the radios (by number) that offered or were of a song of theirs.
    by: std::collections::HashMap<String, Vec<u32>>,
}

impl Scenes {
    /// Takes in one radio: the artist of the song it is of and those of the songs it offers.
    pub fn add(&mut self, of: &str, offered: impl IntoIterator<Item = String>) {
        let n = self.by.values().flatten().max().map_or(0, |m| m + 1);
        for a in std::iter::once(of.to_owned()).chain(offered) {
            if a.is_empty() {
                continue;
            }
            let r = self.by.entry(a).or_default();
            if r.last() != Some(&n) {
                r.push(n);
            }
        }
    }

    /// Whether `a` is in any radio known.
    pub fn knows(&self, a: &str) -> bool {
        self.by.contains_key(a)
    }

    /// How much `b` is of `a`'s scene, 0 to 1: the radios both are in, of those either is (one artist is 1).
    /// 0.5 where `a` is in no radio known, nothing to judge by.
    pub fn fit(&self, a: &str, b: &str) -> f32 {
        if a == b && !a.is_empty() {
            return 1.0;
        }
        let (Some(x), Some(y)) = (self.by.get(a), self.by.get(b)) else {
            return if self.by.contains_key(a) { 0.0 } else { 0.5 };
        };
        let both = x.iter().filter(|r| y.contains(r)).count() as f32;
        both / (x.len() + y.len()) as f32 * 2.0
    }
}

/// The song playing and the set so far: its tempo and key, the artists heard newest last, songs into the set.
#[derive(Clone, Debug, Default)]
pub struct Now {
    pub bpm: f32,
    pub key: Option<Key>,
    pub artists: Vec<String>,
    pub played: usize,
    /// The seed's artist as it sounds: the opening songs keep to its scene.
    pub seed: String,
    /// The song playing came by a jump of scene: the next may not jump again.
    pub jumped: bool,
    /// What the set's arc wants of the next songs, one per step ahead; see [`super::arc::ahead`].
    pub arc: Vec<super::arc::Target>,
    /// The playing song's sound embedding, where known.
    pub sound: Option<Box<[f32]>>,
    /// The genres heard, newest last (empty where none is known), and whether the playing song is in an odd meter.
    pub genres: Vec<&'static str>,
    pub odd: bool,
}

/// Songs into the set that keep to the seed's scene as much as to the song before.
const ANCHOR: usize = 4;
/// Below this fit of scene a move is a jump.
const JUMP: f32 = 0.2;

/// The learnt weights and the features of the songs picked, waiting for how they went.
#[derive(Clone, Debug)]
pub struct Learner {
    pub weights: [f32; F],
    chosen: Vec<(String, [f32; F])>,
    loaded: bool,
}

impl Default for Learner {
    fn default() -> Self {
        Self { weights: PRIOR, chosen: Vec::new(), loaded: false }
    }
}

/// Tempo folded so half and double time sit together, as [`tempo`] mixes them.
fn fold(b: f32) -> f32 {
    let mut b = b;
    while b > 0.0 && b < 80.0 {
        b *= 2.0;
    }
    while b > 160.0 {
        b /= 2.0;
    }
    b
}

/// The measured tempo prior: log density at bin centres of next/prev - 1, and the drift a song.
struct Tempo {
    at: Vec<(f32, f32)>,
    drift: f32,
}

fn prior() -> &'static Tempo {
    static P: std::sync::OnceLock<Tempo> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(TRANSITIONS).unwrap_or_default();
        let nums = |x: &serde_json::Value| -> Vec<f32> {
            x.as_array().into_iter().flatten().filter_map(|n| n.as_f64().map(|n| n as f32)).collect()
        };
        let h = &v["tempo_jump"]["hist"];
        let (edges, frac) = (nums(&h["edges"]), nums(&h["frac"]));
        let at = edges
            .windows(2)
            .zip(&frac)
            .map(|(e, f)| ((e[0] + e[1]) / 2.0, (f.max(1e-4) / (e[1] - e[0])).ln()))
            .collect();
        // Drift: the set's tempo from its first decile to its last, over a typical set's songs.
        let so = &v["song_order"];
        let dec: Vec<f32> = so["bpm_vs_set_median_by_decile"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| d["mean"].as_f64().map(|m| m as f32))
            .collect();
        let songs = so["tracks_per_mix"]["p50"].as_f64().unwrap_or(0.0) as f32;
        let drift = match (dec.first(), dec.last()) {
            (Some(a), Some(b)) if songs > 1.0 => (b - a) / (songs - 1.0),
            _ => 0.0,
        };
        Tempo { at, drift }
    })
}

/// Log density of a jump `r` (next/prev - 1), linear between bin centres, flat past the ends.
fn density(r: f32) -> f32 {
    let at = &prior().at;
    let Some(i) = at.iter().position(|p| p.0 >= r) else { return at.last().map_or(0.0, |p| p.1) };
    if i == 0 {
        return at[0].1;
    }
    let ((x0, y0), (x1, y1)) = (at[i - 1], at[i]);
    y0 + (y1 - y0) * (r - x0) / (x1 - x0)
}

/// The tempo term: the log-likelihood of the jump to `b` after `a` (half or double time folded, the set's drift
/// expected), against that of a jump at the beat-mix limit: zero there, below it past the limit.
pub fn tempo_fit(a: f32, b: f32) -> f32 {
    let r = [1.0, 2.0, 0.5].into_iter().map(|k| b * k / a - 1.0).min_by(|x, y| x.abs().total_cmp(&y.abs()));
    let edge = super::BEAT_GAP as f32;
    let base = density(edge).min(density(-edge));
    r.map_or(0.0, |r| density(r - prior().drift) - base)
}

/// How `c` follows a song of tempo `bpm` and key `key`, `step` songs into the set, `gap` songs after its
/// artist was last heard.
pub fn features(style: f32, bpm: f32, key: Option<Key>, c: &Cand, step: usize, gap: Option<usize>) -> [f32; F] {
    features_odd(style, bpm, false, key, c, step, gap)
}

/// [`features`] after a song `odd` or not: an odd-meter side also meets the other at the prior's 3:2 ratio.
pub fn features_odd(
    style: f32,
    bpm: f32,
    odd: bool,
    key: Option<Key>,
    c: &Cand,
    step: usize,
    gap: Option<usize>,
) -> [f32; F] {
    // A key not known earns nothing; a song's tempo not known scores as a jump half again past the beat-mix
    // limit, and is held a jump no mix bridges as such a jump is: so a scene alone does not carry a blind pick
    // over one that mixes, nor over a known tempo nearer than that. Free of the jump term, a blind pick won with
    // -0.33 (tempo -0.95) after a 162 bpm song over sixteen songs of known tempo.
    let known = bpm > 0.0 && c.bpm > 0.0;
    let blind = if bpm > 0.0 { tempo_fit(bpm, bpm * (1.0 + 1.5 * super::BEAT_GAP as f32)) } else { 0.0 };
    let r = super::greek::prior().odd_ratio;
    let three_two =
        |t: f32| if odd || c.odd { t.max(tempo_fit(bpm * r, c.bpm)).max(tempo_fit(bpm, c.bpm * r)) } else { t };
    let t = if known { three_two(tempo_fit(bpm, c.bpm)) } else { blind };
    let stretch = if known { tempo(bpm, c.bpm).1 } else { 0.0 };
    // Key: same, a fifth (Camelot +-1) or relative mix best; a smaller term than tempo.
    let k = if key.is_some() && c.key.is_some() { key_move(key, c.key).1 } else { 0.0 };
    // The arc: a block rises a little each song, then eases off a step; the step wanted, in folded bpm.
    let want = if step % BLOCK == BLOCK - 1 { -4.0 } else { 1.5 };
    let arc = if bpm > 0.0 && c.bpm > 0.0 {
        let d = fold(c.bpm) - fold(bpm);
        let d = if d.abs() > 40.0 { 0.0 } else { d };
        (1.0 - (d - want).abs() / 8.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let jump = f32::from(u8::from(f64::from(stretch.abs()) > super::BEAT_GAP * 100.0 || (bpm > 0.0 && !known)));
    [
        style,
        t,
        k,
        1.0 - c.at as f32 / c.of.max(1) as f32,
        f32::from(u8::from(c.liked)) + c.word.max(0.0),
        f32::from(u8::from(c.skipped)) + (-c.word).max(0.0),
        (c.credit + (1.0 + c.plays).ln() / 3.0).min(1.5),
        gap.map_or(0.0, |g| if g < SPACING { 1.0 - g as f32 / SPACING as f32 } else { 0.0 }),
        arc,
        jump,
    ]
}

/// The features with the arc's own aim for the song `ahead` steps on, when there is one: its energy, tempo
/// range, the turn of style it allows and whether a known song is wanted there; -1 off the curve to 1 on it,
/// nothing for a song of no known energy or tempo.
pub fn shaped(now: &Now, ahead: usize, c: &Cand, mut f: [f32; F]) -> [f32; F] {
    if let Some(t) = now.arc.get(ahead) {
        let fit = super::arc::fit(t, c.energy, c.bpm, 1.0 - f[0].clamp(0.0, 1.0), f[6].min(1.0));
        f[8] = if c.energy.is_some() || c.bpm > 0.0 { 2.0 * fit - 1.0 } else { 0.0 };
    }
    f
}

/// How `b` fits after `before`; in the opening songs, as much how it keeps to the seed's scene.
pub fn style_of(scenes: &Scenes, now: &Now, before: &str, b: &str, step: usize) -> f32 {
    let fit = scenes.fit(before, b);
    if step < ANCHOR && !now.seed.is_empty() { fit.min(scenes.fit(&now.seed, b).max(fit * 0.5)) } else { fit }
}

/// How near each candidate sounds to `before`, ranked among the candidates heard: 1 the nearest, 0 the
/// farthest, None for those without an embedding. Relative, not the absolute fit: what counts is which of the
/// songs on offer sounds most like this one, whatever the offer.
pub fn sound_ranks(before: Option<&[f32]>, cands: &[Cand]) -> Vec<Option<f32>> {
    let mut out = vec![None; cands.len()];
    let Some(b) = before.filter(|b| !b.is_empty()) else { return out };
    let mut cos: Vec<(f32, usize)> = cands
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            c.sound.as_deref().filter(|s| s.len() == b.len()).map(|s| (super::embed::similarity(b, s), i))
        })
        .collect();
    cos.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = cos.len();
    for (r, &(_, i)) in cos.iter().enumerate() {
        out[i] = Some(if n > 1 { r as f32 / (n - 1) as f32 } else { 0.5 });
    }
    out
}

/// The style term with the Greek set prior's genre flow after `heard` where both genres are known: the mean.
fn with_genre(fit: f32, heard: &[&str], c: &Cand) -> f32 {
    let flow = c.genre.and_then(|g| super::greek::prior().flow(heard, g));
    flow.map_or(fit, |g| (fit + g) / 2.0)
}

/// The style term: the scene's fit, and with the sound's rank among the candidates where both are heard, the
/// mean of the two.
fn with_sound(scene: f32, sound: Option<f32>) -> f32 {
    sound.map_or(scene, |s| (scene + s) / 2.0)
}

fn dot(w: &[f32; F], f: &[f32; F]) -> f32 {
    w.iter().zip(f).map(|(a, b)| a * b).sum()
}

/// The candidate to play next, by its index in `cands`, with why: a beam over `DEPTH` songs, each judged after
/// the one before it so a move to another scene goes by songs that bridge the two. None for none.
pub fn pick(l: &Learner, scenes: &Scenes, now: &Now, cands: &[Cand]) -> Option<(usize, String)> {
    let playing = now.artists.last().map_or("", String::as_str);
    if cands.is_empty() {
        return None;
    }
    let gap = |artists: &[String], a: &str| artists.iter().rev().position(|x| !a.is_empty() && x == a);
    let near = sound_ranks(now.sound.as_deref(), cands);
    let first = |i: usize| {
        let style = with_sound(style_of(scenes, now, playing, &cands[i].artist, now.played), near[i]);
        let f = features_odd(
            with_genre(style, &now.genres, &cands[i]),
            now.bpm,
            now.odd,
            now.key,
            &cands[i],
            now.played,
            gap(&now.artists, &cands[i].artist),
        );
        shaped(now, 0, &cands[i], f)
    };
    let mut short: Vec<(f32, usize)> = (0..cands.len()).map(|i| (dot(&l.weights, &first(i)), i)).collect();
    short.sort_by(|a, b| b.0.total_cmp(&a.0));
    short.truncate(SHORTLIST);
    let mut beams: Vec<(f32, Vec<usize>)> = vec![(0.0, Vec::new())];
    for step in 0..DEPTH.min(short.len()) {
        let mut grown = Vec::new();
        for (score, path) in &beams {
            // After a song of unknown tempo the last known one stands: judged after a blind step as after nothing,
            // the songs beyond it paid no tempo, and the blind song led the beam.
            let bpm = path.iter().rev().map(|&p| cands[p].bpm).find(|b| *b > 0.0).unwrap_or(now.bpm);
            let key = path.last().map_or(now.key, |&p| cands[p].key);
            let odd = path.last().map_or(now.odd, |&p| cands[p].odd);
            let mut genres = now.genres.clone();
            genres.extend(path.iter().filter_map(|&p| cands[p].genre));
            let before = path.last().map_or(playing, |&p| cands[p].artist.as_str());
            let jumped = match path.last() {
                None => now.jumped,
                Some(_) => {
                    let b2 = if path.len() > 1 { cands[path[path.len() - 2]].artist.as_str() } else { playing };
                    scenes.fit(b2, before) < JUMP
                }
            };
            let mut artists = now.artists.clone();
            artists.extend(path.iter().map(|&p| cands[p].artist.clone()));
            let near = match path.last() {
                None => near.clone(),
                Some(&p) => sound_ranks(cands[p].sound.as_deref(), cands),
            };
            for &(_, c) in &short {
                if path.contains(&c) {
                    continue;
                }
                let fit = with_sound(style_of(scenes, now, before, &cands[c].artist, now.played + step), near[c]);
                // Hard: an artist again within the spacing, or a second jump of scene in a row.
                let g = gap(&artists, &cands[c].artist);
                if g.is_some_and(|g| g < SPACING) || (jumped && scenes.fit(before, &cands[c].artist) < JUMP) {
                    continue;
                }
                let fit = with_genre(fit, &genres, &cands[c]);
                let f = features_odd(fit, bpm, odd, key, &cands[c], now.played + step, gap(&artists, &cands[c].artist));
                let f = shaped(now, step, &cands[c], f);
                // Songs further ahead count less: they are a plan, the first is played.
                let s = score + dot(&l.weights, &f) * 0.7f32.powi(step as i32);
                let mut p = path.clone();
                p.push(c);
                grown.push((s, p));
            }
        }
        grown.sort_by(|a, b| b.0.total_cmp(&a.0));
        grown.truncate(BEAM);
        if grown.is_empty() {
            break;
        }
        beams = grown;
    }
    let best = beams.into_iter().next().map(|b| b.1).filter(|b| !b.is_empty()).unwrap_or_else(|| vec![short[0].1]);
    let at = best[0];
    let f = first(at);
    let mut parts: Vec<(f32, &str)> = l.weights.iter().zip(f).zip(NAMES).map(|((w, x), n)| (w * x, n)).collect();
    parts.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    let why: Vec<String> = parts.iter().filter(|p| p.0 != 0.0).map(|p| format!("{} {:+.2}", p.1, p.0)).collect();
    let c = &cands[at];
    let said = |b: f32, k: Option<Key>| {
        let b = if b > 0.0 { format!("{b:.0} bpm") } else { "bpm not known".into() };
        format!("{b} {}", k.map_or_else(|| "key not known".to_string(), |k| k.camelot()))
    };
    let why = format!(
        "{} of {}, offered {}, {} after {}; score {:.2} ({}), then {} more planned",
        at + 1,
        cands.len(),
        c.at + 1,
        said(c.bpm, c.key),
        said(now.bpm, now.key),
        dot(&l.weights, &f),
        why.join(", "),
        best.len() - 1
    );
    Some((at, why))
}

impl Learner {
    /// The weights kept from before, once.
    pub fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let read = |f: &str| crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(f)).ok());
        if let Some(w) = read(FILE).as_deref().and_then(parse) {
            self.weights = w;
        } else if let Some(w) = read(OLD_FILE).as_deref().and_then(parse) {
            self.weights = w;
            self.weights[8] = PRIOR[8];
        }
    }

    /// Notes the song picked, `song` its [`crate::related::song_key`], for how it goes.
    pub fn picked(&mut self, song: String, f: [f32; F]) {
        self.chosen.retain(|c| c.0 != song);
        self.chosen.push((song, f));
        if self.chosen.len() > 16 {
            self.chosen.remove(0);
        }
    }

    /// How a song picked went, `heard` the part played: let play, its features count more; skipped, less.
    /// Says whether it was one picked.
    pub fn feedback(&mut self, song: &str, heard: f32) -> bool {
        let y = if heard >= 0.8 {
            1.0
        } else if heard < 0.25 {
            0.0
        } else {
            return false;
        };
        let Some(i) = self.chosen.iter().position(|c| c.0 == song) else { return false };
        let (_, f) = self.chosen.remove(i);
        let p = 1.0 / (1.0 + (-dot(&self.weights, &f)).exp());
        for (w, x) in self.weights.iter_mut().zip(f) {
            *w = (*w + RATE * (y - p) * x).clamp(-3.0, 3.0);
        }
        if let Some(d) = crate::store::dir() {
            let text: String = self.weights.iter().zip(NAMES).map(|(w, n)| format!("{n}\t{w}\n")).collect();
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join(FILE), text);
        }
        true
    }
}

/// Weights as the file keeps them, a name and a weight a line; None unless every feature is there.
fn parse(text: &str) -> Option<[f32; F]> {
    let mut w = PRIOR;
    let mut seen = 0;
    for line in text.lines() {
        let (n, v) = line.split_once('\t')?;
        let i = NAMES.iter().position(|x| *x == n)?;
        w[i] = v.trim().parse::<f32>().ok().filter(|v| v.is_finite())?.clamp(-3.0, 3.0);
        seen += 1;
    }
    (seen == F).then_some(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phone's 'TIDAL: 16 of the radio's songs came with a tempo, 9 asked, 0 answered': a song Flow played
    /// before is not blind, its own heard tempo stands in.
    #[test]
    fn an_offered_songs_tempo_is_the_catalogues_else_the_one_heard() {
        assert_eq!(known_tempo(124.0, Some(120.0), Some(90.0)), 124.0);
        assert_eq!(known_tempo(0.0, Some(120.0), Some(90.0)), 120.0);
        assert_eq!(known_tempo(0.0, None, Some(90.5)), 90.5);
        assert_eq!(known_tempo(0.0, Some(0.0), None), 0.0);
    }

    #[test]
    fn an_unknown_tempo_or_key_earns_no_credit() {
        let f = features(1.0, 104.0, Key::parse("Am"), &c(0, 0.0, "", "x"), 1, None);
        assert_eq!((f[2], f[8], f[9]), (0.0, 0.0, 1.0), "a blind tempo counts as the jump it is guessed to be");
        assert!(f[1] < tempo_fit(104.0, 108.0) && f[1] < 0.0, "a blind tempo is held a little against");
        let f = features(1.0, 0.0, None, &c(0, 120.0, "Am", "x"), 1, None);
        assert_eq!((f[1], f[2]), (0.0, 0.0));
    }

    #[test]
    fn a_song_of_unknown_tempo_does_not_win_on_its_scene_alone() {
        // The phone's pick: KONTEVW, bpm not known, first of the scene after 100 bpm; it was 150.
        let mut sc = Scenes::default();
        sc.add("berdemata", ["kontevw".to_string()]);
        let n = Now { bpm: 100.0, key: Key::parse("Am"), artists: vec!["berdemata".into()], ..now() };
        let cands = [c(0, 0.0, "", "kontevw"), c(4, 102.0, "C#", "other")];
        let (at, why) = pick(&Learner::default(), &sc, &n, &cands).unwrap();
        assert_eq!(at, 1, "{why}");
    }

    /// The phone's 'flow pick: Between These Hands by Asaf Avidan: 1 of 18, bpm not known ... after 162 bpm;
    /// score -0.33 (tempo -0.95, radio +0.62)': none of the known tempos beat-mixed, and the blind song, free of
    /// the jump term they paid, won. A known tempo nearer than the blind guess wins now; a far one still loses.
    #[test]
    fn a_blind_tempo_pays_the_jump_it_is_guessed_to_be() {
        let mut sc = Scenes::default();
        sc.add("seed", ["blind".to_string(), "known".to_string()]);
        let n = Now { bpm: 162.0, key: Key::parse("Am"), artists: vec!["seed".into()], ..now() };
        let near_cut = 162.0 * (1.0 + 1.2 * crate::flow::BEAT_GAP as f32);
        let cands = [c(0, 0.0, "", "blind"), c(0, near_cut, "", "known")];
        let (at, why) = pick(&Learner::default(), &sc, &n, &cands).unwrap();
        assert_eq!(at, 1, "{why}");
        let far = 162.0 * (1.0 + 4.0 * crate::flow::BEAT_GAP as f32);
        let cands = [c(0, 0.0, "", "blind"), c(0, far, "", "known")];
        let (at, why) = pick(&Learner::default(), &sc, &n, &cands).unwrap();
        assert_eq!(at, 0, "{why}");
    }

    #[test]
    fn a_far_tempo_loses_to_a_near_one_whatever_the_scene() {
        // The phone's pick: 97.8 then 128.2 (31%), first on the radio and of the scene, over a near tempo.
        let mut sc = Scenes::default();
        sc.add("berdemata", ["san esena".to_string()]);
        let n = Now { bpm: 97.8, key: Key::parse("Am"), artists: vec!["berdemata".into()], ..now() };
        let cands = [c(0, 128.2, "Am", "san esena"), c(5, 101.0, "C#", "other")];
        let (at, why) = pick(&Learner::default(), &sc, &n, &cands).unwrap();
        assert_eq!(at, 1, "{why}");
        assert!(tempo_fit(64.0, 128.0) > tempo_fit(100.0, 104.0), "double time is a mix");
        assert!(tempo_fit(100.0, 131.0) < tempo_fit(100.0, 107.0) && tempo_fit(100.0, 107.0) < 0.0);
    }

    #[test]
    fn picks_from_a_radio_sized_pool_jump_like_real_dj_sets() {
        // Fresh pools of 25 at mixed tempos, keys and scenes, as TIDAL's radios offer, a 300-song walk.
        let mut seed = 0x2545_f491_u64;
        let mut rnd = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as f32 / (1u64 << 31) as f32
        };
        let keys = ["Am", "Em", "Bm", "Dm", "C", "G", "F#m", "Bb", "Gm", "E"];
        let mut sc = Scenes::default();
        for r in 0..30 {
            sc.add(&format!("a{}", r % 8), (0..6).map(|j| format!("a{}", (r * 3 + j * 5) % 40)));
        }
        let mut n = Now { bpm: 100.0, key: Key::parse("Am"), artists: vec!["a0".into()], played: 0, ..now() };
        let (mut near, mut far, picks) = (0, 0, 300);
        for _ in 0..picks {
            let pool: Vec<Cand> = (0..25)
                .map(|i| Cand {
                    bpm: 70.0 + rnd() * 105.0,
                    key: Key::parse(keys[(rnd() * 10.0) as usize % 10]),
                    artist: format!("a{}", (rnd() * 40.0) as usize),
                    at: i,
                    of: 25,
                    credit: rnd() * 0.5,
                    ..Default::default()
                })
                .collect();
            let (at, why) = pick(&Learner::default(), &sc, &n, &pool).unwrap();
            let s = &pool[at];
            let r = (tempo(n.bpm, s.bpm).1 / 100.0).abs();
            near += usize::from(r < 0.06);
            far += usize::from(r > 0.10);
            if n.played < 3 {
                eprintln!("{why}");
            }
            let mut artists = n.artists.clone();
            artists.push(s.artist.clone());
            n = Now {
                bpm: s.bpm,
                key: s.key,
                artists,
                played: n.played + 1,
                seed: n.seed.clone(),
                ..Default::default()
            };
        }
        let (near, far) = (near as f32 / picks as f32, far as f32 / picks as f32);
        eprintln!("under 6%: {near:.3}, over 10%: {far:.3}");
        assert!(near >= 0.85 && far <= 0.05, "under 6% {near}, over 10% {far}");
    }

    #[test]
    fn a_tempo_gap_no_mix_bridges_is_held_against_a_pick() {
        let f = |bpm: f32| features(1.0, 118.0, None, &c(0, bpm, "", "x"), 1, None)[9];
        assert_eq!((f(97.0), f(124.0)), (1.0, 0.0), "only a gap past the beat-mix one counts");
        assert_eq!(f(0.0), 1.0, "and a blind tempo, guessed past it");
        assert_eq!(features(1.0, 0.0, None, &c(0, 0.0, "", "x"), 1, None)[9], 0.0, "nothing to judge by");
    }

    fn c(at: usize, bpm: f32, key: &str, artist: &str) -> Cand {
        Cand { bpm, key: Key::parse(key), artist: artist.into(), at, of: 6, ..Default::default() }
    }

    #[test]
    fn the_song_that_sounds_nearest_among_those_offered_goes_first() {
        let v = |x: f32| -> Option<Box<[f32]>> { Some(vec![x, (1.0 - x * x).sqrt()].into()) };
        // Same tempo, key and (unknown) scene: only the sound tells them apart.
        let mut cands = [c(0, 104.0, "Dm", "a"), c(1, 104.0, "Dm", "b"), c(2, 104.0, "Dm", "z")];
        cands[0].sound = v(0.2);
        cands[1].sound = v(0.9);
        let ranks = sound_ranks(v(1.0).as_deref(), &cands);
        assert_eq!(ranks, [Some(0.0), Some(1.0), None], "ranked among the heard, the unheard left out");
        // Relative: two far songs still rank, the nearer one first.
        let far = sound_ranks(Some(&[0.0, 1.0]), &cands[..2]);
        assert!(far[0] > far[1], "{far:?}");
        let n = Now { sound: v(1.0), ..now() };
        let (at, why) = pick(&Learner::default(), &Scenes::default(), &n, &cands).expect("a pick");
        assert_eq!(at, 1, "{why}");
        // Without embeddings it is as before: the radio's order breaks the tie.
        let plain: Vec<Cand> = cands.iter().map(|x| Cand { sound: None, ..x.clone() }).collect();
        assert_eq!(pick(&Learner::default(), &Scenes::default(), &now(), &plain).map(|p| p.0), Some(0));
    }

    #[test]
    fn the_sets_arc_sets_the_tempo_it_wants() {
        use super::super::arc::{Slot, Target};
        let slow =
            Target { slot: Slot::Slow, energy: 0.4, spread: 0.12, bpm: (60.0, 90.0), drift: 0.5, sing: 0.0, at: 0.7 };
        let n = Now { arc: vec![slow], ..now() };
        let heard = |b: f32| Cand { energy: Some(0.4), ..c(0, b, "Dm", "x") };
        let arc = |b: f32| shaped(&n, 0, &heard(b), features(1.0, n.bpm, n.key, &heard(b), 1, None))[8];
        assert!(arc(76.0) > 0.9 && arc(104.0) < 0.0, "{} {}", arc(76.0), arc(104.0));
        // Its analysed energy counts: a loud song is off a slow slot's curve, one not heard between.
        let loud = Cand { energy: Some(0.95), ..heard(76.0) };
        let unheard = c(0, 76.0, "Dm", "x");
        let arc_of = |x: &Cand| shaped(&n, 0, x, features(1.0, n.bpm, n.key, x, 1, None))[8];
        assert!(arc_of(&loud) < arc_of(&unheard) && arc_of(&unheard) < arc(76.0));
        assert_eq!(arc_of(&c(0, 0.0, "Dm", "x")), 0.0, "nothing known, no arc term");
        let plain = features(1.0, n.bpm, n.key, &c(0, 76.0, "Dm", "x"), 1, None);
        assert_eq!(shaped(&now(), 0, &c(0, 76.0, "Dm", "x"), plain), plain, "no arc, no change");
    }

    fn now() -> Now {
        Now { bpm: 104.0, key: Key::parse("Dm"), artists: vec!["tamta".into()], played: 1, ..Default::default() }
    }

    #[test]
    fn a_song_that_mixes_goes_before_the_radios_first() {
        // The radio's order: a jump to 131 in a clash first, a near tempo in a near key later.
        let cands =
            [c(0, 131.0, "C#", "a"), c(1, 120.0, "F#", "b"), c(2, 105.0, "Am", "c"), c(3, 104.0, "Dm", "tamta")];
        let (at, why) = pick(&Learner::default(), &Scenes::default(), &now(), &cands).unwrap();
        assert_eq!(at, 2, "{why}");
        assert!(why.contains("tempo"), "{why}");
    }

    #[test]
    fn half_and_double_time_mix() {
        let cands = [c(0, 140.0, "Dm", "a"), c(1, 208.0, "Dm", "b")];
        assert_eq!(pick(&Learner::default(), &Scenes::default(), &now(), &cands).unwrap().0, 1);
    }

    #[test]
    fn the_listeners_likes_and_skips_move_a_song() {
        let mut liked = c(1, 104.0, "Dm", "x");
        liked.credit = 1.0;
        let mut skipped = c(0, 104.0, "Dm", "y");
        skipped.skipped = true;
        assert_eq!(pick(&Learner::default(), &Scenes::default(), &now(), &[skipped, liked]).unwrap().0, 1);
    }

    #[test]
    fn a_thumbed_song_or_artist_is_picked_or_passed_over() {
        let down = Cand { word: -1.0, ..c(0, 104.0, "Dm", "x") };
        let up = Cand { word: 0.5, ..c(1, 104.0, "Dm", "y") };
        assert_eq!(pick(&Learner::default(), &Scenes::default(), &now(), &[down.clone(), up]).unwrap().0, 1);
        let plain = c(1, 104.0, "Dm", "y");
        assert_eq!(pick(&Learner::default(), &Scenes::default(), &now(), &[down, plain]).unwrap().0, 1);
    }

    #[test]
    fn the_lookahead_takes_a_step_that_keeps_the_next_ones_near() {
        // 106 then 108 and 110 flow; 104 alone fits as well but leaves only a jump to 140 after it.
        let cands = [c(0, 140.0, "Dm", "a"), c(1, 106.0, "Dm", "b"), c(2, 108.0, "Dm", "c"), c(3, 110.0, "Dm", "d")];
        let (at, _) = pick(&Learner::default(), &Scenes::default(), &now(), &cands).unwrap();
        assert_ne!(at, 0);
        let order: Vec<usize> = {
            let mut left = cands.to_vec();
            let mut n = now();
            let mut out = Vec::new();
            while let Some((i, _)) = pick(&Learner::default(), &Scenes::default(), &n, &left) {
                let s = left.remove(i);
                out.push(s.bpm as usize);
                n = Now { bpm: s.bpm, key: s.key, artists: vec![s.artist], played: n.played + 1, ..Default::default() };
            }
            out
        };
        assert_eq!(order, [106, 108, 110, 140], "tempo climbs in steps, the jump last");
    }

    #[test]
    fn skips_teach_the_weights_and_they_are_read_back() {
        let mut l = Learner::default();
        let f = features(1.0, 104.0, Key::parse("Dm"), &c(0, 104.0, "Dm", "a"), 1, None);
        l.picked("song".into(), f);
        let before = l.weights[0];
        assert!(!l.feedback("other", 0.0), "only songs it picked teach it");
        assert!(l.weights == PRIOR);
        l.weights[0] = before;
        assert!(Learner { chosen: vec![("song".into(), f)], ..Learner::default() }.feedback("song", 0.0));
        let mut m = Learner { chosen: vec![("song".into(), f)], ..Learner::default() };
        m.loaded = true;
        let p = m.weights;
        // Without a store the weights still move in memory.
        let _ = m.feedback("song", 0.05);
        assert!(m.weights[1] < p[1], "a skipped tempo match counts less after");
        let text: String = m.weights.iter().zip(NAMES).map(|(w, n)| format!("{n}\t{w}\n")).collect();
        assert_eq!(parse(&text), Some(m.weights));
        assert_eq!(parse("tempo\t1.0\n"), None, "a file missing weights is not taken");
    }

    #[test]
    fn what_fits_after_this_song_comes_before_a_tempo_match() {
        // Radios gathered: tamta's scene meets x and y often; z (another scene) once, in tamta's own radio.
        let mut sc = Scenes::default();
        sc.add("tamta", ["x".into(), "y".into(), "z".into()]);
        sc.add("x", ["tamta".into(), "y".into()]);
        sc.add("y", ["tamta".into(), "x".into()]);
        sc.add("z", ["w".into(), "v".into()]);
        sc.add("w", ["z".into(), "v".into()]);
        assert!(sc.fit("tamta", "x") > sc.fit("tamta", "z") + 0.3);
        // z matches the tempo and key exactly and comes first on the radio; x is two bpm off, a jump real sets make.
        let cands = [c(0, 104.0, "Dm", "z"), c(1, 106.0, "Am", "x")];
        let (at, why) = pick(&Learner::default(), &sc, &now(), &cands).unwrap();
        assert_eq!(at, 1, "{why}");
        assert!(why.contains("style"), "{why}");
    }

    #[test]
    fn no_second_jump_of_scene_and_no_artist_within_three() {
        let mut sc = Scenes::default();
        sc.add("p", ["q".into(), "r".into()]);
        sc.add("z", ["w".into()]);
        // The song playing came by a jump: z, of another scene, may not follow however well it mixes.
        let n = Now {
            bpm: 104.0,
            key: Key::parse("Dm"),
            artists: vec!["r".into(), "p".into()],
            jumped: true,
            ..Default::default()
        };
        let cands = [c(0, 104.0, "Dm", "z"), c(1, 112.0, "Gm", "q"), c(2, 104.0, "Dm", "r")];
        let (at, why) = pick(&Learner::default(), &sc, &n, &cands).unwrap();
        assert_eq!(at, 1, "r was heard a song ago, z is a second jump: {why}");
    }
}
