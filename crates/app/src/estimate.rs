//! A song's tempo, key and genre guessed before it is got: the first seconds of its Deezer preview, else Apple Music's own, measured as a loaded track is. Asked on a few threads, the rows
//! shown first, and kept between runs; shown as "~128 · Am" until the song itself is analysed.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A guess: the tempo, and the key's name when one was heard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guess {
    /// 0 when no tempo could be found.
    pub bpm: f32,
    pub key: Option<sugar_analysis::Key>,
    /// The style, as the library files songs under ("Greek Drill").
    pub genre: Option<String>,
}

/// Each song asked: guessed (perhaps to nothing), or still waiting.
type Known = Mutex<HashMap<String, Option<Option<Guess>>>>;

static KNOWN: OnceLock<Known> = OnceLock::new();
/// Started once the first row asks, to read [`KNOWN`] behind the screen.
static READING: std::sync::Once = std::sync::Once::new();

/// The guesses, read from the last run's file on first use.
fn known() -> &'static Known {
    KNOWN.get_or_init(|| {
        if let Some(d) = crate::store::dir() {
            sugar_net::genre::keep_in(d.join("artists.tsv"));
        }
        Mutex::new(kept().into_iter().map(|(n, g)| (n, Some(Some(g)))).collect())
    })
}

/// Where guesses are kept between runs, one a line: the song's name, tempo, key (tonic and m), genre.
fn kept_path() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("guesses.tsv"))
}

fn kept() -> Vec<(String, Guess)> {
    let Some(text) = kept_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return Vec::new() };
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (n, bpm, key, genre) = (f.next()?, f.next()?, f.next()?, f.next().unwrap_or_default());
            let key = key.strip_suffix('m').map_or((key, false), |k| (k, true));
            let key =
                key.0.parse::<u8>().ok().filter(|t| *t < 12).map(|tonic| sugar_analysis::Key { tonic, minor: key.1 });
            let genre = (!genre.is_empty()).then(|| genre.to_owned());
            Some((n.to_owned(), Guess { bpm: bpm.parse().ok()?, key, genre }))
        })
        .collect()
}

fn keep(name: &str, g: &Guess) {
    use std::io::Write;
    let Some(p) = kept_path() else { return };
    let key = g.key.map_or_else(String::new, |k| format!("{}{}", k.tonic, if k.minor { "m" } else { "" }));
    let line = format!(
        "{}\t{:.1}\t{key}\t{}\n",
        name.replace(['\t', '\n'], " "),
        g.bpm,
        g.genre.as_deref().unwrap_or_default()
    );
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// A song asked for.
struct Ask {
    /// As [`name`] gives it, the key it is known by.
    name: String,
    artist: String,
    title: String,
    /// When a row last wanted it.
    wanted: Instant,
    /// Wanted only ahead of the screen, not by a row shown.
    ahead: bool,
}

/// Songs waiting to be guessed, the last asked last: the rows on screen now are the ones asked last.
struct Waiting {
    asks: Mutex<Vec<Ask>>,
    wake: Condvar,
}

/// How long a row may be off screen before its ask is dropped: scrolled past, it is not wanted yet.
const STALE: Duration = Duration::from_secs(2);
/// Guessed at once: the network waits far more than the measuring, some 70 ms a song.
const WORKERS: usize = 6;

fn waiting() -> &'static Waiting {
    static W: OnceLock<Waiting> = OnceLock::new();
    W.get_or_init(|| {
        for n in 0..WORKERS {
            let _ = std::thread::Builder::new().name(format!("estimate-{n}")).spawn(work);
        }
        Waiting { asks: Mutex::new(Vec::new()), wake: Condvar::new() }
    })
}

fn work() {
    let w = waiting();
    loop {
        let (key, artist, title) = {
            let mut asks = w.asks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            loop {
                // Those scrolled past are forgotten, to be asked again if they come back.
                let mut k = known().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                asks.retain(|a| {
                    let keep = a.wanted.elapsed() < STALE;
                    if !keep {
                        k.remove(&a.name);
                    }
                    keep
                });
                drop(k);
                // Rows shown first, the newest of them; rows ahead only when none is waiting.
                let next = asks.iter().rposition(|a| !a.ahead).or_else(|| asks.len().checked_sub(1));
                if let Some(a) = next.map(|i| asks.remove(i)) {
                    break (a.name, a.artist, a.title);
                }
                asks = w.wake.wait(asks).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let g = measure(&artist, &title, &key);
        // Remembered across runs: a song searched again shows at once, asking no one.
        if let Some(g) = g.as_ref().filter(|g| g.bpm > 0.0) {
            keep(&key, g);
        }
        known().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, Some(g));
    }
}

fn name(artist: &str, title: &str) -> String {
    format!("{}\u{1f}{}", artist.trim().to_lowercase(), title.trim().to_lowercase())
}

/// A video's name as a song's: "RACK - Kathikon (Official Music Video) (prod. by Oge)" by the channel "RACK
/// Official" is "Kathikon" by "RACK". Brackets, what follows a bar, and a channel's own words go.
pub fn song_of(artist: &str, title: &str) -> (String, String) {
    let (who, song) = named(artist, title);
    // "TOQUEL, RACK", "Rack x DJ.Silence": the first named is the one the sources know.
    let lead = who.split([',', '&']).next().unwrap_or(&who).split(" x ").next().unwrap_or(&who).trim().to_owned();
    (if lead.is_empty() { who } else { lead }, song)
}

fn named(artist: &str, title: &str) -> (String, String) {
    let mut bare = String::with_capacity(title.len());
    let mut depth = 0u32;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '|' if depth == 0 => break,
            _ if depth == 0 => bare.push(c),
            _ => {}
        }
    }
    let lower = bare.to_lowercase();
    // What the uploader added after the song: "- Official Music Video", "- Official Audio Release", "/ DNA".
    let cut = [" ft.", " feat.", " ft ", " feat ", " prod.", " prod ", " - official", " – official", " - lyric", " / "]
        .iter()
        .filter_map(|w| lower.find(w))
        .min();
    let bare = cut.map_or(bare.as_str(), |n| &bare[..n]);
    let (who, song) = match bare.split_once(" - ").or_else(|| bare.split_once(" – ")) {
        Some((who, song)) => (who.trim().to_owned(), song.trim().to_owned()),
        None => {
            let mut who = artist.to_owned();
            for w in [" - Topic", "VEVO", " Official", " official", " Music"] {
                who = who.replace(w, "");
            }
            (who.trim().to_owned(), bare.trim().to_owned())
        }
    };
    let song = song.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace()).to_owned();
    (who, if song.is_empty() { title.to_owned() } else { song })
}

/// Waits, 20 s at most, for a deck's song still coming.
fn after_deck() {
    let waited = Instant::now();
    while DECK_LOADING.load(std::sync::atomic::Ordering::Relaxed) && waited.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn measure(artist: &str, title: &str, name: &str) -> Option<Guess> {
    // Six previews asked at once while a deck's song comes share its line: they are asked after it.
    after_deck();
    let began = Instant::now();
    let (artist, title) = song_of(artist, title);
    // "TOQUEL, RACK", "Rack x DJ.Silence": the first named is the one the sources know.
    let lead =
        artist.split([',', '&']).next().unwrap_or(&artist).split(" x ").next().unwrap_or(&artist).trim().to_owned();
    let (artist, title) = (lead.as_str(), title.as_str());
    // The genre is asked on the side while the preview is fetched and measured; the tempo shows once in.
    let (heard, genre, fetched) = std::thread::scope(|s| {
        let genre = s.spawn(|| {
            let known = artist_genres(artist);
            match sugar_net::genre::find_offline(artist, title, &known) {
                Some(g) if !known.is_empty() => Some(g.style),
                _ => sugar_net::genre::quick(artist, title, &[]).map(|g| g.style),
            }
        });
        // Deezer's preview, else Apple Music's own: whichever shop has the song measures it.
        let shown = crate::services::shown;
        let found = Some(()).filter(|_| shown(crate::hub::Service::Deezer));
        let found = found.and_then(|_| sugar_net::preview::mp3(artist, title)).map(|b| (b, "mp3"));
        let apple = || Some(()).filter(|_| shown(crate::hub::Service::AppleMusic));
        let found =
            found.or_else(|| apple().and_then(|_| sugar_net::apple::preview(artist, title)).map(|b| (b, "m4a")));
        let fetched = began.elapsed();
        let heard = found.and_then(|(bytes, ext)| {
            // One measured at a time, and none while a deck loads: a track being got and analysed comes first.
            let _turn = MEASURING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            after_deck();
            sugar_decode::bytes(bytes, ext).ok().map(|t| measured(&t))
        });
        if let Some((bpm, key)) = heard.filter(|h| h.0 > 0.0)
            && !genre.is_finished()
        {
            known()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(name.to_owned(), Some(Some(Guess { bpm, key, genre: None })));
        }
        (heard, genre.join().unwrap_or_default(), fetched)
    });
    let (bpm, key) = heard.unwrap_or((0.0, None));
    crate::log::note(&format!(
        "guessed \"{title}\" by \"{artist}\" in {} ms ({} fetching): {}",
        began.elapsed().as_millis(),
        fetched.as_millis(),
        told(heard.is_some(), bpm, key, genre.as_deref()),
    ));
    (bpm > 0.0 || genre.is_some()).then_some(Guess { bpm, key, genre })
}

/// What a guess came to, for the log: a tempo and key only where a preview was heard and they were found in it.
fn told(heard: bool, bpm: f32, key: Option<sugar_analysis::Key>, genre: Option<&str>) -> String {
    let sound = match (heard, bpm > 0.0) {
        (false, _) => "no preview to measure".to_owned(),
        (true, false) => "no tempo in its preview".to_owned(),
        (true, true) => format!("{bpm:.0} bpm, key {}", key.map_or_else(|| "?".into(), sugar_analysis::Key::name)),
    };
    format!("{sound}, genre {}", genre.unwrap_or("?"))
}

/// Turns at measuring: the network runs many at once, the measuring one, so it never crowds the phone.
static MEASURING: Mutex<()> = Mutex::new(());
/// Whether a deck is loading, set each frame: guesses wait to be measured until it is done.
static DECK_LOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tells the guesses whether a deck is loading.
pub fn deck_loading(loading: bool) {
    DECK_LOADING.store(loading, std::sync::atomic::Ordering::Relaxed);
}

/// Whether a deck is loading: other background work waits for it too.
pub fn loading() -> bool {
    DECK_LOADING.load(std::sync::atomic::Ordering::Relaxed)
}

/// A preview's tempo and key, measured at half its rate: neither needs anything above 11 kHz.
fn measured(t: &sugar_engine::Track) -> (f32, Option<sugar_analysis::Key>) {
    let f: Vec<[f32; 2]> =
        t.frames.as_chunks::<2>().0.iter().map(|p| [(p[0][0] + p[1][0]) * 0.5, (p[0][1] + p[1][1]) * 0.5]).collect();
    let rate = t.rate / 2;
    (sugar_analysis::grid(rate, &f).map_or(0.0, |g| g.bpm as f32), sugar_analysis::key(rate, &f))
}

/// Spotify's genres of an artist, asked once per artist: none without an account.
pub fn artist_genres(artist: &str) -> Vec<String> {
    static KNOWN: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);
    let key = artist.to_lowercase();
    if let Some(g) = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_default().get(&key) {
        return g.clone();
    }
    let g = crate::spotify::about(artist, "").map(|a| a.genres).unwrap_or_default();
    KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_default().insert(key, g.clone());
    g
}

/// The guess for `title` by `artist`, asked for if not yet: None until it is in, or when none could be made.
/// Asked again while shown, it stays wanted.
pub fn guess(artist: &str, title: &str) -> Option<Guess> {
    ask(artist, title, false)
}

/// The tempo measured from `title` by `artist`'s preview if one was, 0 else; asks nothing.
pub fn measured_tempo(artist: &str, title: &str) -> f64 {
    let Some(known) = KNOWN.get() else { return 0.0 };
    let k = known.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    k.get(&name(artist, title)).and_then(|g| g.as_ref()?.as_ref()).map_or(0.0, |g| f64::from(g.bpm))
}

/// Asks for a guess of a row not shown yet, after every row shown; costs nothing once it is in.
pub fn ahead(artist: &str, title: &str) {
    ask(artist, title, true);
}

fn ask(artist: &str, title: &str, ahead: bool) -> Option<Guess> {
    // The kept guesses are read on a thread of their own: read here, the screen stopped for as long on the first search.
    let Some(known) = KNOWN.get() else {
        READING.call_once(|| {
            let _ = std::thread::Builder::new().name("guesses".into()).spawn(|| {
                known();
            });
        });
        return None;
    };
    let n = name(artist, title);
    let mut k = known.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match k.get(&n) {
        Some(Some(g)) => g.clone(),
        Some(None) => {
            drop(k);
            let mut asks = waiting().asks.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(i) = asks.iter().position(|a| a.name == n) {
                let mut a = asks.remove(i);
                a.wanted = Instant::now();
                a.ahead &= ahead;
                asks.push(a);
            }
            None
        }
        None => {
            k.insert(n.clone(), None);
            drop(k);
            let w = waiting();
            w.asks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Ask {
                name: n,
                artist: artist.into(),
                title: title.into(),
                wanted: Instant::now(),
                ahead,
            });
            w.wake.notify_one();
            None
        }
    }
}

/// Whether any song asked for is still being guessed: the screen is drawn again when it is in.
pub fn pending() -> bool {
    // Still being read once asked for: the rows wait on it as on a guess.
    KNOWN.get().map_or(READING.is_completed(), |k| {
        k.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().any(Option::is_none)
    })
}

// How alike two songs are for mixing one into the other, each part from 0 (clashing) to 1 (the same).

/// Tempos alike up to doubling or halving: 1 within 2 %, none past 10 %.
pub fn tempo_match(now: f32, other: f32) -> f32 {
    if now <= 0.0 || other <= 0.0 {
        return 0.0;
    }
    let off = [0.25, 0.5, 1.0, 2.0, 4.0].iter().map(|k| (other * k - now).abs() / now).fold(f32::MAX, f32::min);
    // Half or double time mixes, but less readily than the same tempo.
    let folded = (other - now).abs() / now > 0.1;
    let m = ((0.10 - off) / 0.08).clamp(0.0, 1.0);
    if folded { m * 0.85 } else { m }
}

/// Keys by the Camelot wheel: the same 1; a step round or its relative 0.8; an energy boost (two steps) 0.5.
pub fn key_match(now: sugar_analysis::Key, other: sugar_analysis::Key) -> f32 {
    let (a, b) = (i32::from(now.camelot_number()), i32::from(other.camelot_number()));
    let steps = (a - b).rem_euclid(12).min((b - a).rem_euclid(12));
    match (steps, now.minor == other.minor) {
        (0, true) => 1.0,
        (0, false) | (1, true) => 0.8,
        (2, true) | (1, false) => 0.5,
        _ => 0.0,
    }
}

/// Genres: the same style 1, the same family or a shared word ("Greek Trap", "Greek Drill") 0.7.
pub fn genre_match(now: &str, other: &str) -> f32 {
    let (a, b) = (now.to_lowercase(), other.to_lowercase());
    if a == b {
        return 1.0;
    }
    let family = sugar_net::genre::family;
    let shared = a.split_whitespace().any(|w| w.len() > 2 && b.split_whitespace().any(|x| x == w));
    if family(&a).is_some() && family(&a) == family(&b) || shared { 0.7 } else { 0.1 }
}

/// A match as a colour: red, through amber, to green.
pub fn match_colour(m: f32) -> u32 {
    sugar_ui::rgb(match_rgb(m))
}

fn match_rgb(m: f32) -> u32 {
    let lerp = |a: u32, b: u32, t: f32| {
        let c = |s: u32| ((a >> s & 0xff) as f32 + ((b >> s & 0xff) as f32 - (a >> s & 0xff) as f32) * t) as u32;
        c(16) << 16 | c(8) << 8 | c(0)
    };
    let m = m.clamp(0.0, 1.0);
    if m < 0.5 { lerp(0xff5d73, 0xffc04d, m * 2.0) } else { lerp(0xffc04d, 0x5ddc8a, m * 2.0 - 1.0) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_guess_without_a_preview_tells_no_tempo() {
        assert_eq!(super::told(false, 0.0, None, Some("Laiko")), "no preview to measure, genre Laiko");
        assert_eq!(super::told(true, 0.0, None, None), "no tempo in its preview, genre ?");
        let em = sugar_analysis::Key { tonic: 4, minor: true };
        assert!(super::told(true, 125.0, Some(em), Some("Folk")).starts_with("125 bpm, key "));
    }

    #[test]
    fn a_video_is_named_as_its_song() {
        let s = |a: &str, t: &str| super::song_of(a, t);
        assert_eq!(
            s("RACK", "RACK - Kathikon (Official Music Video) (prod. by Oge & Beyond)"),
            ("RACK".into(), "Kathikon".into())
        );
        assert_eq!(s("Light - Topic", "Arga"), ("Light".into(), "Arga".into()));
        assert_eq!(s("x", "Snik - Dirty ft. Someone | 4K"), ("Snik".into(), "Dirty".into()));
        assert_eq!(s("Κατερίνα Λιόλιου", "2100 - Official Audio Release"), ("Κατερίνα Λιόλιου".into(), "2100".into()));
    }

    #[test]
    fn songs_alike_match_green() {
        use super::*;
        let k = |tonic, minor| sugar_analysis::Key { tonic, minor };
        assert!((tempo_match(140.0, 70.0) - 0.85).abs() < 0.01);
        assert_eq!(tempo_match(128.0, 100.0), 0.0);
        assert_eq!(key_match(k(9, true), k(0, false)), 0.8);
        assert_eq!(key_match(k(9, true), k(9, true)), 1.0);
        assert_eq!(genre_match("Greek Drill", "Greek Trap"), 0.7);
    }
}
