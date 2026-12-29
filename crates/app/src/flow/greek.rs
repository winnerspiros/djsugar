//! Greek song facts and set order, read from `flow-train/data/greek_facts.json` and `greek_set_prior.json`
//! (built by `flow-train/scripts/greek_facts.py`): a song's genre, meter and felt tempo by ISRC or artist and
//! title, and how sets move between genres, in waves, with which technique. Data only, no names in code.

use std::collections::HashMap;
use std::sync::OnceLock;

const FACTS: &str = include_str!("../../../../flow-train/data/greek_facts.json");
const PRIOR: &str = include_str!("../../../../flow-train/data/greek_set_prior.json");

/// What the table says of one song; 0 or empty where it says nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub genre: String,
    pub sub: String,
    /// Bar length as counted in the table: 9 (9/8), 7 (7/8), 4 or 2 even; 0 not known.
    pub meter: u8,
    pub dance: String,
    pub bpm: f32,
    /// The tempo it is felt at (trap's half time), where a tempo is known.
    pub felt: f32,
    /// Its place by streams on the Greek chart, 0 not charted.
    pub rank: u32,
    pub year: u16,
    pub synced: bool,
}

impl Song {
    /// A 9/8 or 7/8 song: played whole, never beatmatched.
    pub fn odd(&self) -> bool {
        matches!(self.meter, 7 | 9)
    }
}

#[derive(Default)]
struct Table {
    songs: Vec<Song>,
    by_isrc: HashMap<String, usize>,
    by_name: HashMap<String, usize>,
    /// Each artist's most common genre, for songs the table does not hold.
    artist: HashMap<String, String>,
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(FACTS).unwrap_or_default();
        let mut t = Table::default();
        let mut counts: HashMap<String, HashMap<String, u32>> = HashMap::new();
        for s in v["songs"].as_array().into_iter().flatten() {
            let text = |k: &str| s[k].as_str().unwrap_or_default().to_owned();
            let num = |k: &str| s[k].as_f64().unwrap_or(0.0);
            let song = Song {
                genre: text("genre"),
                sub: text("sub"),
                meter: num("meter") as u8,
                dance: text("dance"),
                bpm: num("bpm") as f32,
                felt: num("felt_bpm") as f32,
                rank: num("rank") as u32,
                year: num("year") as u16,
                synced: s["synced"].as_bool().unwrap_or(false),
            };
            let key = text("k");
            if let Some((a, _)) = key.split_once('|').filter(|(a, _)| !a.is_empty()) {
                *counts.entry(a.to_owned()).or_default().entry(song.genre.clone()).or_default() += 1;
            }
            let i = t.songs.len();
            if let Some(isrc) = s["isrc"].as_str() {
                t.by_isrc.insert(isrc.to_uppercase(), i);
            }
            t.by_name.insert(key, i);
            t.songs.push(song);
        }
        for (a, g) in counts {
            if let Some((genre, _)) = g.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0))) {
                t.artist.insert(a, genre);
            }
        }
        t
    })
}

/// The song by its ISRC, else by artist and title (each credited artist tried), else by title alone for the
/// table's songs of no artist (traditional ones).
pub fn find(isrc: &str, artist: &str, title: &str) -> Option<&'static Song> {
    let t = table();
    let title = norm(title);
    let by_isrc = (!isrc.is_empty()).then(|| t.by_isrc.get(&isrc.trim().to_uppercase())).flatten();
    let named = || credited(artist).find_map(|a| t.by_name.get(&format!("{a}|{title}")));
    let i =
        by_isrc.or_else(named).or_else(|| (title.len() >= 6).then(|| t.by_name.get(&format!("|{title}"))).flatten());
    i.map(|&i| &t.songs[i])
}

/// The artist's usual genre in the table, for a song it does not hold.
pub fn artist_genre(artist: &str) -> Option<&'static str> {
    let t = table();
    credited(artist).find_map(|a| t.artist.get(&a)).map(String::as_str)
}

fn credited(artist: &str) -> impl Iterator<Item = String> + '_ {
    let whole = std::iter::once(norm(artist));
    let parts = artist.split([',', '&', '/']).flat_map(|p| p.split(" x ")).map(norm);
    whole.chain(parts).filter(|a| !a.is_empty())
}

/// Lower-case ASCII letters and digits of the transliterated text, without (...) or [...] and a " - ..." or
/// " feat ..." tail: the key `greek_facts.py` writes.
pub fn norm(s: &str) -> String {
    let mut t: String = s.to_lowercase().chars().map(plain).collect();
    for (g, l) in DIGRAPHS {
        t = t.replace(g, l);
    }
    let mut out = String::new();
    for c in t.chars() {
        match LETTERS.iter().find(|(g, _)| *g == c) {
            Some((_, l)) => out.push_str(l),
            None => out.push(c),
        }
    }
    let mut kept = String::new();
    let mut depth = 0;
    for c in out.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => kept.push(c),
            _ => {}
        }
    }
    let cut = [" - ", " feat. ", " feat ", " ft. ", " ft "].iter().filter_map(|p| kept.find(p)).min();
    kept[..cut.unwrap_or(kept.len())].chars().filter(char::is_ascii_alphanumeric).collect()
}

const DIGRAPHS: [(&str, &str); 10] = [
    ("ου", "ou"),
    ("αι", "ai"),
    ("ει", "ei"),
    ("οι", "oi"),
    ("μπ", "b"),
    ("ντ", "d"),
    ("γκ", "gk"),
    ("γγ", "ng"),
    ("τσ", "ts"),
    ("τζ", "tz"),
];

const LETTERS: [(char, &str); 25] = [
    ('α', "a"),
    ('β', "v"),
    ('γ', "g"),
    ('δ', "d"),
    ('ε', "e"),
    ('ζ', "z"),
    ('η', "i"),
    ('θ', "th"),
    ('ι', "i"),
    ('κ', "k"),
    ('λ', "l"),
    ('μ', "m"),
    ('ν', "n"),
    ('ξ', "x"),
    ('ο', "o"),
    ('π', "p"),
    ('ρ', "r"),
    ('σ', "s"),
    ('ς', "s"),
    ('τ', "t"),
    ('υ', "y"),
    ('φ', "f"),
    ('χ', "ch"),
    ('ψ', "ps"),
    ('ω', "o"),
];

/// A letter without its accent, Greek or Latin.
fn plain(c: char) -> char {
    match c {
        'ά' => 'α',
        'έ' => 'ε',
        'ή' => 'η',
        'ί' | 'ϊ' | 'ΐ' => 'ι',
        'ό' => 'ο',
        'ύ' | 'ϋ' | 'ΰ' => 'υ',
        'ώ' => 'ω',
        'à'..='å' => 'a',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        _ => c,
    }
}

/// How sets move between genres: the odds of each next genre, the technique of each move, wave lengths, blend
/// bars and tempo bands, from Greek mix tracklists and the research rules.
#[derive(Clone, Debug, Default)]
pub struct Prior {
    odds: HashMap<String, HashMap<String, f32>>,
    technique: HashMap<String, HashMap<String, String>>,
    waves: HashMap<String, (usize, usize)>,
    blend: HashMap<String, (f64, f64)>,
    /// Felt tempo band and how analysers read it: "half" (doubled), "double" or "same".
    tempo: HashMap<String, (f32, f32, String)>,
    whole: Vec<String>,
    /// The tempo ratio an odd-meter song may meet besides 1:1 and 2:1.
    pub odd_ratio: f32,
}

/// The set prior, read once.
pub fn prior() -> &'static Prior {
    static P: OnceLock<Prior> = OnceLock::new();
    P.get_or_init(|| Prior::parse(PRIOR))
}

impl Prior {
    fn parse(text: &str) -> Prior {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let obj = |k: &str| v[k].as_object().cloned().unwrap_or_default();
        let pair =
            |x: &serde_json::Value, a: &str, b: &str| (x[a].as_f64().unwrap_or(0.0), x[b].as_f64().unwrap_or(0.0));
        let mut p = Prior { odd_ratio: v["odd_ratio"].as_f64().unwrap_or(1.5) as f32, ..Prior::default() };
        for (a, row) in obj("odds") {
            let row = row.as_object().into_iter().flatten().map(|(b, x)| (b.clone(), x.as_f64().unwrap_or(0.0) as f32));
            p.odds.insert(a, row.collect());
        }
        for (a, row) in obj("technique") {
            let row = row.as_object().into_iter().flatten().map(|(b, x)| (b.clone(), x.as_str().unwrap_or("").into()));
            p.technique.insert(a, row.collect());
        }
        for (g, w) in obj("waves") {
            let (lo, hi) = pair(&w, "min", "max");
            p.waves.insert(g, (lo as usize, hi as usize));
        }
        for (g, b) in obj("blend_bars") {
            p.blend.insert(g, (b[0].as_f64().unwrap_or(0.0), b[1].as_f64().unwrap_or(64.0)));
        }
        for (g, t) in obj("tempo") {
            let (lo, hi) = pair(&t, "lo", "hi");
            p.tempo.insert(g, (lo as f32, hi as f32, t["analysed"].as_str().unwrap_or("same").into()));
        }
        p.whole = v["whole"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(Into::into)).collect();
        p
    }

    /// How well `next` follows the genres heard (newest last), 0 to 1: the odds against the likeliest next
    /// genre, staying past the wave's longest or leaving before its shortest counted down. None unknown.
    pub fn flow(&self, heard: &[&str], next: &str) -> Option<f32> {
        let last = *heard.last()?;
        let row = self.odds.get(last)?;
        let best = row.values().copied().fold(0.0, f32::max);
        let odds = *row.get(next)? / best.max(1e-6);
        let run = heard.iter().rev().take_while(|g| **g == last).count();
        let (lo, hi) = self.waves.get(last).copied().unwrap_or((1, usize::MAX));
        let wave = match () {
            () if next == last && run >= hi => 0.3,
            () if next != last && run < lo => 0.5,
            () => 1.0,
        };
        Some(odds * wave)
    }

    /// How a set crosses from genre `a` to `b`: "blend", "cut", "echo" or "vocal_intro".
    pub fn technique(&self, a: &str, b: &str) -> Option<&str> {
        self.technique.get(a)?.get(b).map(String::as_str)
    }

    /// A genre played nearly whole and entered by a cut or its vocal intro.
    pub fn whole(&self, genre: Option<&str>) -> bool {
        genre.is_some_and(|g| self.whole.iter().any(|w| w == g))
    }

    /// The bars a blend into or out of these genres may last, the tighter of the two known.
    pub fn blend_bars(&self, a: Option<&str>, b: Option<&str>) -> Option<(f64, f64)> {
        let band = |g: Option<&str>| g.and_then(|g| self.blend.get(g)).copied();
        match (band(a), band(b)) {
            (Some(x), Some(y)) => Some((x.0.max(y.0).min(x.1.min(y.1)), x.1.min(y.1))),
            (x, y) => x.or(y),
        }
    }

    /// The tempo `bpm` is felt at in `genre`: halved or doubled into its band where analysers misread it.
    pub fn felt(&self, genre: &str, bpm: f32) -> f32 {
        let Some((lo, hi, read)) = self.tempo.get(genre) else { return bpm };
        let off = |x: f32| if x < *lo { lo - x } else { (x - hi).max(0.0) };
        let tries: &[f32] = if read == "same" { &[1.0] } else { &[0.5, 1.0, 2.0] };
        let best = tries.iter().map(|f| bpm * f).min_by(|x, y| off(*x).total_cmp(&off(*y))).unwrap_or(bpm);
        // Folded only into the band (a tenth either side): trap heard at 101 was 'felt' at 50, outside it too.
        if off(best) <= 0.1 * hi { best } else { bpm }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_match_the_generator() {
        assert_eq!(norm("Ζεϊμπέκικο της Ευδοκίας"), "zeibekikotiseydokias");
        assert_eq!(norm("MA BELLA (feat. X)"), "mabella");
        assert_eq!(norm("Allou - Remix"), "allou");
    }

    #[test]
    fn the_prior_reads_waves_and_bands() {
        let p = prior();
        assert!(p.whole(Some("kapsoura")) && !p.whole(Some("trap")));
        assert_eq!(p.felt("trap", 140.0), 70.0);
        // The log's 'flow pick ... 50 bpm 7A after 50 bpm 9B' for songs heard at 100 and 101.
        assert_eq!(p.felt("trap", 101.0), 101.0);
        assert_eq!(p.felt("trap", 173.2), 86.6);
        assert_eq!(p.felt("pop", 124.0), 124.0);
        let five = ["kapsoura"; 9];
        assert!(p.flow(&five, "kapsoura") < p.flow(&five[..3], "kapsoura"), "a wave ends");
        assert!(p.flow(&["kapsoura"], "laiko") < p.flow(&["kapsoura"], "kapsoura"));
        assert_eq!(p.technique("trap", "kapsoura"), Some("vocal_intro"));
        assert!(p.blend_bars(Some("trap"), None).is_some_and(|(_, hi)| hi <= 8.0));
    }
}
