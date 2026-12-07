//! A song's genre and style from its artist and name, no account needed: MusicBrainz's tags and the artist's
//! country, Apple Music's genre and Deezer's, weighed as words into one vocabulary, with a country's own
//! styles (Greek laiko, kapsoura, trap, drill) where the artist is from there or sings in its script.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http::{agent, read};
use crate::soundcloud::encode;
use crate::{Error, Result};

const TIMEOUT: Duration = Duration::from_secs(12);
const AGENT: &str = "DJSugar/0.1 (https://github.com/winnerspiros/djsugar)";

/// A song's genre: the broad family (`Hip-Hop`), and the style (`Greek Drill`), the same when no finer one
/// is known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Genre {
    pub main: String,
    pub style: String,
}

fn get(url: &str) -> Result<Value> {
    let req = agent().get(url).header("User-Agent", AGENT).config().timeout_global(Some(TIMEOUT)).build();
    let (status, body) = read(req.call())?;
    if status >= 400 {
        return Err(Error::Status(status));
    }
    serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))
}

/// MusicBrainz serves one ask a second from each caller.
fn musicbrainz(url: &str) -> Result<Value> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(t) = *last {
            std::thread::sleep(Duration::from_millis(1100).saturating_sub(t.elapsed()));
        }
        *last = Some(Instant::now());
    }
    get(url)
}

/// What the sources say of a song: the words they call it by, and what tells where it is from.
#[derive(Debug, Default)]
struct Said {
    /// Each word or phrase with how much it is believed.
    words: Vec<(String, f32)>,
    country: String,
}

impl Said {
    fn add(&mut self, w: &str, weight: f32) {
        let w = w.trim().to_lowercase();
        if !w.is_empty() {
            self.words.push((w, weight));
        }
    }
}

/// Finds the genre of `title` by `artist`; nothing when no source knows either.
pub fn find(artist: &str, title: &str) -> Option<Genre> {
    find_with(artist, title, &[])
}

/// As [`find`], with genres already known of the artist (Spotify's, fine-grained: "greek drill") weighed
/// above the rest.
pub fn find_with(artist: &str, title: &str, known: &[String]) -> Option<Genre> {
    weigh(artist, title, known, false)
}

/// As [`find_with`], quick enough for a list being scrolled: one ask of Deezer and one of Apple Music at once,
/// not MusicBrainz's one a second nor Audiomack's.
pub fn quick(artist: &str, title: &str, known: &[String]) -> Option<Genre> {
    weigh(artist, title, known, true)
}

fn weigh(artist: &str, title: &str, known: &[String], quick: bool) -> Option<Genre> {
    let mut said = Said::default();
    for g in known {
        said.add(g, 3.0);
    }
    let artist = artist.trim();
    if !artist.is_empty() && !quick {
        let q = format!("https://musicbrainz.org/ws/2/artist?query=artist:%22{}%22&fmt=json&limit=1", encode(artist));
        if let Ok(v) = musicbrainz(&q)
            && let Some(a) = v["artists"].get(0)
            && a["score"].as_u64().unwrap_or(0) >= 95
            && same(a["name"].as_str(), artist)
        {
            said.country = a["country"].as_str().unwrap_or_default().to_owned();
            if let Some(area) = a["area"]["name"].as_str()
                && said.country.is_empty()
            {
                said.country = area.to_owned();
            }
            said.add(a["disambiguation"].as_str().unwrap_or_default(), 2.0);
            for t in a["tags"].as_array().into_iter().flatten() {
                let n = t["count"].as_f64().unwrap_or(1.0).clamp(1.0, 10.0) as f32;
                said.add(t["name"].as_str().unwrap_or_default(), 1.0 + n * 0.3);
            }
        }
    }
    // Only answers about this artist count: a search gives near names when it has nothing better.
    let q = encode(&format!("{artist} {title}"));
    if let Ok(v) = get(&format!("https://itunes.apple.com/search?term={q}&entity=song&limit=5"))
        && let Some(r) = v["results"].as_array().into_iter().flatten().find(|r| same(r["artistName"].as_str(), artist))
    {
        said.add(r["primaryGenreName"].as_str().unwrap_or_default(), 2.5);
    }
    if let Ok(v) = get(&format!("https://api.deezer.com/search?q={q}&limit=5"))
        && let Some(hit) =
            v["data"].as_array().into_iter().flatten().find(|h| same(h["artist"]["name"].as_str(), artist))
        && let Some(album) = hit["album"]["id"].as_u64()
        && let Ok(a) = get(&format!("https://api.deezer.com/album/{album}"))
    {
        for g in a["genres"]["data"].as_array().into_iter().flatten() {
            said.add(g["name"].as_str().unwrap_or_default(), 1.2);
        }
    }
    // Audiomack files each song under one genre, and knows many no other source does.
    if !quick && let Ok(Some(genre)) = crate::audiomack::Audiomack::default().genre(artist, title) {
        said.add(&genre.replace('-', " "), 1.5);
    }
    // A remix names its style in brackets: "(Tech House Remix)"; the rest of a title says nothing of genre.
    for part in title.split(['(', '[']).skip(1) {
        let part = part.split([')', ']']).next().unwrap_or_default().to_lowercase();
        if part.contains("mix") || part.contains("edit") {
            said.add(&part, 1.0);
        }
    }
    if greek(artist) || greek(title) {
        said.add("greek", 2.0);
    }
    judge(&said)
}

/// Whether a source's artist is the one asked about, its name read without case or accents.
fn same(found: Option<&str>, artist: &str) -> bool {
    let plain = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (found, artist) = (plain(found.unwrap_or_default()), plain(artist));
    !artist.is_empty() && (found.contains(&artist) || (found.len() >= 3 && artist.contains(&found)))
}

/// Whether `s` is written mostly in the Greek alphabet.
fn greek(s: &str) -> bool {
    let letters = s.chars().filter(|c| c.is_alphabetic()).count();
    let greek =
        s.chars().filter(|c| ('\u{370}'..='\u{3ff}').contains(c) || ('\u{1f00}'..='\u{1fff}').contains(c)).count();
    letters > 0 && greek * 2 >= letters
}

/// The families, each with the words that call a song one of them.
const FAMILIES: &[(&str, &[&str])] = &[
    ("Hip-Hop", &["hip hop", "hip-hop", "rap", "trap", "drill", "grime", "boom bap", "rapper"]),
    (
        "Electronic",
        &[
            "electronic",
            "electro",
            "edm",
            "dance",
            "house",
            "techno",
            "trance",
            "dubstep",
            "drum and bass",
            "dnb",
            "garage",
            "breakbeat",
        ],
    ),
    ("Pop", &["pop", "dance-pop", "synthpop", "k-pop"]),
    ("R&B", &["r&b", "rnb", "soul", "funk", "r&b/soul"]),
    ("Rock", &["rock", "metal", "punk", "indie", "alternative", "grunge", "hard rock"]),
    ("Latin", &["latin", "reggaeton", "bachata", "salsa", "dembow", "urbano"]),
    ("Reggae", &["reggae", "dancehall", "dub", "ska"]),
    ("Jazz", &["jazz", "swing", "bebop"]),
    ("Classical", &["classical", "orchestral", "opera", "baroque"]),
    ("Country", &["country", "bluegrass", "americana"]),
    ("Folk", &["folk", "traditional", "world", "singer/songwriter", "acoustic"]),
    ("Afro", &["afrobeats", "afrobeat", "amapiano", "afropop"]),
    ("Soundtrack", &["soundtrack", "score", "film"]),
];

/// Styles of a family named by a word, said the same in every country.
const STYLES: &[(&str, &str, &str)] = &[
    ("drill", "Hip-Hop", "Drill"),
    ("trap", "Hip-Hop", "Trap"),
    ("boom bap", "Hip-Hop", "Boom Bap"),
    ("grime", "Hip-Hop", "Grime"),
    ("deep house", "Electronic", "Deep House"),
    ("tech house", "Electronic", "Tech House"),
    ("afro house", "Electronic", "Afro House"),
    ("progressive house", "Electronic", "Progressive House"),
    ("house", "Electronic", "House"),
    ("techno", "Electronic", "Techno"),
    ("trance", "Electronic", "Trance"),
    ("drum and bass", "Electronic", "Drum & Bass"),
    ("dubstep", "Electronic", "Dubstep"),
    ("reggaeton", "Latin", "Reggaeton"),
    ("amapiano", "Afro", "Amapiano"),
    ("synthpop", "Pop", "Synth-pop"),
    ("k-pop", "Pop", "K-Pop"),
    ("metal", "Rock", "Metal"),
    ("punk", "Rock", "Punk"),
    ("indie", "Rock", "Indie"),
];

/// Greece's own music: words for it (in Latin and Greek letters) and the family and style they name.
const GREEK: &[(&str, &str, &str)] = &[
    ("laiko", "Greek", "Laiko"),
    ("laïko", "Greek", "Laiko"),
    ("λαϊκό", "Greek", "Laiko"),
    ("λαικο", "Greek", "Laiko"),
    ("skyladiko", "Greek", "Skyladiko"),
    ("σκυλάδικο", "Greek", "Skyladiko"),
    ("kapsoura", "Greek", "Kapsoura"),
    ("καψούρα", "Greek", "Kapsoura"),
    ("nisiotika", "Greek", "Nisiotika"),
    ("νησιώτικα", "Greek", "Nisiotika"),
    ("rebetiko", "Greek", "Rebetiko"),
    ("rembetiko", "Greek", "Rebetiko"),
    ("ρεμπέτικο", "Greek", "Rebetiko"),
    ("entechno", "Greek", "Entechno"),
    ("έντεχνο", "Greek", "Entechno"),
    ("dimotika", "Greek", "Dimotika"),
    ("δημοτικά", "Greek", "Dimotika"),
    ("pontic", "Greek", "Pontiaka"),
    ("ποντιακά", "Greek", "Pontiaka"),
    ("zeibekiko", "Greek", "Zeibekiko"),
    ("ζεϊμπέκικο", "Greek", "Zeibekiko"),
];

fn has(text: &str, word: &str) -> bool {
    // Whole words only: "rap" is not in "trapeze", "pop" not in "popcorn".
    text.match_indices(word).any(|(i, _)| {
        let before = text[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after = text[i + word.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        before && after
    })
}

fn judge(said: &Said) -> Option<Genre> {
    let from_greece = matches!(said.country.as_str(), "GR" | "CY" | "Greece" | "Cyprus")
        || said.words.iter().any(|(w, _)| has(w, "greek") || has(w, "greece") || has(w, "ελληνικ"));
    // A country's own style named outright wins: laiko is laiko whatever else it is.
    if from_greece {
        let mut best: Option<(&str, f32)> = None;
        for &(word, _, style) in GREEK {
            let weight: f32 = said.words.iter().filter(|(w, _)| has(w, word)).map(|(_, k)| k).sum();
            if weight > 0.0 && best.is_none_or(|b| weight > b.1) {
                best = Some((style, weight));
            }
        }
        if let Some((style, _)) = best {
            return Some(Genre { main: "Greek".into(), style: style.into() });
        }
    }
    let mut scores: Vec<(&str, f32)> = FAMILIES
        .iter()
        .map(|&(family, words)| {
            let s = said.words.iter().map(|(w, k)| if words.iter().any(|x| has(w, x)) { *k } else { 0.0 }).sum();
            (family, s)
        })
        .collect();
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (main, score) = *scores.first()?;
    if score <= 0.0 {
        return from_greece.then(|| Genre { main: "Greek".into(), style: "Greek Pop".into() });
    }
    let mut style = STYLES
        .iter()
        .filter(|(_, family, _)| *family == main)
        .map(|&(word, _, style)| {
            // The longer of two words on one tag is the finer: tech house over house.
            let weight = said.words.iter().filter(|(w, _)| has(w, word)).map(|(_, k)| k).sum::<f32>();
            (style, if weight > 0.0 { weight + word.len() as f32 * 1e-3 } else { 0.0 })
        })
        .filter(|s| s.1 > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or_else(|| main.to_owned(), |s| s.0.to_owned());
    let mut main = main.to_owned();
    if from_greece {
        // Greece's take on a family: Greek Trap, Greek Hip-Hop, Greek Pop.
        style = format!("Greek {style}");
        if main == "Pop" || main == "Folk" {
            main = "Greek".into();
        }
    }
    Some(Genre { main, style })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(country: &str, words: &[(&str, f32)]) -> Said {
        Said { words: words.iter().map(|(w, k)| ((*w).to_owned(), *k)).collect(), country: country.into() }
    }

    #[test]
    fn a_greek_rapper_is_greek_hip_hop_and_his_drill_greek_drill() {
        let g = judge(&said("GR", &[("greek rapper", 2.0), ("hip-hop/rap", 1.5)])).unwrap();
        assert_eq!((g.main.as_str(), g.style.as_str()), ("Hip-Hop", "Greek Hip-Hop"));
        let g = judge(&said("GR", &[("drill", 2.0), ("hip-hop/rap", 1.5)])).unwrap();
        assert_eq!(g.style, "Greek Drill");
    }

    #[test]
    fn a_country_style_of_its_own_wins_over_the_family() {
        let g = judge(&said("", &[("greek", 2.0), ("laïko", 1.3), ("pop", 1.5)])).unwrap();
        assert_eq!((g.main.as_str(), g.style.as_str()), ("Greek", "Laiko"));
        let g = judge(&said("GR", &[("pop", 1.5)])).unwrap();
        assert_eq!((g.main.as_str(), g.style.as_str()), ("Greek", "Greek Pop"));
    }

    #[test]
    fn words_count_only_whole() {
        assert!(has("hip-hop/rap", "rap"));
        assert!(!has("trapeze artist", "rap"));
        let g = judge(&said("US", &[("tech house", 1.2), ("dance", 1.5)])).unwrap();
        assert_eq!((g.main.as_str(), g.style.as_str()), ("Electronic", "Tech House"));
    }

    #[test]
    fn only_the_artist_asked_about_counts() {
        assert!(same(Some("SNIK"), "Snik"));
        assert!(same(Some("Trannos & Light"), "Trannos"));
        assert!(!same(Some("Snoop Dogg"), "Snik"));
    }

    #[test]
    fn greek_letters_tell_greece() {
        assert!(greek("Σε θέλω διπλά μου"));
        assert!(!greek("Se Thelo Dipla Mou"));
    }
}
