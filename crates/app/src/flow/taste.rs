//! What the listener's thumbs and hearts taught Flow, kept between sessions: each shape of mix in each kind of
//! pair (tempo gap, key fit, energy step), and each song and artist, as sums that fade with time.

use super::{Aura, Plan};
use std::collections::HashMap;
use std::sync::Mutex;

/// Days after which a word given counts half.
const HALF_DAYS: f64 = 30.0;
/// Word given that a lean is shrunk towards nothing by: one thumb alone moves it a third of the way.
const SHRINK: f32 = 2.0;
/// The file kept under the store.
const FILE: &str = "flow-taste";

/// A sum of rewards and how many, as of `at` (seconds since the epoch).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mark {
    sum: f32,
    n: f32,
    at: u64,
}

impl Mark {
    fn faded(self, now: u64) -> Mark {
        let days = now.saturating_sub(self.at) as f64 / 86_400.0;
        let k = 0.5f64.powf(days / HALF_DAYS) as f32;
        Mark { sum: self.sum * k, n: self.n * k, at: now }
    }

    fn lean(self, now: u64) -> f32 {
        let m = self.faded(now);
        (m.sum / (m.n + SHRINK)).clamp(-1.0, 1.0)
    }
}

/// A word on a mix: the thumb, and the two marks it changed as they were before it.
type Said = (f32, [(String, Option<Mark>); 2]);

/// The learnt marks by key, the plans made waiting to be played and the one heard last.
#[derive(Debug, Default)]
pub struct Taste {
    marks: HashMap<String, Mark>,
    planned: Vec<(u32, [String; 2])>,
    last: Option<[String; 2]>,
    /// The word on the mix heard last and its two marks as they were before it, to take it back by.
    word: Option<Said>,
    loaded: bool,
}

/// What a thumb did to the mix heard last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    /// No Flow mix to learn it on.
    NoMix,
    /// The first word on that mix, learnt.
    Learnt,
    /// Another word on it: the one before taken back and this one learnt instead.
    Changed,
    /// The same word again: nothing more learnt.
    Same,
}

/// The kind of pair a mix joins: how far apart the tempos are, whether the keys fit, where the energy goes.
pub fn pair(a: &Aura, b: &Aura) -> String {
    let gap = [1.0, 2.0, 0.5].map(|k| (b.bpm * k / a.bpm.max(1e-3) - 1.0).abs()).into_iter().fold(f64::MAX, f64::min);
    let tempo = if a.bpm <= 0.0 || b.bpm <= 0.0 {
        "tempo ?"
    } else if gap < 0.02 {
        "same tempo"
    } else if gap < super::BEAT_GAP {
        "near tempo"
    } else {
        "far tempo"
    };
    let engine =
        |k: Option<sugar_analysis::Key>| k.map(|k| djsugar_engine::key::Key { tonic: k.tonic, minor: k.minor });
    let key = match crate::prepare::chem::key_move(engine(a.key), engine(b.key)).1 {
        _ if a.key.is_none() || b.key.is_none() => "key ?",
        f if f >= 0.8 => "keys fit",
        _ => "keys clash",
    };
    let mean = |x: &Aura| x.bars.iter().map(|b| b.energy).sum::<f32>() / x.bars.len().max(1) as f32;
    let step = mean(b) - mean(a);
    let energy = if step > 0.08 {
        "up"
    } else if step < -0.08 {
        "down"
    } else {
        "level"
    };
    format!("{tempo}, {key}, energy {energy}")
}

fn shape(p: &Plan) -> &'static str {
    super::seamplan::Shape::of(p).name()
}

impl Taste {
    /// A plan made for a pair, by its id, for the thumb its mix may get.
    pub fn planned(&mut self, id: u32, a: &Aura, b: &Aura, p: &Plan) {
        self.planned.retain(|(i, _)| *i != id);
        self.planned.push((id, [shape(p).to_string(), pair(a, b)]));
        let n = self.planned.len();
        self.planned.drain(..n.saturating_sub(16));
    }

    /// The mix of plan `id` starts: a thumb from now is on it.
    pub fn begun(&mut self, id: u32) {
        if let Some(i) = self.planned.iter().position(|(p, _)| *p == id) {
            self.last = Some(self.planned.remove(i).1);
            self.word = None;
        }
    }

    fn add(&mut self, key: String, r: f32, now: u64) {
        let m = self.marks.get(&key).copied().unwrap_or_default().faded(now);
        self.marks.insert(key, Mark { sum: m.sum + r.clamp(-1.0, 1.0), n: m.n + 1.0, at: now });
    }

    /// A thumb on the mix heard last, -3 (held down) to 3 (held up), a held thumb as that many: its shape in that
    /// kind of pair learns it, and the shape anywhere half as much. One word a mix: the latest stands, the one
    /// before taken back, so taps in a row (30 in 12 s on the phone) are learnt once.
    pub fn thumb(&mut self, r: f32, now: u64) -> Word {
        let Some([shape, pair]) = self.last.clone() else { return Word::NoMix };
        let keys = [format!("move\t{shape}\t{pair}"), format!("move\t{shape}")];
        let had = match &self.word {
            Some((w, _)) if *w == r => return Word::Same,
            Some((_, before)) => {
                for (k, m) in before.clone() {
                    match m {
                        Some(m) => self.marks.insert(k, m),
                        None => self.marks.remove(&k),
                    };
                }
                true
            }
            None => false,
        };
        let before = keys.clone().map(|k| {
            let m = self.marks.get(&k).copied();
            (k, m)
        });
        self.word = Some((r, before));
        for _ in 0..(r.abs().round() as usize).max(1) {
            self.add(keys[0].clone(), r.signum(), now);
            self.add(keys[1].clone(), r.signum() * 0.5, now);
        }
        if had { Word::Changed } else { Word::Learnt }
    }

    /// How much the listener's word leans for `p` on this pair, -1 to 1: the pair's kind first, the shape anywhere
    /// as a softer guess.
    pub fn lean(&self, a: &Aura, b: &Aura, p: &Plan, now: u64) -> f32 {
        let get = |k: String| self.marks.get(&k).map_or(0.0, |m| m.lean(now));
        let s = shape(p);
        (get(format!("move\t{s}\t{}", pair(a, b))) + 0.5 * get(format!("move\t{s}"))).clamp(-1.0, 1.0)
    }

    /// A heart or a thumb on a song, `song` its [`crate::related::song_key`] and `artist` as it sounds.
    pub fn song(&mut self, song: &str, artist: &str, r: f32, now: u64) {
        if !song.is_empty() {
            self.add(format!("song\t{song}"), r, now);
        }
        if !artist.is_empty() {
            self.add(format!("artist\t{artist}"), r * 0.5, now);
        }
    }

    /// How the listener leans to a song, -1 to 1: its own word, and its artist's at half.
    pub fn song_lean(&self, song: &str, artist: &str, now: u64) -> f32 {
        let get = |k: String| self.marks.get(&k).map_or(0.0, |m| m.lean(now));
        (get(format!("song\t{song}")) + 0.5 * get(format!("artist\t{artist}"))).clamp(-1.0, 1.0)
    }

    fn to_text(&self) -> String {
        self.marks.iter().map(|(k, m)| format!("{k}\t{}\t{}\t{}\n", m.sum, m.n, m.at)).collect()
    }

    fn from_text(text: &str) -> HashMap<String, Mark> {
        let mut out = HashMap::new();
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let [key @ .., sum, n, at] = f.as_slice() else { continue };
            let (Ok(sum), Ok(n), Ok(at)) = (sum.parse::<f32>(), n.parse::<f32>(), at.parse::<u64>()) else { continue };
            if key.len() >= 2 && sum.is_finite() && n.is_finite() {
                out.insert(key.join("\t"), Mark { sum, n, at });
            }
        }
        out
    }

    fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(FILE)).ok());
        self.marks = Self::from_text(text.as_deref().unwrap_or_default());
    }

    fn save(&self) {
        let Some(d) = crate::store::dir() else { return };
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join(FILE), self.to_text());
    }
}

/// Seconds since the epoch.
pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The shared taste, loaded once; `f` runs on it and what it learnt is kept when `keep`.
pub fn with<T>(keep: bool, f: impl FnOnce(&mut Taste) -> T) -> T {
    static T: Mutex<Option<Taste>> = Mutex::new(None);
    let mut g = T.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let t = g.get_or_insert_with(Taste::default);
    t.load();
    let out = f(t);
    if keep {
        t.save();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aura(bpm: f64, energy: f32) -> Aura {
        Aura {
            bpm,
            grid: true,
            confidence: 0.8,
            key: Some(sugar_analysis::Key { tonic: 0, minor: true }),
            bar: 2.0,
            meter: 4,
            first: 0.0,
            length: 192.0,
            bars: vec![crate::flow::Bar { energy, bass: 0.4, bright: 0.2, vocal: 0.0 }; 96],
            phrases: Vec::new(),
            lufs: None,
            intro: crate::flow::Edge::Beat,
            outro: crate::flow::Edge::Beat,
            genre: None,
            stems: false,
        }
    }

    #[test]
    fn a_thumb_down_lowers_that_shape_in_like_pairs_and_fades() {
        let (a, b, far) = (aura(124.0, 0.5), aura(124.5, 0.7), aura(90.0, 0.5));
        let p = crate::flow::edit_plan(&a, 10.0, 20.0);
        let mut t = Taste::default();
        t.planned(7, &a, &b, &p);
        t.begun(7);
        assert_eq!(t.thumb(-1.0, 1_000), Word::Learnt);
        let same = t.lean(&a, &b, &p, 1_000);
        let other = t.lean(&a, &far, &p, 1_000);
        assert!(same < other && other < 0.0, "{same} {other}");
        let later = t.lean(&a, &b, &p, 1_000 + 90 * 86_400);
        assert!(later > same && later < 0.0);
        // A like on the same mix takes the dislike back: the latest word stands.
        assert_eq!(t.thumb(1.0, 1_000), Word::Changed);
        assert!(t.lean(&a, &b, &p, 1_000) > 0.0);
    }

    /// The log's 'flow: feedback +1.0 on the last transition, learnt for that mix in such pairs' 30 times in 12 s:
    /// one tap on the phone was learnt dozens of times.
    #[test]
    fn taps_in_a_row_on_one_mix_are_learnt_once() {
        let (a, b) = (aura(124.0, 0.5), aura(124.5, 0.7));
        let p = crate::flow::edit_plan(&a, 10.0, 20.0);
        let mut t = Taste::default();
        t.planned(1, &a, &b, &p);
        t.begun(1);
        assert_eq!(t.thumb(1.0, 1_000), Word::Learnt);
        let once = t.marks.clone();
        for _ in 0..30 {
            assert_eq!(t.thumb(1.0, 1_000), Word::Same);
        }
        assert_eq!(t.marks, once, "thirty taps learn what one did");
        // Held up to three, then back to one: the word given last is what is kept.
        assert_eq!(t.thumb(3.0, 1_000), Word::Changed);
        assert_eq!(t.thumb(1.0, 1_000), Word::Changed);
        assert_eq!(t.marks, once);
        // The next mix takes a word of its own.
        t.planned(2, &a, &b, &p);
        t.begun(2);
        assert_eq!(t.thumb(1.0, 1_000), Word::Learnt);
        assert!(t.marks.values().any(|m| m.n > once.values().map(|m| m.n).fold(0.0, f32::max)));
    }

    #[test]
    fn no_thumb_without_a_mix_and_the_file_reads_back() {
        let mut t = Taste::default();
        assert_eq!(t.thumb(1.0, 5), Word::NoMix);
        t.song("song x", "artist y", -1.0, 5);
        assert!(t.song_lean("song x", "artist y", 5) < t.song_lean("other", "artist y", 5));
        assert!(t.song_lean("other", "artist y", 5) < 0.0);
        assert_eq!(Taste::from_text(&t.to_text()), t.marks);
    }
}
