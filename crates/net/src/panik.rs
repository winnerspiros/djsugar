//! Panik Records, the Greek label, from its own site and with no account: every song the site plays is a file in
//! its library, which is searched by name and gives each song's artist, album, picture and whole sound. A few
//! songs the library keeps to itself are read off the site's playlists instead.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, net, read};
use crate::{Error, Hit, Result};

const LIBRARY: &str = "https://panikmusic.gr/wp-json/wp/v2/media";
/// Where the site keeps its files: nothing is fetched from anywhere else.
const SITE: &str = "https://panikmusic.gr";
const FILES: &str = "https://panikmusic.gr/wp-content/uploads/";
const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const PAGE: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(15);
/// What the site calls a song's length, as it spells it.
const LENGTH: &str = concat!("len", "ght");
/// How many playlists, and how many songs, are asked about at once.
const SHELF: usize = 40;
const ASKED: usize = 100;

/// The songs only the playlists have, each with where its sound is; read once, the first time they are wanted.
static APART: Mutex<Option<Vec<(Hit, String)>>> = Mutex::new(None);

#[derive(Debug, Default)]
pub struct Panik;

impl Panik {
    /// A page of the songs named like `query`, or of the newest when it is empty; `more` is the next page's number.
    /// The site writes its Greek names in Latin letters, so words asked in Greek are found as it would write them.
    pub fn search(&self, query: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let mut page: usize = more.and_then(|m| m.parse().ok()).unwrap_or(1);
        let greek = query.chars().any(is_greek);
        let words: Vec<Vec<(String, bool)>> = query.split_whitespace().map(latin).collect();
        let (asked, wanted) = if greek {
            let whole = |w: &Vec<(String, bool)>| w.iter().map(|(piece, _)| piece.as_str()).collect::<String>();
            (
                words.iter().filter_map(|w| sure(w)).collect::<Vec<_>>().join(" "),
                words.iter().map(|w| fold(&whole(w))).collect(),
            )
        } else {
            (query.trim().to_owned(), Vec::new())
        };
        let fields = "id,title,source_url,media_details,_links,_embedded";
        // The site is asked only the letters it surely writes, so a page may hold none of what was meant.
        for _ in 0..4 {
            let v = get(&format!(
                "{LIBRARY}?media_type=audio&per_page={PAGE}&page={page}&_embed=wp:featuredmedia&_fields={fields}&search={}",
                crate::soundcloud::encode(&asked)
            ))?;
            let all = v.as_array().map_or(&[][..], Vec::as_slice);
            // With nothing to look for in the names, none is folded.
            let meant = |h: &Hit| {
                wanted.is_empty() || {
                    let name = fold(&format!("{} {}", h.artist, h.title));
                    wanted.iter().all(|w: &String| name.contains(w.as_str()))
                }
            };
            let mut hits: Vec<Hit> = all.iter().filter_map(song).filter(meant).collect();
            if more.is_none() && page == 1 {
                let mut theirs = apart_like(query, &wanted);
                theirs.append(&mut hits);
                hits = theirs;
            }
            page += 1;
            // The site leaves out of a page the songs it keeps to itself, so only an empty one is the last.
            let next = (!all.is_empty()).then(|| page.to_string());
            if !hits.is_empty() || next.is_none() {
                return Ok((hits, next));
            }
        }
        Ok((Vec::new(), Some(page.to_string())))
    }

    /// Downloads the song's sound.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Refused("Not a Panik song".into()));
        }
        let to = dir.join(format!("panik-{id}.mp3"));
        if to.is_file() {
            return Ok(to);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let url = match get(&format!("{LIBRARY}/{id}?_fields=source_url")) {
            Ok(v) => v["source_url"].as_str().filter(|u| sound(u)).map(str::to_owned),
            // The library keeps this one to itself.
            Err(Error::Status(401 | 403 | 404)) => {
                let mut apart = APART.lock().unwrap_or_else(PoisonError::into_inner);
                if apart.is_none() {
                    *apart = Some(playlists()?);
                }
                apart.iter().flatten().find(|(hit, _)| hit.id == id).map(|(_, url)| url.clone())
            }
            Err(e) => return Err(e),
        };
        let url = url.ok_or(Error::Parse("no stream"))?;
        crate::http::download(&url, &[("User-Agent", AGENT)], &to, None, 4, progress).map(|_| to)
    }
}

/// The songs apart from the library that are named like what was asked; none until they have been read, which
/// the first ask sets going.
fn apart_like(query: &str, wanted: &[String]) -> Vec<Hit> {
    let folded: Vec<String> = query.split_whitespace().map(fold).collect();
    let wanted = if wanted.is_empty() { &folded } else { wanted };
    if wanted.is_empty() {
        return Vec::new();
    }
    let Ok(apart) = APART.try_lock() else { return Vec::new() };
    let Some(songs) = apart.as_ref() else {
        drop(apart);
        std::thread::spawn(|| {
            let mut apart = APART.lock().unwrap_or_else(PoisonError::into_inner);
            if apart.is_none() {
                *apart = playlists().ok();
            }
        });
        return Vec::new();
    };
    let meant = |h: &Hit| {
        let name = fold(&format!("{} {}", h.artist, h.title));
        wanted.iter().all(|w| name.contains(w.as_str()))
    };
    songs.iter().map(|(hit, _)| hit).filter(|h| meant(h)).cloned().collect()
}

/// Every song of the site's playlists that its library does not give.
fn playlists() -> Result<Vec<(Hit, String)>> {
    let listed = page(&format!("{SITE}/playlist/"))?;
    let digits = |rest: &str| rest.bytes().take_while(u8::is_ascii_digit).count();
    let ids: BTreeSet<&str> = listed
        .split("post-")
        .skip(1)
        .map(|rest| &rest[..digits(rest)])
        .filter(|id| (4..=6).contains(&id.len()))
        .collect();
    let ids: Vec<&str> = ids.into_iter().collect();
    let mut songs: Vec<(Hit, String)> = Vec::new();
    for shelf in ids.chunks(SHELF) {
        let v = get(&format!("{SITE}/?load=playlist.json&title=&albums={}", shelf.join(",")))?;
        for (hit, url) in v["tracks"].as_array().into_iter().flatten().filter_map(played) {
            if !songs.iter().any(|(had, _)| had.id == hit.id) {
                songs.push((hit, url));
            }
        }
    }
    let mut given: BTreeSet<String> = BTreeSet::new();
    for asked in songs.chunks(ASKED) {
        let ids: Vec<&str> = asked.iter().map(|(hit, _)| hit.id.as_str()).collect();
        let v = get(&format!("{LIBRARY}?media_type=audio&per_page={ASKED}&_fields=id&include={}", ids.join(",")))?;
        given.extend(v.as_array().into_iter().flatten().filter_map(|m| m["id"].as_u64()).map(|id| id.to_string()));
    }
    songs.retain(|(hit, _)| !given.contains(&hit.id));
    Ok(songs)
}

/// A song as a playlist of the site tells it, and where its sound is.
fn played(t: &Value) -> Option<(Hit, String)> {
    let url = t["mp3"].as_str().filter(|u| sound(u))?;
    let named = |v: &Value| v.as_str().map(plain).filter(|s| !s.is_empty());
    let length = t[LENGTH].as_str().and_then(|l| l.split_once(':'));
    let seconds = length.and_then(|(m, s)| Some(m.parse::<u32>().ok()? * 60 + s.parse::<u32>().ok()?));
    let hit = Hit {
        id: t["id"].as_u64()?.to_string(),
        title: named(&t["track_title"])?,
        artist: named(&t["album_artist"]).unwrap_or_default(),
        seconds: seconds.unwrap_or(0),
        art: t["poster"].as_str().filter(|u| own(u)).unwrap_or_default().to_owned(),
        isrc: None,
    };
    Some((hit, url.to_owned()))
}

fn page(url: &str) -> Result<String> {
    let sent = agent().get(url).header("User-Agent", AGENT).config().timeout_global(Some(TIMEOUT)).build().call();
    match read(sent)? {
        (200..=299, body) => Ok(body),
        (s, _) => Err(Error::Status(s)),
    }
}

fn get(url: &str) -> Result<Value> {
    match page(url) {
        Ok(body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
        // Past the last page the site refuses rather than answering with none.
        Err(Error::Status(400)) => Ok(Value::Array(Vec::new())),
        Err(e) => Err(e),
    }
}

/// Whether `url` is one of the site's own files.
fn own(url: &str) -> bool {
    url.starts_with(FILES) && !url.contains("..")
}

/// Whether `url` is a song among the site's files: its radio stations are told as songs too.
fn sound(url: &str) -> bool {
    own(url) && url.ends_with(".mp3")
}

/// A song of the library as a search answer holds it, for those that keep answers to test with.
pub fn read_song(m: &Value) -> Option<Hit> {
    song(m)
}

/// A song of the library: the names are the ones written into its file.
fn song(m: &Value) -> Option<Hit> {
    let said = &m["media_details"];
    let named = |v: &Value| v.as_str().map(plain).filter(|s| !s.is_empty());
    let art = m["_embedded"]["wp:featuredmedia"][0]["source_url"].as_str().filter(|u| own(u));
    Some(Hit {
        id: m["id"].as_u64()?.to_string(),
        title: named(&said["title"]).or_else(|| named(&m["title"]["rendered"]))?,
        artist: named(&said["artist"]).unwrap_or_default(),
        seconds: said["length"].as_u64().unwrap_or(0) as u32,
        art: art.unwrap_or_default().to_owned(),
        isrc: None,
    })
}

fn is_greek(c: char) -> bool {
    ('\u{370}'..='\u{3ff}').contains(&c) || ('\u{1f00}'..='\u{1fff}').contains(&c)
}

/// A word in Latin letters as the site most often writes it, in pieces: each with whether it is surely written so.
fn latin(word: &str) -> Vec<(String, bool)> {
    let bare = |c: char| match c {
        'ά' => 'α',
        'έ' => 'ε',
        'ή' => 'η',
        'ί' | 'ϊ' | 'ΐ' => 'ι',
        'ό' => 'ο',
        'ύ' | 'ϋ' | 'ΰ' => 'υ',
        'ώ' => 'ω',
        'ς' => 'σ',
        c => c,
    };
    let letters: Vec<char> = word.to_lowercase().chars().map(bare).collect();
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut n = 0;
    while n < letters.len() {
        let (c, next) = (letters[n], letters.get(n + 1).copied());
        n += 1;
        let (piece, sure) = match c {
            'ο' if next == Some('υ') => {
                n += 1;
                ("ou", true)
            }
            // After these the υ is a v or an f, written in more than one way.
            'α' | 'ε' if next == Some('υ') => {
                n += 1;
                out.push((if c == 'α' { "a" } else { "e" }.to_owned(), true));
                let voiced = letters.get(n).is_none_or(|l| "αεηιουωβγδζλμνρ".contains(*l));
                (if voiced { "v" } else { "f" }, false)
            }
            'α' => ("a", true),
            'β' => ("v", true),
            'γ' => ("g", true),
            'δ' => ("d", true),
            'ε' => ("e", true),
            'ζ' => ("z", true),
            'η' | 'ι' => ("i", true),
            'θ' => ("th", true),
            'κ' => ("k", true),
            'λ' => ("l", true),
            'μ' => ("m", true),
            'ν' => ("n", true),
            'ξ' => ("ks", false),
            'ο' | 'ω' => ("o", true),
            'π' => ("p", true),
            'ρ' => ("r", true),
            'σ' => ("s", true),
            'τ' => ("t", true),
            'υ' => ("y", false),
            'φ' => ("f", true),
            'χ' => ("x", false),
            'ψ' => ("ps", true),
            c if c.is_alphanumeric() => {
                out.push((c.to_string(), true));
                continue;
            }
            _ => continue,
        };
        out.push((piece.to_owned(), sure));
    }
    out
}

/// The longest run of a word's letters the site surely writes so: what it is asked for.
fn sure(word: &[(String, bool)]) -> Option<String> {
    let runs = word.split(|(_, sure)| !sure).map(|run| run.iter().map(|(piece, _)| piece.as_str()).collect::<String>());
    runs.filter(|run| run.len() >= 3).max_by_key(String::len)
}

/// A Latin query cut to the letters every common spelling of its Greek shares (y or i, ou or u, ch or h, ph or f,
/// ks or x), so one more ask finds the songs written the other way; none when that would ask the same again.
pub fn loose(query: &str) -> Option<String> {
    let word = |w: &str| {
        let l: Vec<char> = w.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
        let unsure = |n: usize| {
            let next = l.get(n + 1).copied();
            matches!(l[n], 'i' | 'y' | 'u' | 'h' | 'w' | 'x' | 'f')
                || (matches!(l[n], 'p' | 'c') && next == Some('h'))
                || (l[n] == 'k' && next == Some('s'))
                || (l[n] == 'o' && next == Some('u'))
        };
        let pieces: Vec<(String, bool)> = (0..l.len()).map(|n| (l[n].to_string(), !unsure(n))).collect();
        sure(&pieces)
    };
    if query.chars().any(is_greek) {
        return None;
    }
    // A hyphen parts words (St-Cyr); a plain Latin word is asked whole, only a Greek-looking one is cut.
    let words: Vec<&str> = query.split(|c: char| c.is_whitespace() || c == '-').filter(|w| !w.is_empty()).collect();
    // A name with a word no Greek is written in (Feels, Needs, Elenoir, Ankudinova) is not Greek at all: cutting
    // its other words left only scraps of "Sigala Feels Like Home".
    if words.iter().any(|w| foreign(w)) {
        return None;
    }
    let mut cut = 0;
    let asked: Vec<String> = words
        .iter()
        .filter_map(|w| {
            if !greekish(w) {
                return Some(w.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect());
            }
            let got = word(w);
            cut += usize::from(got.is_some());
            got
        })
        .collect();
    // Two-letter stubs ("co co" of Rico y Pico) or one word left of three find any song, not this one.
    if cut == 0 || asked.len() * 2 < words.len() {
        return None;
    }
    let asked = asked.join(" ");
    (!asked.is_empty() && asked != words.join(" ").to_lowercase()).then_some(asked)
}

/// Whether a Latin word shows a spelling Greek written in Latin letters never has: a doubled ee or oo, sh, wh,
/// ck, gh, a French -oir or a Slavic ending.
fn foreign(w: &str) -> bool {
    let l: String = w.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let inside = ["ee", "oo", "sh", "wh", "ck", "gh", "oir", "tion"].iter().any(|m| l.contains(m));
    let ends =
        ["ova", "ov", "ev", "sky", "ski", "ich", "enko", "vna"].iter().any(|e| l.len() > e.len() + 2 && l.ends_with(e));
    inside || ends
}

/// Whether a Latin word may be Greek spelled in Latin: no c but in ch, no q or j, and ending as Greek words do
/// (a vowel, s, n or r), a y after a consonant aside (story, happy).
fn greekish(w: &str) -> bool {
    let l: Vec<char> = w.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let odd = l.iter().enumerate().any(|(n, &c)| matches!(c, 'q' | 'j') || (c == 'c' && l.get(n + 1) != Some(&'h')));
    let vowel = |c: char| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
    let end = match l.as_slice() {
        [.., b, 'y'] => vowel(*b),
        [.., e] => vowel(*e) || matches!(e, 's' | 'n' | 'r'),
        [] => false,
    };
    !odd && end
}

/// The songs among `hits` whose artist and title hold every word of `query` however its Greek is spelled.
pub fn alike(query: &str, hits: Vec<Hit>) -> Vec<Hit> {
    let words: Vec<String> = query.split_whitespace().map(fold).collect();
    let meant = |h: &Hit| {
        let name = fold(&format!("{} {}", h.artist, h.title));
        words.iter().all(|w| name.contains(w.as_str()))
    };
    hits.into_iter().filter(meant).collect()
}

/// A name in any spelling, Greek or Greeklish, reduced to the same letters: its Greek spelled in Latin, the ways of
/// writing one Greek sound made one, only letters and digits left. Two spellings of one name read the same.
pub fn spelled(name: &str) -> String {
    fold(&crate::latin::latin(name)).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// A Latin name with the ways of writing one Greek sound made one, so two spellings of a word read the same.
fn fold(name: &str) -> String {
    let name = name.to_lowercase().replace("ch", "x").replace("ks", "x");
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let last = out.chars().next_back();
        let c = match c {
            'f' | 'v' | 'u' | 'y' if matches!(last, Some('a' | 'e')) => continue,
            'y' => 'i',
            'w' => 'o',
            'u' if last != Some('o') => 'i',
            c => c,
        };
        if last != Some(c) || !c.is_alphabetic() {
            out.push(c);
        }
    }
    out
}

/// A name as written, without the marks a page wraps it in.
fn plain(s: &str) -> String {
    let mut out = s.replace("&amp;", "&").replace("&#038;", "&").replace("&quot;", "\"");
    for (mark, written) in [("&#8217;", "'"), ("&#8216;", "'"), ("&#8211;", "-"), ("&#039;", "'")] {
        out = out.replace(mark, written);
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_song() {
        let m = json!({"id": 67416, "title": {"rendered": "Mono Mia Nyxta"},
            "media_details": {"artist": "Demy &amp; Friends", "title": "Mono Mia Nyxta", "length": 225},
            "_embedded": {"wp:featuredmedia": [{"source_url": format!("{FILES}2025/10/x-mp3-image.jpg")}]}});
        let h = song(&m).unwrap();
        assert_eq!((h.id.as_str(), h.artist.as_str(), h.seconds), ("67416", "Demy & Friends", 225));
        assert!(h.art.ends_with("x-mp3-image.jpg"));
        assert!(
            own(&format!("{FILES}a.mp3")) && !own("https://elsewhere.gr/a.mp3") && !own(&format!("{FILES}../a.mp3"))
        );
        assert!(song(&json!({"id": 1, "title": {"rendered": ""}})).is_none());
        let t = json!({"id": 70939, "mp3": format!("{FILES}2026/04/Panos-Kiamos-Ksereis-Pollous.mp3"), LENGTH: "3:47",
            "track_title": "Ksereis Pollous", "album_artist": "Panos Kiamos", "poster": format!("{FILES}p.jpg")});
        let (hit, url) = played(&t).unwrap();
        assert_eq!((hit.id.as_str(), hit.seconds, hit.artist.as_str()), ("70939", 227, "Panos Kiamos"));
        assert!(url.ends_with("Pollous.mp3"));
        let radio = json!({"mp3": "https://panik.cast-control.eu:2000/stream/PanikLove", "track_title": "Panik Love"});
        assert!(played(&radio).is_none());
    }

    #[test]
    fn a_latin_name_is_asked_again_in_the_letters_its_spellings_share() {
        assert_eq!(loose("Argiros Dimitris").as_deref(), Some("ros"));
        assert_eq!(loose("CHUWI Rico y Pico"), None, "never \"co co\"");
        assert_eq!(loose("Stan Gia Dio"), None, "never \"stan\" alone");
        assert_eq!(loose("Argyros"), loose("Argiros"));
        assert_eq!(loose("ros"), None, "nothing is asked twice");
        assert_eq!(loose("Νύχτα"), None);
        assert_eq!(loose("Michel St-Cyr promenant Lilou"), None, "no Greek word to cut");
        assert_eq!(loose("Katerina Lioliou Story").as_deref().map(|l| l.ends_with(" story")), Some(true));
        for named in ["Sigala Feels Like Home feat Kent Jones", "Bob Sinclar Someone Who Needs Me", "Elenoir Daze"] {
            assert_eq!(loose(named), None, "{named} is no Greek name to cut");
        }
        assert_eq!(loose("Diana Ankudinova"), None, "never \"ana nova\"");
        let hit = |a: &str| Hit { artist: a.into(), title: "Song".into(), ..Default::default() };
        let kept = alike("Konstantinos Argiros", vec![hit("Konstantinos Argyros"), hit("Kostas Rosis")]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].artist, "Konstantinos Argyros");
    }

    #[test]
    fn greek_is_asked_as_the_site_writes_it() {
        let asked =
            |greek: &str| greek.split_whitespace().filter_map(|w| sure(&latin(w))).collect::<Vec<_>>().join(" ");
        assert_eq!(asked("Μόνο μια Νύχτα"), "mono mia", "a 2-letter scrap is left out");
        assert_eq!(asked("Χριστούγεννα"), "ristougenna");
        let same = |greek: &str, theirs: &str| {
            let whole: String = latin(greek).iter().map(|(piece, _)| piece.as_str()).collect();
            fold(theirs).contains(&fold(&whole))
        };
        for (greek, theirs) in [
            ("νύχτα", "Mono Mia Nyxta"),
            ("τελευταίο", "Teleytaio"),
            ("τελευταία", "Teleutaia"),
            ("χρόνια", "Chronia"),
            ("ξέρω", "Ksero"),
            ("πρωθυπουργός", "Prothipourgos"),
            ("νησιώτικα", "Nisiwtika"),
            ("Μέλισσες", "MELISSES"),
            ("ψέφτη", "Psefti"),
        ] {
            assert!(same(greek, theirs), "{greek} {theirs}");
        }
        assert!(!same("νύχτα", "Mera"));
    }

    #[test]
    #[ignore = "asks the site itself"]
    fn live_search_and_sound() {
        let (hits, more) = Panik.search("demy", None).unwrap();
        assert!(more.is_some() && hits.len() > 10, "{hits:?}");
        assert!(hits.iter().any(|h| h.artist.eq_ignore_ascii_case("demy") && !h.art.is_empty() && h.seconds > 60));
        assert!(!Panik.search("", None).unwrap().0.is_empty(), "the newest");
        let (greek, _) = Panik.search("μόνο μια νύχτα", None).unwrap();
        assert!(greek.iter().any(|h| h.title == "Mono Mia Nyxta"), "{greek:?}");
        // A song the library keeps to itself comes from the playlists, by name and by its number alone.
        *APART.lock().unwrap() = Some(playlists().unwrap());
        let apart = APART.lock().unwrap().as_ref().map_or(0, Vec::len);
        assert!((5..200).contains(&apart), "{apart}");
        let (kept, _) = Panik.search("ξέρεις πολλούς", None).unwrap();
        let kiamos = kept.iter().find(|h| h.title == "Ksereis Pollous").expect("the playlists' song");
        let dir = std::env::temp_dir().join("panik-live");
        assert!(std::fs::metadata(Panik.fetch(&kiamos.id, &dir, &|_, _| true).unwrap()).unwrap().len() > 1_000_000);
        let file = Panik.fetch(&hits[0].id, &std::env::temp_dir().join("panik-live"), &|_, _| true).unwrap();
        assert!(std::fs::metadata(file).unwrap().len() > 1_000_000);
    }
}
