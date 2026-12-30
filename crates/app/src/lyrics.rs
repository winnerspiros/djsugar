pub mod edit;

use crate::hub::Service;
use djsugar_engine::lyrics::{self as lrc, Line};
use djsugar_engine::word_timing::CHECKED;

/// A track's lyrics: LRC, enhanced LRC timed by word, or plain text.
#[derive(Debug, Default)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    /// How many lines the final-sigma rule changed, for the log.
    pub mended: usize,
}

impl Lyrics {
    pub fn parse(text: &str) -> Self {
        Self::of(lrc::parse(text).unwrap_or_default())
    }

    /// Lyrics of `lines` as they are to be shown: every way in passes here, so each line is mended once.
    pub fn of(mut lines: Vec<Line>) -> Self {
        let mut mended = 0;
        for l in &mut lines {
            mended += usize::from(final_sigmas(&mut l.text));
            // Words timed by syllable split a word across pieces: mended as one text, so a sigma ending a piece
            // but not the word stays as it is, then handed back piece by piece (the mend keeps the count of chars).
            let mut joined: String = l.words.iter().map(|w| w.text.as_str()).collect();
            if final_sigmas(&mut joined) {
                let mut chars = joined.chars();
                for w in &mut l.words {
                    let n = w.text.chars().count();
                    w.text = chars.by_ref().take(n).collect();
                }
            }
        }
        Self { lines, mended }
    }

    /// The line sung at `seconds`.
    pub fn current(&self, seconds: f64) -> Option<usize> {
        lrc::line_at(&self.lines, seconds)
    }

    /// Words with no times at all, which [`time`] can give some.
    pub fn untimed(&self) -> bool {
        !self.lines.is_empty() && self.lines.iter().all(|l| l.start.is_none())
    }

    /// Line `n` split for karaoke at `seconds`.
    pub fn fill(&self, n: usize, seconds: f64) -> lrc::Fill {
        let until = self.lines.get(n + 1).and_then(|l| l.start);
        self.lines[n].fill_at(seconds, until)
    }
}

/// Gives a small sigma that ends a word its final form, as Greek is written: services and ears hand over words
/// typed or lower-cased with the inner form everywhere. One inside a word, alone, or a capital is left.
pub fn final_sigmas(text: &mut String) -> bool {
    if !text.contains('σ') {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    let ends = |i: usize| chars.get(i + 1).is_none_or(|c| !c.is_alphabetic());
    let starts = |i: usize| i == 0 || !chars[i - 1].is_alphabetic();
    let mended: String =
        chars.iter().enumerate().map(|(i, &c)| if c == 'σ' && ends(i) && !starts(i) { 'ς' } else { c }).collect();
    let changed = mended != *text;
    *text = mended;
    changed
}

/// Words in a title's brackets that say which version of the song it is, and so stay.
const VERSIONS: [&str; 8] = ["remix", "mix", "edit", "bootleg", "rework", "flip", "dub", "version"];

/// A title without what a video adds to it: brackets that are not a version, guests, and what follows a bar.
fn bare(title: &str) -> String {
    let title = untracked(title);
    let mut out = String::new();
    let mut depth = 0u32;
    let mut held = String::new();
    for c in title.chars() {
        match c {
            '(' | '[' | '\u{3010}' => depth += 1,
            ')' | ']' | '\u{3011}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    let low = held.to_lowercase();
                    if VERSIONS.iter().any(|v| low.split(|c: char| !c.is_alphanumeric()).any(|w| w == *v)) {
                        out.push_str(&format!("({held})"));
                    }
                    held.clear();
                }
            }
            c if depth > 0 => held.push(c),
            c => out.push(c),
        }
    }
    let low = out.to_lowercase();
    let said = [
        " ft.",
        " ft ",
        " feat.",
        " feat ",
        " featuring ",
        " | ",
        " // ",
        " - official",
        " - music video",
        " - lyric video",
        " - lyrics",
    ];
    let cut = said.iter().filter_map(|m| low.find(m)).min();
    // The lower-case copy can be longer or shorter in bytes; only cut where both agree.
    let out = match cut {
        Some(n) if low.len() == out.len() => &out[..n],
        _ => &out,
    };
    let mut words: Vec<&str> = out.split_whitespace().collect();
    // What a video says of itself at the end of its name, with no brackets or dash to tell it by.
    let said = |w: &&&str| SAID.contains(&w.trim_start_matches('+').to_lowercase().as_str());
    let tail = words.iter().rev().take_while(said).count();
    let tells = |w: &&str| !MAYBE.contains(&w.to_lowercase().as_str());
    if tail < words.len() && words[words.len() - tail..].iter().any(tells) {
        words.truncate(words.len() - tail);
    }
    words.join(" ").trim_matches(|c: char| c == '-' || c.is_whitespace()).to_string()
}

/// Words a video ends its name with that are no part of the song's; [`MAYBE`] those a song may end with too,
/// which go only along with one of the others.
const SAID: [&str; 18] = [
    "official",
    "music",
    "video",
    "audio",
    "new",
    "clip",
    "lyric",
    "lyrics",
    "hd",
    "hq",
    "4k",
    "videoclip",
    "visualizer",
    "visualiser",
    "m/v",
    "mv",
    "επίσημο",
    "στίχοι",
];
const MAYBE: [&str; 5] = ["music", "video", "audio", "new", "clip"];

/// The words of lyrics, as told apart when two sets of them are compared: without times, marks or accents,
/// Greek in Latin letters.
fn worded_as(text: &str) -> std::collections::HashSet<String> {
    let mut bare = String::with_capacity(text.len());
    let mut depth = 0u32;
    for c in text.chars() {
        match c {
            '[' | '<' => depth += 1,
            ']' | '>' => depth = depth.saturating_sub(1),
            c if depth == 0 => bare.push(if c.is_alphanumeric() { c } else { ' ' }),
            _ => {}
        }
    }
    // Both sides in Latin letters: words sung in Cyrillic are the same words as those spelled out in Latin.
    latin(&bare).split_whitespace().filter(|w| w.chars().count() > 2).map(str::to_owned).collect()
}

/// How far two sets of lyrics are of the same song, of 1: the share of the shorter's words the longer has.
/// Two songs in one language share the small words, so only well over half says they are one.
fn alike(a: &str, b: &str) -> f64 {
    let (a, b) = (worded_as(a), worded_as(b));
    let least = a.len().min(b.len());
    if least < 8 {
        return 0.0;
    }
    a.intersection(&b).count() as f64 / least as f64
}

/// The writing most of a text's letters are in: 0 for Latin and whatever is not told apart.
fn writing(text: &str) -> u8 {
    let mut seen = [0usize; 6];
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        seen[match c as u32 {
            0x370..=0x3ff | 0x1f00..=0x1fff => 1,
            0x400..=0x52f => 2,
            0x3040..=0x30ff | 0x3400..=0x9fff => 3,
            0xac00..=0xd7af => 4,
            0x10a0..=0x10ff | 0x1c90..=0x1cbf | 0x2d00..=0x2d2f => 5,
            _ => 0,
        }] += 1;
    }
    (0..6).max_by_key(|&i| (seen[i], 6 - i)).unwrap_or(0) as u8
}

/// Whether lyrics may be those of a song so named: a name not in Latin letters is of a song in its own.
fn spoken(name: &str, text: &str) -> bool {
    let (named, sung) = (writing(name), writing(&text.replace(['[', '<'], "\n")));
    named == 0 || named == sung
}

/// The services that take the hit of the right length whatever it is called: what they give is unsure
/// until something bears it out.
const LOOSE: [&str; 3] = ["netease", "kugou", "qq"];

/// From how alike two sets of lyrics are one song's.
const SAME: f64 = 0.6;

/// The tag of lyrics found by a title alone, with nothing to bear them out: listening may show them another
/// song's. And what follows a file's name where such were shown to be, so that they are not taken again.
const UNSURE: &str = "[re:DJ Sugar unsure]";
/// The tag of lyrics from the very recording, its track found by its ISRC.
const EXACT: &str = "[re:DJ Sugar exact]";
/// The least share of letters heard sung for lyrics heard not where their lines say to be kept: from the very
/// recording, and from a source otherwise sure.
const KEEP_EXACT: f64 = 0.30;
const KEEP_SURE: f64 = 0.40;
/// What the check says when the aligner hears nothing it can place.
const CANT_TELL: &str = djsugar_engine::word_timing::CANT_TELL;
const REFUSED: &str = "lrc.not";

/// An artist without what a channel adds to the name.
fn act(artist: &str) -> String {
    let mut a = artist.trim();
    for tail in [" - Topic", "VEVO", "Vevo", " Official", " Music", " TV"] {
        a = a.strip_suffix(tail).unwrap_or(a).trim();
    }
    a.to_string()
}

/// A name in Greek or another script as it is written in Latin letters.
fn latin(name: &str) -> String {
    let mut low = name.to_lowercase();
    for (greek, latin) in [("ου", "ou"), ("ού", "ou"), ("ευ", "ev"), ("εύ", "ev"), ("αυ", "av"), ("αύ", "av")]
    {
        low = low.replace(greek, latin);
    }
    sugar_net::latin::other_scripts(&crate::library::fold(&low))
}

/// A file's name without its track number in front: "01 - Song" and "3. Song" are "Song", "7 Rings" stays.
fn untracked(title: &str) -> &str {
    let digits = title.len() - title.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rest = &title[digits..];
    let cut = [" - ", ". ", "_", " \u{2013} "].iter().find_map(|m| rest.strip_prefix(m));
    match cut {
        Some(t) if (1..=3).contains(&digits) && !t.trim().is_empty() => t.trim_start(),
        _ => title,
    }
}

/// The artist a file's folder names, for a file whose tags give none: "Music/Artist/01 - Song.mp3". Folders
/// that only hold music are no artist.
fn folder_artist(path: &std::path::Path) -> Option<String> {
    const NO_ARTIST: [&str; 12] = [
        "music",
        "musik",
        "musique",
        "download",
        "downloads",
        "audio",
        "songs",
        "media",
        "sdcard",
        "inbox",
        "0",
        "tracks",
    ];
    let name = path.parent()?.file_name()?.to_str()?.trim();
    let low = name.to_lowercase();
    (!name.is_empty() && !NO_ARTIST.contains(&low.as_str()) && !low.contains("djsugar")).then(|| name.to_owned())
}

/// The names to ask the services for, likeliest first: a video called "Artist - Song (Official Video)" on a channel
/// of another name is asked for as that artist's song before it is asked for as the channel's.
pub fn names(artist: &str, title: &str) -> Vec<(String, String)> {
    let (a, t) = (act(artist), bare(title));
    let mut out = Vec::new();
    for dash in [" - ", " \u{2013} ", " \u{2014} ", ": "] {
        if let Some((left, right)) = t.split_once(dash) {
            let right = right.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
            out.push((act(left), right.to_string()));
            break;
        }
    }
    out.push((a.clone(), t.clone()));
    // Sites file a song shared by several artists under the first of them.
    let low = a.to_lowercase();
    let lead = [" & ", ", ", " x ", " and ", " feat. ", " feat ", " ft. ", " with "]
        .iter()
        .filter_map(|m| low.find(m))
        .min()
        .filter(|&n| n > 0 && low.len() == a.len());
    if let Some(n) = lead {
        out.push((a[..n].trim().to_string(), t.clone()));
    }
    out.push((artist.trim().to_string(), title.trim().to_string()));
    // Names in another script are kept in Latin letters by some: asked so after the native names.
    if let Some(twin) = twin(&out[0]) {
        out.push(twin);
    }
    out.push((String::new(), t));
    let mut seen: Vec<(String, String)> = Vec::new();
    out.retain(|n| {
        let low = (n.0.to_lowercase(), n.1.to_lowercase());
        !n.1.is_empty() && !seen.contains(&low) && {
            seen.push(low);
            true
        }
    });
    out
}

/// The name in Latin letters, when its artist or title is written in another script; None for a Latin name,
/// which is never asked twice.
fn twin((artist, title): &(String, String)) -> Option<(String, String)> {
    let other = sugar_net::latin::non_latin(artist) || sugar_net::latin::non_latin(title);
    let latin = (latin(artist), latin(title));
    (other && !latin.1.trim().is_empty() && latin != (artist.to_lowercase(), title.to_lowercase())).then_some(latin)
}

/// One service's lookup, by artist, title and length.
type Finder = fn(&str, &str, f64) -> sugar_net::Result<Option<String>>;

/// Whether lyrics have a time ahead of each word.
fn worded(text: Option<&str>) -> bool {
    text.is_some_and(|t| t.lines().filter(|l| l.contains("]<")).count() * 2 > t.lines().count())
}

/// One site's page of plain words, by artist and title.
type Page = fn(&str, &str) -> sugar_net::Result<Option<String>>;

fn timed(text: Option<&str>) -> bool {
    text.is_some_and(|t| t.contains('['))
}

/// Where the Instagram account is kept, once the hub has said.
static INSTAGRAM: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Tells where the Instagram account is kept, so its timed lyrics can be asked for from anywhere.
pub fn instagram_kept_in(file: &std::path::Path) {
    let _ = INSTAGRAM.set(file.to_path_buf());
}

/// Instagram's timed lines for a song, only while the owner is signed in to Instagram in the app: the session is
/// read from where the hub keeps it at each asking, so signing out stops it at once. None for no account, track
/// or lyrics; a refusal is logged.
fn instagram(artist: &str, title: &str, seconds: f64) -> Option<String> {
    let kept = std::fs::read_to_string(INSTAGRAM.get()?).ok()?;
    let account = sugar_net::instagram::Account::default();
    account.restore(&kept);
    if !instagram_worth_asking(account.signed_in(), sugar_net::instagram::account_suspended(), seconds) {
        return None;
    }
    account
        .timed_words(artist, title, seconds)
        .inspect_err(|e| crate::log::note(&format!("lyrics instagram \"{artist}\" \"{title}\": {e}")))
        .ok()
        .flatten()
}

/// Where the TIDAL account is kept, once the hub has said.
static TIDAL: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Tells where the TIDAL account is kept, so its words can be asked for from anywhere.
pub fn tidal_kept_in(file: &std::path::Path) {
    let _ = TIDAL.set(file.to_path_buf());
}

/// TIDAL's words for a song, timed where it has them, only while signed in to TIDAL: its recording that runs as
/// long is looked up by name. None for no account, recording or words; a refusal is logged.
fn tidal(artist: &str, title: &str, seconds: f64) -> Option<String> {
    let kept = std::fs::read_to_string(TIDAL.get()?).ok()?;
    let account = sugar_net::tidal::Account::default();
    account.restore(&kept);
    if !account.signed_in() || seconds <= 0.0 {
        return None;
    }
    let want = sugar_net::Hit {
        id: String::new(),
        title: title.to_owned(),
        artist: artist.to_owned(),
        seconds: seconds as u32,
        art: String::new(),
        isrc: None,
    };
    let asked = account.search(&format!("{artist} {title}"), None).and_then(|(hits, _)| {
        let Some(t) = crate::spotify::closest(&hits, &want) else { return Ok(None) };
        account.lyrics(&t.id)
    });
    asked.inspect_err(|e| crate::log::note(&format!("lyrics tidal \"{artist}\" \"{title}\": {e}"))).ok().flatten()
}

/// Whether Instagram is asked for a song's timed lines: only signed in, for a song of known length, and not once
/// Instagram has suspended the account this launch, which only refused every song again and logged it twice.
fn instagram_worth_asking(signed_in: bool, suspended: bool, seconds: f64) -> bool {
    signed_in && !suspended && seconds > 0.0
}

/// Whether the service may be asked for words: it gives them and is not hidden.
fn gives(sv: Service) -> bool {
    crate::services::allows(sv, crate::services::can::LYRICS)
}

/// The YouTube video a downloaded file is of, from its name.
pub fn video(path: &std::path::Path) -> Option<&str> {
    sugar_net::youtube::kept_id(path)
}

/// The YouTube video a file's song was asked as: its own name's, else the video whose note says it was found
/// as this file elsewhere (TIDAL's FLAC of a song lined up from YouTube, `youtube-<id>.elsewhere2.txt`), so its
/// comments and captions are still asked for the words.
fn video_of(path: &std::path::Path) -> Option<String> {
    if let Some(v) = video(path) {
        return Some(v.to_owned());
    }
    let (dir, name) = (path.parent()?, path.file_name()?);
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let file = e.file_name();
        let file = file.to_str()?;
        let stem = file.strip_suffix(".elsewhere2.txt").or_else(|| file.strip_suffix(".elsewhere.txt"))?;
        let id = stem.strip_prefix("youtube-")?;
        // All digits is TIDAL's own track its radio lined up as YouTube's, no video.
        let video = sugar_net::youtube::valid_id(id) && !id.bytes().all(|b| b.is_ascii_digit());
        let to = std::fs::read_to_string(e.path()).ok()?;
        (video && std::path::Path::new(to.trim()).file_name() == Some(name)).then(|| id.to_owned())
    })
}

/// The sites with plain words only, in the order they are trusted, with about how long each takes to answer with
/// a song, in ms: Tone reads two pages, the searched ones a search and a page.
const PAGES: [(&str, Page, u64); 13] = [
    ("genius", sugar_net::genius::find, 1200),
    ("lyrics.ovh", sugar_net::lyricsovh::find, 1000),
    ("azlyrics", sugar_net::pages::azlyrics, 600),
    ("lyricsweb", sugar_net::pages::lyricsweb, 600),
    ("tone", sugar_net::pages::tone, 2500),
    ("azlyrics.biz", sugar_net::pages::azlyrics_biz, 1000),
    ("lyrics.lol", sugar_net::pages::lyrics_lol, 1200),
    ("lyricstranslate", sugar_net::pages::lyricstranslate, 1500),
    ("stixoi.info", sugar_net::pages::stixoi, 1500),
    ("greeklyrics", sugar_net::pages::greeklyrics, 1500),
    ("hiphoplyrics", sugar_net::pages::hiphoplyrics, 1200),
    ("j-lyric", sugar_net::pages::jlyric, 1500),
    ("akordebi.ge", sugar_net::pages::akordebi, 1500),
];

/// How many plain sites are asked at once: the next ones only when these had nothing.
const AT_ONCE: usize = 4;
/// Marks a site's failure that left it resting ([`went_down`]) rather than counted towards [`FAILS`].
const RESTS: &str = "\u{1}";
/// How many times a site may fail in a session before it is left out of it.
const FAILS: u8 = 2;
/// Each plain site's failures this session, in [`PAGES`]' order.
static FAILED: std::sync::Mutex<[u8; 13]> = std::sync::Mutex::new([0; 13]);

/// How long, after a wave of sites began, the answer of site `i` asked by `names` names is waited for: what it is
/// known to take for each, and half again, never past [`WAIT`].
fn pace(i: usize, names: usize) -> std::time::Duration {
    let known = std::time::Duration::from_millis(PAGES[i].2 * 3 / 2) * names.max(1) as u32;
    known.max(LATE).min(WAIT)
}

/// A song's names, and what each plain lyrics page gave for them.
type PagesGave = (Vec<(String, String)>, Vec<(&'static str, Option<String>)>);

/// What the plain lyrics pages gave each song asked this session, by its names: one asked again (its deck
/// reloaded, the other view) is not asked of the sites twice, nothing found included.
static PAGES_ASKED: std::sync::Mutex<Vec<PagesGave>> = std::sync::Mutex::new(Vec::new());

/// The answer kept for `names` this session, if they were asked.
fn pages_asked(names: &[(String, String)]) -> Option<Vec<(&'static str, Option<String>)>> {
    let asked = PAGES_ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    asked.iter().find(|(n, _)| n == names).map(|(_, out)| out.clone())
}

fn keep_pages_asked(names: &[(String, String)], out: &[(&'static str, Option<String>)]) {
    let mut asked = PAGES_ASKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    asked.retain(|(n, _)| n != names);
    if asked.len() >= 64 {
        asked.remove(0);
    }
    asked.push((names.to_vec(), out.to_vec()));
}

/// The plain pages' answer for `names`, asked once a session (see [`ask_pages`]).
fn plain_pages(names: &[(String, String)], fits: &dyn Fn(&str) -> bool) -> Vec<(&'static str, Option<String>)> {
    if let Some(out) = pages_asked(names) {
        return out;
    }
    let out = ask_pages(names, fits);
    keep_pages_asked(names, &out);
    out
}

/// Asks [`PAGES`] by `names` (the likeliest two), [`AT_ONCE`] at a time in order, until a wave has the words.
/// Once one of a wave answers, those trusted more are waited for only as long as they are known to take; a
/// site failed [`FAILS`] times is left out for the session. One log line says how each answered.
fn ask_pages(names: &[(String, String)], fits: &dyn Fn(&str) -> bool) -> Vec<(&'static str, Option<String>)> {
    let began = std::time::Instant::now();
    let mut said: Vec<String> = Vec::new();
    let mut out: Vec<(&'static str, Option<String>)> = Vec::new();
    let failed = |i: usize| FAILED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[i] >= FAILS;
    let asked: Vec<usize> = (0..PAGES.len()).filter(|&i| !failed(i) && !down(PAGES[i].0)).collect();
    for wave in asked.chunks(AT_ONCE) {
        let start = std::time::Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        for &i in wave {
            let (tx, names, find) = (tx.clone(), names.to_vec(), PAGES[i].1);
            std::thread::spawn(move || {
                let mut why = None;
                for (a, t) in &names {
                    match find(a, t) {
                        Ok(Some(text)) => {
                            came_back(PAGES[i].0);
                            return tx.send((i, Some(Ok(text))));
                        }
                        Ok(None) => came_back(PAGES[i].0),
                        // Too many asks, a refusal or no answer: the site rests, longer each time in a row, and
                        // the other names are not asked of it meanwhile.
                        Err(e) => match Fault::of(&e) {
                            Some(fault) => {
                                went_down(PAGES[i].0, fault, &e);
                                return tx.send((i, Some(Err(format!("{RESTS}{e}")))));
                            }
                            None => why = Some(e.to_string()),
                        },
                    }
                }
                tx.send((i, why.map(Err)))
            });
        }
        drop(tx);
        let mut got: Vec<(usize, Option<Result<String, String>>)> = Vec::new();
        let done = |got: &[(usize, Option<Result<String, String>>)], i: usize| got.iter().any(|g| g.0 == i);
        loop {
            // The most trusted answer so far, and the sites above it still out.
            let best = got.iter().filter(|g| matches!(g.1, Some(Ok(_)))).map(|g| g.0).min();
            let above: Vec<usize> =
                wave.iter().copied().filter(|&i| best.is_none_or(|b| i < b) && !done(&got, i)).collect();
            if above.is_empty() {
                break;
            }
            let until = match best {
                Some(_) => above.iter().map(|&i| start + pace(i, names.len())).max().unwrap_or(start),
                None => start + WAIT,
            };
            match rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
                // Words in another writing than the title's are no answer, and end no wave.
                Ok((i, Some(Ok(text)))) if !fits(&text) => got.push((i, None)),
                Ok(g) => got.push(g),
                Err(_) => break,
            }
        }
        for &i in wave {
            let who = PAGES[i].0;
            match got.iter().find(|g| g.0 == i).map(|g| &g.1) {
                Some(Some(Ok(_))) => said.push(format!("{who} plain")),
                Some(Some(Err(why))) if why.starts_with(RESTS) => {
                    said.push(format!("{who} refused ({}), resting", &why[RESTS.len()..]));
                }
                Some(Some(Err(why))) => {
                    let mut fails = FAILED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    fails[i] = fails[i].saturating_add(1);
                    let out = if fails[i] >= FAILS { ", left out for the session" } else { "" };
                    said.push(format!("{who} refused ({why}){out}"));
                }
                Some(None) => said.push(format!("{who} none")),
                None => said.push(format!("{who} not waited for")),
            }
        }
        let had = got.iter().any(|g| matches!(g.1, Some(Ok(_))));
        for &i in wave {
            let text = got.iter_mut().find(|g| g.0 == i).and_then(|g| g.1.take()).and_then(Result::ok);
            out.push((PAGES[i].0, text));
        }
        if had {
            break;
        }
    }
    crate::log::note(&format!(
        "lyrics pages: asked {} sites in {} ms: {}",
        said.len(),
        began.elapsed().as_millis(),
        said.join(", ")
    ));
    out
}

/// What was found online for a track.
#[derive(Default)]
struct Found {
    text: Option<String>,
    /// Found by a title alone, and borne out by nothing else.
    unsure: bool,
    /// From the very recording, found by its ISRC.
    exact: bool,
    /// What YouTube Music calls the song a video is of.
    song: Option<(String, String)>,
    /// Who gave the words and what they were asked by, for the file's stamp: `lrclib:artist - title`.
    from: String,
    /// YouTube's captions made by ear (LRC, marked a program's), kept to fall back on where the aligner hears
    /// the words a person wrote as another song's.
    by_ear: Option<String>,
    /// Plain words of another source not taken (those written under the video, or a site's), kept to fall back
    /// on before [`Found::by_ear`] where the aligner hears those taken as another song's.
    alt: Option<String>,
}

/// How long the services are waited for, at each round of asking: one that hangs is left behind.
const WAIT: std::time::Duration = std::time::Duration::from_secs(7);
/// How much longer the others are waited for once one service has answered.
const LATE: std::time::Duration = std::time::Duration::from_millis(1500);

/// Something to be asked, on a thread of its own.
type Job<T> = Box<dyn FnOnce() -> Option<T> + Send>;

/// Runs every one of `jobs` at once, and gives what each came back with inside [`WAIT`], in their order.
fn at_once<T: Send + 'static>(jobs: Vec<Job<T>>) -> Vec<Option<T>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut out: Vec<Option<T>> = jobs.iter().map(|_| None).collect();
    for (i, job) in jobs.into_iter().enumerate() {
        let tx = tx.clone();
        std::thread::spawn(move || tx.send((i, job())));
    }
    drop(tx);
    let mut until = std::time::Instant::now() + WAIT;
    while let Ok((i, got)) = rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
        // Once one has answered, the rest get a moment more, not the whole wait: one slow service holds none up.
        if got.is_some() {
            until = until.min(std::time::Instant::now() + LATE);
        }
        out[i] = got;
    }
    out
}

/// Starts `job` on a thread of its own; its answer is taken, with [`taken`]. Every source is started at once, so the slowest is waited for once rather than one after another.
fn started<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> std::sync::mpsc::Receiver<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(job()));
    rx
}

/// What a [`started`] job came back with, waiting for it no later than `until`.
fn taken<T>(rx: std::sync::mpsc::Receiver<T>, until: std::time::Instant) -> Option<T> {
    rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now())).ok()
}

/// Services left out of the asking: who, until when, and how many times running they failed. Each round of asking
/// would wait on them for nothing, or be turned away again.
static DOWN: std::sync::Mutex<Vec<(&'static str, std::time::Instant, u32)>> = std::sync::Mutex::new(Vec::new());

/// Why a service is left out: it did not answer in time or at all, it said it was asked too often (429), or it
/// turned the app away outright (403), which a short wait does not change.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    Silent,
    Busy,
    Barred,
}

impl Fault {
    fn of(e: &sugar_net::Error) -> Option<Self> {
        match e {
            sugar_net::Error::Status(429) => Some(Self::Busy),
            sugar_net::Error::Status(403) => Some(Self::Barred),
            sugar_net::Error::Unreachable => Some(Self::Silent),
            e if e.to_string().contains("timeout") || e.to_string().contains("timed out") => Some(Self::Silent),
            _ => None,
        }
    }
}

/// How long a service is left out after its `strikes`th fault in a row: doubled each time from a first rest that
/// fits the fault (2 minutes for silence, 5 for too many asks, 30 for a refusal), never past 4 hours.
fn rest_for(fault: Fault, strikes: u32) -> std::time::Duration {
    let first = match fault {
        Fault::Silent => 2,
        Fault::Busy => 5,
        Fault::Barred => 30,
    };
    std::time::Duration::from_secs((first << strikes.saturating_sub(1).min(8)).min(240) * 60)
}

fn down(who: &str) -> bool {
    let down = DOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    down.iter().any(|(w, until, _)| *w == who && std::time::Instant::now() < *until)
}

/// Leaves `who` out of the asking for longer each fault in a row ([`rest_for`]); said once a fault, not at every
/// lookup it is left out of. A fault while it is already left out (a job started before) changes nothing.
fn went_down(who: &'static str, fault: Fault, why: &sugar_net::Error) {
    let mut down = DOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = std::time::Instant::now();
    let strikes = match down.iter().position(|(w, ..)| *w == who) {
        Some(i) if now < down[i].1 => return,
        Some(i) => down.remove(i).2 + 1,
        None => 1,
    };
    let rest = rest_for(fault, strikes);
    down.push((who, now + rest, strikes));
    crate::log::note(&format!(
        "lyrics: {who} is left out for {} minutes after {why} ({strikes} in a row)",
        rest.as_secs() / 60
    ));
}

/// `who` answered: its faults in a row are forgotten.
fn came_back(who: &str) {
    DOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(w, ..)| *w != who);
}

/// Asks each of `from` for lyrics by each of `names`, all at once: the answers, with which name and who.
fn ask(from: &[(&'static str, Finder)], names: &[(String, String)], length: f64) -> Vec<(usize, &'static str, String)> {
    let mut jobs: Vec<Job<(usize, &'static str, String)>> = Vec::new();
    // Set once the answers are taken: a service that fails after that held nothing up, and is not noted.
    let settled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for (n, (a, t)) in names.iter().enumerate() {
        for &(who, find) in from.iter().filter(|(who, _)| !down(who)) {
            let (a, t) = (a.clone(), t.clone());
            let settled = settled.clone();
            jobs.push(Box::new(move || match find(&a, &t, length) {
                Ok(got) => {
                    came_back(who);
                    Some((n, who, got?))
                }
                Err(e) => {
                    let fault = Fault::of(&e);
                    // Faults that leave the service out are told by went_down, once; others once the answers wait.
                    if fault.is_none() && !settled.load(std::sync::atomic::Ordering::Relaxed) {
                        crate::log::note(&format!("lyrics {who} \"{a}\" \"{t}\": {e}"));
                    }
                    if let Some(fault) = fault {
                        went_down(who, fault, &e);
                    }
                    None
                }
            }));
        }
    }
    let got = at_once(jobs).into_iter().flatten().collect();
    settled.store(true, std::sync::atomic::Ordering::Relaxed);
    got
}

/// How many other uploads of a song are read for its lyrics, and how far from the track's length, in
/// seconds, one may be and still be the same recording.
const UPLOADS: usize = 3;
const SAME_LENGTH: u32 = 2;
/// Other-length uploads (music video, live take) read for plain words only, up to a share of the track's length
/// (at least [`NEAR_LEAST`] s): their times don't fit, their words do (Georgian songs' words sit under the band's
/// own video while the label's upload, the one played, has comments off).
const NEAR_UPLOADS: usize = 3;
const NEAR_SHARE: f64 = 0.25;
const NEAR_LEAST: u32 = 30;

/// What is written under a video and in its captions, and under and in the other uploads of the song: timed
/// lines where anybody has them, else the plain words under the video itself.
fn youtube() -> &'static sugar_net::youtube::YouTube {
    static YOUTUBE: std::sync::OnceLock<sugar_net::youtube::YouTube> = std::sync::OnceLock::new();
    YOUTUBE.get_or_init(|| sugar_net::youtube::YouTube::new("US", ""))
}

/// Whether an upload named `name` of `seconds` may hold the words of the song `title` of `long` seconds, though
/// not the same recording: its name holds the title, and its length is near.
fn near_upload(name: &str, seconds: u32, title: &str, long: u32) -> bool {
    let near = NEAR_LEAST.max((f64::from(long) * NEAR_SHARE) as u32);
    names_song(name, title) && seconds.abs_diff(long) <= near
}

/// Whether an upload's `name` holds the song's `title` as whole words: "Iavnana" is another song than "Nana",
/// and an upload of the same length by another name is another song of the band's ("Tu Gamomicvdi Xels", 191 s,
/// as long as "Nana"), not the same recording.
fn names_song(name: &str, title: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
    };
    let (name, title) = (words(name), words(&bare(title)));
    !title.is_empty() && name.windows(title.len()).any(|w| w == title.as_slice())
}

/// The words written under a video, a failure to read them said.
fn said(video: &str) -> Option<String> {
    let got = sugar_net::said::find(video);
    got.inspect_err(|e| crate::log::note(&format!("lyrics: what is written under {video} not read: {e}")))
        .ok()
        .flatten()
}

/// What [`written`] found: the best words a person wrote (timed first), and captions a machine made by ear.
#[derive(Default)]
struct Written {
    words: Option<String>,
    by_ear: Option<String>,
}

fn written(video: Option<&str>, name: Option<&(String, String)>, seconds: f64) -> Written {
    let mut videos: Vec<String> = video.iter().map(|v| v.to_string()).collect();
    let mut near: Vec<String> = Vec::new();
    let long = seconds.round() as u32;
    if let Some((a, t)) = name.filter(|_| long > 0)
        && let Ok(page) = youtube().search(&format!("{a} {t}"), None)
    {
        // Another upload of the same length is the same recording, and what is timed for it fits this one.
        let (same, other): (Vec<_>, Vec<_>) =
            page.hits.into_iter().partition(|h| h.seconds.abs_diff(long) <= SAME_LENGTH && names_song(&h.title, t));
        let others: Vec<String> =
            same.into_iter().map(|h| h.id).filter(|id| !videos.contains(id)).take(UPLOADS).collect();
        videos.extend(others);
        let others = other.into_iter().filter(|h| near_upload(&h.title, h.seconds, t, long));
        near = others.map(|h| h.id).filter(|id| !videos.contains(id)).take(NEAR_UPLOADS).collect();
    }
    let mut jobs: Vec<Job<String>> = Vec::new();
    for v in &videos {
        let (under, shown) = (v.clone(), v.clone());
        // Their failures are said: on the phone both gave nothing with no word why.
        jobs.push(Box::new(move || said(&under)));
        jobs.push(Box::new(move || {
            youtube()
                .captions(&shown)
                .inspect_err(|e| crate::log::note(&format!("lyrics: captions of {shown} not had: {e}")))
                .ok()
                .flatten()
        }));
    }
    for v in &near {
        let under = v.clone();
        // Their times are of another recording: plain words only.
        jobs.push(Box::new(move || said(&under).filter(|t| !t.starts_with('['))));
    }
    let got = at_once(jobs);
    let (ear, got): (Vec<_>, Vec<_>) =
        got.into_iter().enumerate().partition(|(_, t)| t.as_deref().is_some_and(sugar_net::youtube::by_ear));
    let by_ear = ear.into_iter().find_map(|(_, t)| t);
    let timed = got.iter().filter_map(|(_, t)| t.as_ref()).find(|text| text.starts_with('['));
    // Plain words: the video's own, else the most song-like under another upload by the song's name. Those may be
    // of another version; the aligner tells another song's apart by what it hears sung.
    let plain = || {
        let own = got.iter().find(|(i, _)| *i == 0 && video.is_some()).and_then(|(_, t)| t.clone());
        own.or_else(|| {
            let others = got.iter().filter(|(i, _)| *i > 0).filter_map(|(_, t)| t.clone());
            others.max_by_key(|t| sugar_net::said::likeness(t))
        })
    };
    let words = timed.cloned().or_else(plain);
    if words.is_none() && !near.is_empty() {
        crate::log::note(&format!("lyrics: nothing written under {} uploads of another length either", near.len()));
    }
    Written { words, by_ear }
}

/// Lyrics found online, those timed word by word wanted most, then timed lines. A downloaded video goes by its
/// YouTube Music name first, and its words there are what the others' are held against; those like `refused`
/// are passed over. Plain words are the last resort.
fn fetch(video: Option<&str>, artist: &str, title: &str, seconds: f64, refused: Option<&str>) -> Found {
    let began = std::time::Instant::now();
    let mut names = names(artist, title);
    let tube = gives(Service::YouTube);
    let song = video.filter(|_| tube).and_then(|v| sugar_net::ytmusic::song_of(v).ok()).unwrap_or_default();
    let mut found = Found::default();
    if !song.title.is_empty() && !song.artist.is_empty() {
        crate::log::note(&format!("lyrics: the video is \"{}\" by \"{}\"", song.title, song.artist));
        let known = self::names(&song.artist, &song.title);
        found.song = known.first().cloned();
        names.retain(|n| !known.contains(n));
        // The video's own name goes first where it names the artist: YouTube Music may have a channel's.
        let at = usize::from(names.first().is_some_and(|n| !n.0.is_empty() && bare(title).contains(" - ")));
        names.splice(at..at, known);
        names.sort_by_key(|n| n.0.is_empty());
    }
    let sure = song.words;
    let fits = |who: &str, text: &str| {
        let other = sure.as_deref().is_some_and(|sure| alike(text, sure) < SAME && worded_as(sure).len() >= 8);
        let again = refused.is_some_and(|r| alike(text, r) >= SAME);
        let foreign = !spoken(title, text);
        if other || again || foreign {
            crate::log::note(&format!("lyrics from {who} are another song's"));
        }
        !(other || again || foreign)
    };
    // Plain words and where they came from, for the log.
    let mut plain: Option<(String, String)> = sure.clone().map(|t| ("what the song came with".to_owned(), t));
    // Everything any service has said, for telling whether two of them agree.
    let mut seen: Vec<String> = Vec::new();
    let mut asked = 0;
    // A hidden service is left out before asking, not refused after.
    let all: Vec<(&str, Finder)> = [
        ("lrclib", sugar_net::lrclib::find as Finder, None),
        ("youtube music", sugar_net::ytmusic::find, Some(Service::YouTube)),
        ("netease", sugar_net::netease::find, None),
        ("kugou", sugar_net::kugou::find, None),
        ("qq", sugar_net::qq::find, None),
        ("lrc.red", sugar_net::lrcred::find, None),
        ("deezer", sugar_net::deezer::find, Some(Service::Deezer)),
    ]
    .into_iter()
    .filter(|(_, _, sv)| sv.is_none_or(gives))
    .map(|(who, find, _)| (who, find))
    .collect();
    // The likeliest name alone, as it mostly is enough; then the others together; then all with no length
    // given, of the one service that still goes by the name then. The others take their first hit.
    let most = names.len().min(1);
    let rounds =
        [(0..most, seconds, 0..all.len()), (most..names.len(), seconds, 0..all.len()), (0..names.len(), 0.0, 0..1)];
    // Every round, and every later source, is asked at once; they are still weighed in this order.
    let asking: Vec<_> = rounds
        .into_iter()
        .map(|(range, length, from)| {
            // With no length to go by at all, nobody's first hit is to be trusted.
            let round = names[range].to_vec();
            if round.is_empty() || seconds <= 0.0 {
                return None;
            }
            asked += round.len() * from.len();
            let from = all[from].to_vec();
            let answers = {
                let round = round.clone();
                started(move || ask(&from, &round, length))
            };
            Some((round, answers))
        })
        .collect();
    // The playing video's own captions, written by a person: its very words, timed to this upload. Before any
    // service, which can only guess the song by its name.
    let own = video.filter(|_| tube).map(str::to_owned).map(|v| started(move || youtube().captions(&v).ok().flatten()));
    let own = own.and_then(|own| taken(own, std::time::Instant::now() + WAIT)).flatten();
    // Made by ear, they are the last resort, below any words a person wrote.
    let (own, mut by_ear) = match own {
        Some(t) if sugar_net::youtube::by_ear(&t) => (None, Some(t)),
        own => (own, None),
    };
    if let Some(text) = own.filter(|t| fits("YouTube", t)) {
        crate::log::note(&format!("lyrics from the video's own captions in {} ms", began.elapsed().as_millis()));
        found.text = Some(format!("{CAPTIONS}\n{CHECKED}\n{text}"));
        found.from = format!("youtube:{}", video.unwrap_or_default());
        return found;
    }
    let first = names.first().cloned();
    let named = first.clone().filter(|n| !n.0.is_empty());
    let tidal = named.clone().filter(|_| gives(Service::Tidal)).map(|(a, t)| started(move || tidal(&a, &t, seconds)));
    let spotify = first.clone().filter(|_| gives(Service::Spotify));
    let spotify = spotify.map(|(a, t)| started(move || crate::spotify::words(&a, &t, seconds)));
    let instagram =
        named.filter(|_| gives(Service::Instagram)).map(|(a, t)| started(move || instagram(&a, &t, seconds)));
    let under = {
        let (video, name) = (video.map(str::to_owned), first.clone().filter(|n| !n.0.is_empty() && tube));
        started(move || if tube { written(video.as_deref(), name.as_ref(), seconds) } else { Written::default() })
    };
    // Each source gives up on its own after [`WAIT`]; a search first can take as long again.
    let until = std::time::Instant::now() + WAIT * 2;
    // TIDAL's own words for its own recording, timed: before the services that guess the song by its name.
    let tidal = tidal.and_then(|t| taken(t, until)).flatten().filter(|text| fits("tidal", text));
    if timed(tidal.as_deref()) {
        crate::log::note(&format!("lyrics timed from tidal in {} ms", began.elapsed().as_millis()));
        found.text = tidal;
        found.from = first.as_ref().map(|(a, t)| format!("tidal:{a} - {t}")).unwrap_or_default();
        return found;
    }
    let mut twin = names.first().and_then(twin);
    for (round, answers) in asking.into_iter().flatten() {
        let round = &round[..];
        // The Latin spelling's answers are weighed only once the native name found nothing right.
        if let Some((a, t)) = twin.take_if(|n| round.contains(n)) {
            crate::log::note(&format!("lyrics: asked again as \"{a} {t}\""));
        }
        let mut got = taken(answers, until).unwrap_or_default();
        got.retain(|(_, who, text)| fits(who, text));
        // Services that agree, each once: one service asked under two names gives its one answer twice.
        let agreed = |text: &str| {
            let mut who: Vec<&str> = got.iter().filter(|g| alike(text, &g.2) >= SAME).map(|g| g.1).collect();
            who.sort_unstable();
            who.dedup();
            who.len() + seen.iter().filter(|other| alike(text, other) >= SAME).count()
        };
        // The likelier name first; then words a person timed one by one over lines; then those more agree with.
        let rank = |g: &&(usize, &str, String)| (std::cmp::Reverse(g.0), worded(Some(&g.2)), agreed(&g.2));
        // Found by a title alone, or by a loose service, with nobody agreeing: as likely another song's ("2100"
        // brought Spanish words). Not shown; no lyrics do better than another song's. Itself agrees once.
        let doubted = |g: &(usize, &str, String)| {
            (round[g.0].0.is_empty() || LOOSE.contains(&g.1)) && sure.is_none() && agreed(&g.2) < 2
        };
        if let Some((n, who, text)) = got.iter().filter(|g| g.2.contains('[') && !doubted(g)).max_by_key(rank) {
            let (a, t) = &round[*n];
            found.unsure = false;
            let how = if worded(Some(text)) { "timed by word" } else { "timed" };
            let doubt = if found.unsure { ", unsure" } else { "" };
            let took = began.elapsed().as_millis();
            crate::log::note(&format!(
                "lyrics {how} from {who} as \"{a}\" \"{t}\" after {asked} asks, {took} ms{doubt}"
            ));
            found.text = Some(text.clone());
            found.from = format!("{who}:{a} - {t}");
            return found;
        }
        plain = plain.or_else(|| got.iter().find(|g| !doubted(g)).map(|g| (g.1.to_owned(), g.2.clone())));
        seen.extend(got.into_iter().map(|g| g.2));
    }
    if let (Some((a, t)), Some(spotify)) = (names.first(), spotify) {
        let (got, exact) = taken(spotify, until).flatten().map_or((None, false), |(text, exact)| (Some(text), exact));
        let got = got.filter(|text| fits("spotify", text));
        if timed(got.as_deref()) {
            let how = if exact { "by ISRC" } else { "by name, unsure" };
            crate::log::note(&format!("lyrics timed from spotify as \"{a}\" \"{t}\", {how}"));
            (found.text, found.exact, found.unsure) = (got, exact, !exact);
            found.from = format!("spotify:{a} - {t}");
            return found;
        }
        plain = plain.or(got.map(|t| ("spotify".to_owned(), t)));
    }
    plain = plain.or(tidal.map(|t| ("tidal".to_owned(), t)));
    if let (Some((a, t)), Some(instagram)) = (names.first(), instagram) {
        let got = taken(instagram, until).flatten().filter(|text| fits("instagram", text));
        if timed(got.as_deref()) {
            crate::log::note(&format!("lyrics timed from instagram as \"{a}\" \"{t}\""));
            found.text = got;
            found.from = format!("instagram:{a} - {t}");
            return found;
        }
    }
    let under = taken(under, until).unwrap_or_default();
    by_ear = by_ear.or(under.by_ear);
    let under = under.words.filter(|text| fits("YouTube", text));
    if timed(under.as_deref()) {
        crate::log::note("lyrics timed from what is written under an upload of the song, or in its captions");
        found.text = under;
        found.from = format!("youtube:{}", video.unwrap_or_default());
        return found;
    }
    // The words not taken are kept to fall back on, each held against the singing in turn.
    let mut alt = vec![under.clone()];
    if plain.is_none() {
        // Asked only now that no timed words came: the plain pages are the last resort.
        let two: Vec<_> = names.iter().take(2).cloned().collect();
        let got = if sure.is_none() { plain_pages(&two, &|t| spoken(title, t)) } else { Vec::new() };
        let had = got.into_iter().find_map(|(who, text)| Some((who, text.filter(|t| spoken(title, t))?)));
        // A site's few lines (one line of "Nana" from akordebi.ge) give way to more of the song written under it.
        alt.push(had.as_ref().map(|h| h.1.clone()));
        let under = under.filter(|u| had.as_ref().is_none_or(|h| more_of_a_song(u, &h.1)));
        plain = match (had, under) {
            (_, Some(u)) => Some(("what is written under the video".to_owned(), u)),
            (Some((who, text)), None) => Some((who.to_owned(), text)),
            (None, None) => None,
        };
    }
    let by_ear = by_ear.filter(|t| fits("YouTube", t));
    found.by_ear = by_ear.as_ref().map(|t| format!("{}\n{t}", lrc::AUTO));
    if plain.is_none()
        && let Some(text) = by_ear
    {
        // Nobody wrote the words down: YouTube's by ear, its lines' times kept, marked as a program's so a
        // person's found later take over.
        crate::log::note("lyrics from YouTube's captions made by ear, as nobody wrote the words down");
        found.text = Some(format!("{}\n{text}", lrc::AUTO));
        found.from = format!("youtube by ear:{}", video.unwrap_or_default());
        return found;
    }
    found.alt = alt.into_iter().flatten().find(|a| plain.as_ref().is_some_and(|p| p.1 != *a));
    let what = plain.as_ref().map_or_else(|| "nothing".to_owned(), |(who, _)| format!("plain words only, from {who}"));
    let took = began.elapsed().as_millis();
    crate::log::note(&format!("lyrics for \"{artist}\" \"{title}\": {what} after {asked} asks, {took} ms"));
    found.from = plain.as_ref().map(|p| format!("{}:{artist} - {title}", p.0)).unwrap_or_default();
    found.text = plain.map(|p| p.1);
    found
}

/// Whether words `a` hold more of a song than `b`: more lines, a chorus sung again counting more.
fn more_of_a_song(a: &str, b: &str) -> bool {
    sugar_net::said::likeness(a) > sugar_net::said::likeness(b)
}

/// The artist and title a stream is to be kept by, from the name its service gave it and what YouTube Music
/// calls the song: what the video's name says of itself first, as that keeps a Greek name in Greek.
pub fn known(artist: &str, title: &str, song: Option<(String, String)>) -> (String, String) {
    let own = names(artist, title).swap_remove(0);
    if bare(title).contains(" - ") { own } else { song.unwrap_or(own) }
}

/// Marks a kept `.lrc` whose video was asked for its own captions: they are in it, or the video has none.
const CAPTIONS: &str = "[re:DJ Sugar asked the video v2]";

/// Lyrics for a file: its `.lrc` beside it, else what is found online, saved beside it for next time. Words kept
/// without times are asked for again, in case somebody has timed them since.
pub fn find(path: &std::path::Path, artist: &str, title: &str, seconds: f64, online: bool) -> Lyrics {
    find_named(path, artist, title, seconds, online).0
}

/// The files whose lyrics are being looked for now.
static LOOKING: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
static LOOKED: std::sync::Condvar = std::sync::Condvar::new();

/// One look for a file's lyrics at a time: the same song loaded again meanwhile waits and reads what the first
/// kept, where four loads of one song each asked every site.
struct Looking(std::path::PathBuf);

impl Looking {
    fn begin(path: &std::path::Path) -> Self {
        let mut all = LOOKING.lock().unwrap_or_else(|e| e.into_inner());
        while all.iter().any(|p| p == path) {
            all = LOOKED.wait(all).unwrap_or_else(|e| e.into_inner());
        }
        all.push(path.to_owned());
        Self(path.to_owned())
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        LOOKING.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| *p != self.0);
        LOOKED.notify_all();
    }
}

/// [`find`], and with it what YouTube Music calls the song, where it was asked.
pub fn find_named(
    path: &std::path::Path,
    artist: &str,
    title: &str,
    seconds: f64,
    online: bool,
) -> (Lyrics, Option<(String, String)>) {
    let _one = Looking::begin(path);
    let lrc = path.with_extension("lrc");
    let kept = std::fs::read_to_string(&lrc).ok();
    // Words in the lyrics folder that differ from those kept were put or changed there by hand: they
    // win, and are kept beside the song as fixed by hand.
    if let Some(hand) = crate::mods::lyrics::read(path, artist, title)
        .filter(|h| kept.as_deref().is_none_or(|k| k.trim() != h.trim()) && !Lyrics::parse(h).lines.is_empty())
    {
        let _ = std::fs::write(&lrc, format!("{EDITED}\n{hand}"));
        return (Lyrics::parse(&hand), None);
    }
    // Credits once taken for a song (a video's crew list, even after being timed by ear) are dropped, so the song's
    // own words are looked for again: a timed `.lrc` is otherwise kept for good.
    let kept = kept.filter(|t| !sugar_net::said::credits(t)).or_else(|| {
        let _ = std::fs::remove_file(&lrc);
        None
    });
    if let Some(text) = kept.as_deref().filter(|t| marked(t, EDITED)) {
        return (Lyrics::parse(text), None);
    }
    // Matched to a song of another length (more than 2 s off), they are looked for again.
    let off = kept.as_deref().and_then(stamped_length).is_some_and(|l| seconds > 0.0 && (l - seconds).abs() > 2.0);
    // Words this app wrote down by ear give way to a person's, once those are found with times.
    let ours = off || kept.as_deref().is_some_and(lrc::is_auto);
    if !online || (timed(kept.as_deref()) && !ours) {
        // Kept from a site, which may spell the song wrong: the video's own captions, written by a person, take
        // over once found. Asked once a video: the mark says it was.
        if let (true, Some(v), Some(text)) = (online && gives(Service::YouTube), video(path), &kept)
            && !text.lines().take(20).any(|l| l.trim() == CAPTIONS)
        {
            // Only a clear answer is kept: turned away now, they are asked for again next time.
            let own = match youtube().captions(v) {
                Ok(own) => own.filter(|t| !sugar_net::youtube::by_ear(t) && spoken(title, t)),
                Err(e) => {
                    crate::log::note(&format!("lyrics: the video's own captions not asked: {e}"));
                    return (Lyrics::parse(text), None);
                }
            };
            crate::log::note(&format!(
                "lyrics: the video's own captions {}",
                if own.is_some() { "replace those kept" } else { "aren't there" }
            ));
            let text = match own {
                Some(own) => format!("{CAPTIONS}\n{CHECKED}\n{own}"),
                None => format!("{CAPTIONS}\n{text}"),
            };
            let _ = std::fs::write(&lrc, &text);
            return (Lyrics::parse(&text), None);
        }
        return (kept.map(|t| Lyrics::parse(&t)).unwrap_or_default(), None);
    }
    let refused = std::fs::read_to_string(path.with_extension(REFUSED)).ok();
    let folder = (artist.trim().is_empty() && !bare(title).contains(" - ")).then(|| folder_artist(path)).flatten();
    let artist = folder.as_deref().unwrap_or(artist);
    let asked_as = video_of(path);
    if video(path).is_none()
        && let Some(v) = &asked_as
    {
        crate::log::note(&format!(
            "lyrics: {} was asked as YouTube's {v}: its words and captions are asked",
            shown(path)
        ));
    }
    let found = fetch(asked_as.as_deref(), artist, title, seconds, refused.as_deref());
    if let Some(text) = &found.text
        && better(text, kept.as_deref())
    {
        let mark = match (found.unsure, found.exact) {
            (true, _) => format!("{UNSURE}\n"),
            (false, true) => format!("{EXACT}\n"),
            _ => String::new(),
        };
        let from = format!("{FROM_TAG}{}]", found.from.replace([']', '\n'], " "));
        write_whole(&lrc, &format!("{mark}{}\n{from}\n{text}", song_stamp(artist, title, seconds)));
        let ear = path.with_extension(EAR);
        match found.by_ear.as_deref().filter(|ear| ear != text) {
            Some(captions) => write_whole(&ear, captions),
            None => drop(std::fs::remove_file(&ear)),
        }
        let alt = path.with_extension(ALT);
        match found.alt.as_deref().filter(|alt| alt != text) {
            Some(words) => write_whole(&alt, words),
            None => drop(std::fs::remove_file(&alt)),
        }
        return (Lyrics::parse(text), found.song);
    }
    // Untimed words kept from before that read as no song (a video's credits) are not shown, nor kept.
    let kept = kept.filter(|t| t.contains('[') || sugar_net::said::likeness(t) >= sugar_net::said::LIKE_A_SONG);
    if kept.is_none() {
        let _ = std::fs::remove_file(&lrc);
    }
    (kept.map(|t| Lyrics::parse(&t)).unwrap_or_default(), found.song)
}

/// Whether lyrics just found take over from those kept: timed ones always, untimed ones when nothing is kept or
/// what is kept is untimed and reads less like a song.
fn better(found: &str, kept: Option<&str>) -> bool {
    let Some(kept) = kept else { return true };
    found.contains('[') || !kept.contains('[') && sugar_net::said::likeness(found) > sugar_net::said::likeness(kept)
}

/// Timed lines for one song inside a mix, by its name alone: nothing is kept on disk, as the file is the mix.
pub fn of_song(artist: &str, title: &str, seconds: f64) -> Vec<Line> {
    fetch(None, artist, title, seconds, None).text.map(|t| Lyrics::parse(&t).lines).unwrap_or_default()
}

/// The vocal level, of 255, from which a moment counts as sung.
pub(crate) const SUNG: u8 = 128;

/// Gives untimed lines times from where the track is sung: `levels` are its vocal levels, `rate` a second. The lines are laid
/// over the sung stretches in order, each taking a share of them by its length. False, with nothing changed, when nothing is sung.
pub fn spread(lines: &mut [Line], levels: &[u8], rate: f64) -> bool {
    let sung: Vec<usize> = levels.iter().enumerate().filter(|(_, v)| **v >= SUNG).map(|(i, _)| i).collect();
    let all: usize = lines.iter().map(|l| l.text.chars().count() + 1).sum();
    if sung.is_empty() || all == 0 || rate <= 0.0 {
        return false;
    }
    let mut before = 0;
    for l in lines {
        l.start = Some(sung[before * sung.len() / all] as f64 / rate);
        before += l.text.chars().count() + 1;
    }
    true
}

/// Where listening to a track says how far along it is.
pub type Said = std::sync::Arc<dyn Fn(News) + Send + Sync>;

/// What listening to a file has to tell as it goes.
pub enum News {
    /// How far it has come, in words.
    Now(String),
}

fn report(said: Said) -> djsugar_engine::word_timing::Report {
    use djsugar_engine::word_timing::Stage;
    std::sync::Arc::new(move |stage| {
        let Stage::Listening(part) = stage;
        said(News::Now(format!("Listening {part}%")));
    })
}

/// Files whose listening was called off: left alone until the app is started again.
static CALLED_OFF: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Calls off the listening to the file at `path`.
pub fn call_off(path: &std::path::Path) {
    CALLED_OFF.lock().unwrap_or_else(|e| e.into_inner()).push(path.to_owned());
    djsugar_engine::word_timing::stop();
}

fn called_off(path: &std::path::Path) -> bool {
    CALLED_OFF.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == path)
}

/// The file each deck holds: only those are worth listening to.
static WANTED: std::sync::Mutex<Vec<(usize, std::path::PathBuf)>> = std::sync::Mutex::new(Vec::new());

/// The file being listened to now.
static HEARD: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// Notes that `deck` now holds the file at `path`. A song listened to that no deck holds any longer is let be at
/// once: skipped past, it kept a core for half a minute more.
pub fn want(deck: usize, path: &std::path::Path) {
    let mut wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    wanted.retain(|(d, _)| *d != deck);
    wanted.push((deck, path.to_owned()));
    let heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    if heard.as_ref().is_some_and(|h| !wanted.iter().any(|(_, p)| p == h)) {
        djsugar_engine::word_timing::stop();
    }
}

/// Whether a deck holds the file at `path`, or the file it gave way to; or it is the song lined up next.
fn held(path: &std::path::Path) -> bool {
    let wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    let next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
    wanted.iter().map(|(_, p)| p).chain(next.as_ref()).any(|p| p == path || djsugar_engine::cache::replaced(p) == path)
}

/// The file of the song lined up next, its words timed ahead while another plays.
static NEXT: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// Whether lyrics are looked for online and timed by ear, as the decks last loaded them.
static EARS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Notes whether lyrics are looked for `online` and timed by `ear`, for the song lined up next.
pub fn ears(online: bool, ear: bool) {
    EARS.store(u8::from(online) | u8::from(ear) << 1, std::sync::atomic::Ordering::Relaxed);
}

/// Whether lyrics timed by ear are written down as the song's `.lrc`, as Save lyrics to device says.
static SAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn save_timed(on: bool) {
    SAVE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The aligner's version stamped on what it timed: raised when it times better, so older files are timed again.
const ALIGNER: &str = "[re:DJ Sugar aligner qwen3-forced v1]";
const ALIGNER_TAG: &str = "[re:DJ Sugar aligner ";
/// What the song was matched as when its lyrics were found: `[re:DJ Sugar song <seconds>|<artist>|<title>]`.
const SONG_TAG: &str = "[re:DJ Sugar song ";
/// Where the words came from: `[re:DJ Sugar from <provider>:<what it was asked by or its ID>]`.
const FROM_TAG: &str = "[re:DJ Sugar from ";
/// Lyrics the DJ fixed by hand: nothing found or heard later writes over them.
pub(crate) const EDITED: &str = "[re:DJ Sugar edited]";

pub(crate) fn marked(text: &str, mark: &str) -> bool {
    text.lines().take(20).any(|l| l.trim().starts_with(mark))
}

/// The song stamp's length, when the text has one.
fn stamped_length(text: &str) -> Option<f64> {
    let l = text.lines().take(20).find_map(|l| l.trim().strip_prefix(SONG_TAG))?;
    l.split('|').next()?.trim().parse().ok()
}

fn song_stamp(artist: &str, title: &str, seconds: f64) -> String {
    let clean = |s: &str| s.replace(['|', ']', '\n'], " ");
    format!("{SONG_TAG}{seconds:.1}|{}|{}]", clean(artist), clean(title))
}

/// Written whole or not at all: to a file beside it, then put in its place, and copied to the lyrics folder.
pub(crate) fn write_whole(lrc: &std::path::Path, text: &str) {
    let tmp = lrc.with_extension("lrc.part");
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, lrc).is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    crate::mods::lyrics::write(lrc, text);
}

/// Keeps lyrics whose words were placed in part (in a short separated region) beside the file: stamped by this
/// aligner but not checked, so a deck that loads it still holds them against the whole song; kept stamps stay,
/// and lyrics the DJ fixed are left alone.
pub fn keep_heard_in_part(path: &std::path::Path, lines: &[Line]) {
    let lrc = path.with_extension("lrc");
    let kept = std::fs::read_to_string(&lrc).unwrap_or_default();
    if !SAVE.load(std::sync::atomic::Ordering::Relaxed) || marked(&kept, EDITED) {
        return;
    }
    let stamps: String = kept
        .lines()
        .take(20)
        .filter(|l| l.trim().starts_with("[re:") && l.trim() != CHECKED && !l.trim().starts_with(ALIGNER_TAG))
        .map(|l| format!("{l}\n"))
        .collect();
    write_whole(&lrc, &format!("{ALIGNER}\n{stamps}{}", lrc::to_lrc(lines)));
}

/// Writes timed lyrics, marked checked by this aligner, when they are to be saved and the DJ has not fixed them.
fn keep_timed(lrc: &std::path::Path, text: &str) {
    let edited = std::fs::read_to_string(lrc).is_ok_and(|t| marked(&t, EDITED));
    if SAVE.load(std::sync::atomic::Ordering::Relaxed) && !edited {
        let body: String = text
            .lines()
            .filter(|l| l.trim() != CHECKED && !l.trim().starts_with(ALIGNER_TAG))
            .map(|l| format!("{l}\n"))
            .collect();
        write_whole(lrc, &format!("{CHECKED}\n{ALIGNER}\n{body}"));
    }
}

/// The song menu's "Wrong lyrics": what is kept is refused, so another result is looked for.
pub fn refuse(path: &std::path::Path) {
    let lrc = path.with_extension("lrc");
    if let Ok(kept) = std::fs::read_to_string(&lrc) {
        let _ = std::fs::write(path.with_extension(REFUSED), kept);
    }
    let _ = std::fs::remove_file(lrc);
}

/// The song menu's "Retime lyrics": the marks that keep the times are dropped, so they are heard again.
pub fn retime(path: &std::path::Path) {
    let lrc = path.with_extension("lrc");
    let Ok(kept) = std::fs::read_to_string(&lrc) else { return };
    let keep = |l: &&str| ![CHECKED, EDITED].contains(&l.trim()) && !l.trim().starts_with(ALIGNER_TAG);
    write_whole(&lrc, &kept.lines().filter(keep).map(|l| format!("{l}\n")).collect::<String>());
}

/// The song menu's lyrics nudge: every time moved by `by` seconds and the file marked as the DJ's own.
pub fn nudge(path: &std::path::Path, by: f64) {
    let lrc = path.with_extension("lrc");
    let Ok(kept) = std::fs::read_to_string(&lrc) else { return };
    let Some(mut lines) = lrc::parse(&kept).filter(|l| l.iter().any(|l| l.start.is_some())) else { return };
    let moved = |t: f64| (t + by).max(0.0);
    for l in &mut lines {
        l.start = l.start.map(moved);
        l.end = l.end.map(moved);
        for w in &mut l.words {
            w.start = moved(w.start);
        }
    }
    let marks: String = kept
        .lines()
        .take(20)
        .filter(|l| l.trim().starts_with("[re:") && l.trim() != EDITED)
        .map(|l| format!("{l}\n"))
        .collect();
    write_whole(&lrc, &format!("{EDITED}\n{marks}{}", lrc::to_lrc(&lines)));
}

/// Lets go of the song lined up next unless it is the one with YouTube `id`: the line changed. Its listening stops.
pub fn next_is(id: &str) {
    let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
    if next.as_ref().is_some_and(|p| sugar_net::youtube::kept_id(p) != Some(id)) {
        let gone = next.take();
        drop(next);
        if *HEARD.lock().unwrap_or_else(|e| e.into_inner()) == gone && !gone.as_deref().is_some_and(held) {
            djsugar_engine::word_timing::stop();
        }
    }
}

/// Times the words of the song lined up next, at `path`, while another plays: kept beside it as its `.lrc`, so
/// the deck it is loaded to has them at once. Only that one song; it waits behind the decks' own listening, for
/// the heat, and gives way to any work a deck asks for.
pub fn ahead(path: &std::path::Path, artist: &str, title: &str, seconds: f64) {
    let ears = EARS.load(std::sync::atomic::Ordering::Relaxed);
    if ears & 2 == 0 || !djsugar_engine::background::playing() || held(path) {
        return;
    }
    *NEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.to_owned());
    djsugar_engine::background::lower_priority();
    let began = std::time::Instant::now();
    let lyrics = find(path, artist, title, seconds, ears & 1 != 0);
    if lyrics.lines.is_empty() || !lyrics.untimed() && !unchecked(path) {
        return;
    }
    if by_ear(path, lyrics, std::sync::Arc::new(|_| {})).is_some() {
        crate::log::note(&format!("lyrics for {title} timed ahead in {} ms", began.elapsed().as_millis()));
    }
}

/// A file as the log names it: its name alone.
fn shown(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Whether the deck holding the file at `path` plays.
fn playing(path: &std::path::Path) -> bool {
    let wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    let on = |p: &std::path::Path| p == path || djsugar_engine::cache::replaced(p) == path;
    wanted.iter().any(|(d, p)| on(p) && djsugar_engine::background::deck_playing(*d))
}

/// Gives a file's lyrics what they lack by listening to it, one track at a time: times for words that have none,
/// or times set right. None when the track has left its deck meanwhile, has no lyrics to time, or nothing sung was
/// made out. Words are never written down by ear: that took a second, larger model and minutes of every core.
pub fn by_ear(path: &std::path::Path, lyrics: Lyrics, said: Said) -> Option<Lyrics> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A song that left its deck is let be before it queues: it waited behind another for nothing.
    if !held(path) {
        return None;
    }
    // Untimed words are timed first: a check of another song's timed ones under way gives way to them.
    let _wanted = (!lyrics.lines.is_empty() && lyrics.untimed()).then(djsugar_engine::word_timing::wanted);
    let _turn = match TURN.try_lock() {
        Ok(turn) => turn,
        Err(_) => {
            let ahead = HEARD.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let ahead = ahead.as_deref().map_or_else(|| "another song".to_owned(), shown);
            crate::log::note(&format!("lyrics: {} waits to be listened to, behind {ahead}", shown(path)));
            TURN.lock().unwrap_or_else(|e| e.into_inner())
        }
    };
    if called_off(path) || !held(path) {
        return None;
    }
    // Timed ahead while it waited, as the song lined up next: those times are taken, not heard again.
    if lyrics.untimed()
        && let Ok(kept) = std::fs::read_to_string(path.with_extension("lrc")).map(|t| Lyrics::parse(&t))
        && !kept.lines.is_empty()
        && !kept.untimed()
        && !unchecked(path)
    {
        return Some(kept);
    }
    // Its AAC may have given way to its opus meanwhile: the file there now is listened to.
    let swapped = djsugar_engine::cache::replaced(path);
    let path = swapped.as_path();
    // Hot, the words of a song not playing wait for the phone to cool; the one heard now goes on.
    let mut said_held = false;
    while djsugar_engine::background::held_for_heat() && !playing(path) {
        if !said_held {
            crate::log::note(&format!("lyrics: {} waits for the phone to cool", shown(path)));
            said_held = true;
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        if called_off(path) || !held(path) {
            return None;
        }
    }
    *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.to_owned());
    // The aligner, let go after the song before, loads while this one's vocals are separated.
    if !lyrics.lines.is_empty() {
        djsugar_engine::aligner::preload();
    }
    let heard = if lyrics.lines.is_empty() {
        Ok(None)
    } else if lyrics.untimed() {
        time(path, lyrics, said.clone()).map(Some)
    } else if unchecked(path) {
        // A check that gave way to a song's beats or stems is taken up again once they are done, not left until
        // the song next loads.
        let mut tries = 0;
        loop {
            // The check goes last and only while the phone is cool: beside a song's beats or stems it gave way
            // within seconds, its work thrown away, and warmed the phone for nothing.
            let mut said_waits = false;
            while !djsugar_engine::background::words_check_may_start() {
                if !said_waits {
                    crate::log::note(&format!(
                        "lyrics of {}: the check waits for beats, stems and a cool phone",
                        shown(path)
                    ));
                    said_waits = true;
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
                if called_off(path) || !held(path) {
                    return None;
                }
            }
            let got = check(path, &lyrics, said.clone());
            let gave_way = got.as_ref().err().is_some_and(|why| why.starts_with("the check gave way to"));
            if !gave_way || tries >= 3 {
                break got;
            }
            tries += 1;
            if let Err(why) = &got {
                crate::log::note(&format!("lyrics of {}: {why}; checked again once that is done", shown(path)));
            }
        }
    } else {
        Ok(None)
    };
    // Words the aligner does not hear sung where they say are taken for another song's: the next words found are
    // held against the singing in turn (those written under the video, then YouTube's captions made by ear). None
    // left, none are shown, and none kept, so the next load looks again.
    let mut heard = heard;
    while let Some(why) = heard.as_ref().err().filter(|why| djsugar_engine::word_timing::others(why)) {
        crate::log::note(&format!("lyrics dropped: {why}"));
        let _ = std::fs::remove_file(path.with_extension("lrc"));
        heard = match fall_back(path) {
            Some(Next::Words(next)) => {
                crate::log::note(&format!("lyrics: the other words found instead, {} lines", next.lines.len()));
                time(path, next, said.clone()).map(Some)
            }
            Some(Next::ByEar(ear)) => {
                crate::log::note(&format!(
                    "lyrics: YouTube's captions made by ear instead, {} timed lines",
                    ear.lines.len()
                ));
                // Held against the singing too: another song's captions are dropped as well; where the aligner
                // can't tell, they are shown as YouTube timed them.
                match check(path, &ear, said.clone()) {
                    Ok(mended) => Ok(Some(mended.unwrap_or(ear))),
                    Err(why) if djsugar_engine::word_timing::others(&why) => Err(why),
                    Err(_) => Ok(Some(ear)),
                }
            }
            None => {
                *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = None;
                return Some(Lyrics::default());
            }
        };
    }
    *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = None;
    heard.map_err(|why| crate::log::note(&format!("lyrics not heard: {why}"))).ok().flatten()
}

/// Beside a track, YouTube's captions made by ear, kept when a person's words were taken: shown in their place
/// should the aligner hear those as another song's.
const EAR: &str = "ear";

/// Beside a track, the plain words of another source than those taken (written under its video, or a site's):
/// tried first once the aligner drops those taken.
const ALT: &str = "alt";

/// What a track's lyrics fall back on once the aligner drops them.
enum Next {
    /// Another source's plain words, to be timed.
    Words(Lyrics),
    /// YouTube's captions made by ear, timed by line.
    ByEar(Lyrics),
}

/// The next words kept beside the track at `path` once its lyrics were dropped, each side file taken once so
/// none is tried twice: another source's plain words first, then the captions made by ear, kept as its `.lrc`
/// (a program's, so a person's found later replace them).
fn fall_back(path: &std::path::Path) -> Option<Next> {
    let take = |ext: &str| {
        let side = path.with_extension(ext);
        let text = std::fs::read_to_string(&side).ok();
        let _ = std::fs::remove_file(&side);
        text.filter(|t| !sugar_net::said::credits(t))
    };
    if let Some(words) = take(ALT).map(|t| Lyrics::parse(&t)).filter(|l| !l.lines.is_empty()) {
        return Some(Next::Words(words));
    }
    let text = take(EAR).filter(|t| timed(Some(t)))?;
    write_whole(&path.with_extension("lrc"), &text);
    Some(Next::ByEar(Lyrics::parse(&text)))
}

/// Whether the timed lyrics kept beside the file at `path` have yet to be held against it: those found online
/// or put there by hand. What this app heard itself, it need not check.
pub fn unchecked(path: &std::path::Path) -> bool {
    std::fs::read_to_string(path.with_extension("lrc")).is_ok_and(|kept| {
        let stale = !marked(&kept, ALIGNER) && SAVE.load(std::sync::atomic::Ordering::Relaxed);
        timed(Some(&kept)) && !marked(&kept, EDITED) && (stale || !lrc::is_auto(&kept) && !marked(&kept, CHECKED))
    })
}

/// A sure source's lines heard where a quiet voice leaves few letters to hear: well above what chance matches in
/// the same recording ([`djsugar_engine::aligner::above_chance`]) they are this song's, though below the share kept.
fn quiet_but_this_songs() -> bool {
    use djsugar_engine::aligner::{above_chance, last_chance, last_share};
    above_chance(last_share(), last_chance())
}

/// Holds a file's timed lyrics against the singing, once: Some, with every word where it is heard, when they were
/// off or timed by line. The `.lrc` is marked, so the track is not listened to again. Err where the aligner can't
/// tell, or is not on hand yet: the lyrics are checked again when the track next loads.
fn check(path: &std::path::Path, lyrics: &Lyrics, said: Said) -> Result<Option<Lyrics>, String> {
    use djsugar_engine::word_timing::Checked;
    let began = std::time::Instant::now();
    let checked = djsugar_engine::word_timing::check_words(path, &lyrics.lines, report(said));
    let lrc = path.with_extension("lrc");
    let kept = std::fs::read_to_string(&lrc).unwrap_or_default();
    // Lines a source timed are kept as they came where the aligner can't tell, and not heard again each load.
    let checked = match checked {
        Err(why) if why == CANT_TELL && !kept.trim().is_empty() && !kept.starts_with(UNSURE) => {
            crate::log::note("lyrics: the aligner can't tell where these lines are sung; the source's times are kept");
            keep_timed(&lrc, &kept);
            return Ok(None);
        }
        // Heard not where their lines say, a sure source's lines are kept only when enough of their letters are
        // heard: a third for the very recording's (found by ISRC), two fifths for others. Fewer is another song's.
        Err(why)
            if why == djsugar_engine::word_timing::ELSEWHERE
                && !kept.trim().is_empty()
                && !kept.starts_with(UNSURE)
                && (djsugar_engine::aligner::last_share()
                    >= if kept.contains(EXACT) { KEEP_EXACT } else { KEEP_SURE }
                    || quiet_but_this_songs()) =>
        {
            crate::log::note(&format!(
                "lyrics: heard not where their lines say, but {:.0}% of letters heard and the source sure{}: kept",
                djsugar_engine::aligner::last_share() * 100.0,
                if kept.contains(EXACT) { " (by ISRC)" } else { "" }
            ));
            keep_timed(&lrc, &kept);
            return Ok(None);
        }
        c => c?,
    };
    let what = match &checked {
        Checked::Mended(_) => "the times were off and are set by ear",
        Checked::Right => "the times are left as they came",
        Checked::Placed(_) => "the lines are left as they came, their words set by ear",
    };
    crate::log::note(&format!("lyrics checked in {:.0} s: {what}", began.elapsed().as_secs_f64()));
    let mended = if let Checked::Mended(lines) | Checked::Placed(lines) = checked { Some(lines) } else { None };
    let kept = match &mended {
        Some(lines) => lrc::to_lrc(lines),
        None => kept.strip_prefix(UNSURE).unwrap_or(&kept).trim_start().to_owned(),
    };
    keep_timed(&lrc, &kept);
    Ok(mended.map(Lyrics::of))
}

/// What times `words`.
fn by(words: &str) -> &'static str {
    match djsugar_engine::aligner::route(words) {
        djsugar_engine::aligner::Route::Ctc if djsugar_engine::aligner::ctc_ready() => "DJ Sugar's own aligner",
        _ => "the sung stretches",
    }
}

/// Times a file's untimed lyrics and keeps them beside it as an `.lrc`: each word where it is heard sung, or, when
/// the words can't be made out, the lines spread over the sung stretches.
pub fn time(path: &std::path::Path, mut lyrics: Lyrics, said: Said) -> Result<Lyrics, String> {
    let began = std::time::Instant::now();
    let words: String = lyrics.lines.iter().map(|l| l.text.as_str()).collect();
    crate::log::note(&format!("lyrics: timing {} untimed lines by {}", lyrics.lines.len(), by(&words)));
    match djsugar_engine::word_timing::time_words(path, &lyrics.lines, report(said)) {
        Ok(lines) => lyrics = Lyrics::of(lines),
        Err(why) if called_off(path) || djsugar_engine::word_timing::others(&why) => return Err(why),
        Err(why) => {
            crate::log::note(&format!("lyrics not timed by word: {why}"));
            let levels = djsugar_engine::vocals::analyse(path, None, || true)?;
            if !spread(&mut lyrics.lines, &levels, djsugar_engine::vocals::RATE) {
                return Err("No vocals were heard to time the lyrics by".into());
            }
            // Shown by line, not kept: timed again by word once the aligner's model is on hand.
            if !djsugar_engine::aligner::ctc_ready() {
                return Ok(lyrics);
            }
        }
    }
    crate::log::note(&format!("lyrics timed by {} in {:.0} s", by(&words), began.elapsed().as_secs_f64()));
    keep_timed(&path.with_extension("lrc"), &lrc::to_lrc(&lyrics.lines));
    Ok(lyrics)
}

#[cfg(test)]
mod tests {
    #[test]
    fn instagram_is_not_asked_once_it_has_suspended_the_account() {
        assert!(super::instagram_worth_asking(true, false, 200.0));
        assert!(!super::instagram_worth_asking(true, true, 200.0), "a suspended account refuses every song");
        assert!(!super::instagram_worth_asking(false, false, 200.0));
        assert!(!super::instagram_worth_asking(true, false, 0.0));
    }

    #[test]
    fn untimed_words_that_read_more_like_a_song_take_over_credits_kept_before() {
        let crew = "Production Company - Filmorium Pictures\nDirector - Zio Kol\n1 A.D. - Luka Kobidze\n\
                    Line Producer - Vazha Chikhradze\nFocus Puller - Giorgi Pataridze";
        let song = "nana nana my love\nwhere did you go\n".repeat(4);
        assert!(super::better(&song, Some(crew)), "the song's words replace the credits");
        assert!(!super::better(crew, Some(&song)), "credits never replace a song");
        assert!(!super::better(&song, Some("[00:01.00]timed")), "timed words kept stay");
    }

    use super::*;

    #[test]
    fn a_nudged_file_is_the_djs_and_stays_timed_by_word() {
        let dir = std::env::temp_dir().join(format!("djsugar-nudge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("song.m4a");
        let lrc = song.with_extension("lrc");
        std::fs::write(&lrc, format!("{CHECKED}\n[00:10.00]<00:10.00>one <00:11.00>two<00:12.00>\n")).unwrap();
        nudge(&song, 0.5);
        let kept = std::fs::read_to_string(&lrc).unwrap();
        assert!(marked(&kept, EDITED) && kept.contains("[00:10.50]<00:10.50>one <00:11.50>two<00:12.50>"), "{kept}");
        keep_timed(&lrc, "[00:01.00]other");
        assert!(std::fs::read_to_string(&lrc).unwrap().contains("one"), "the aligner leaves the DJ's file alone");
        assert!(!unchecked(&song));
        retime(&song);
        assert!(unchecked(&song), "retimed, it is heard again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn credits_kept_timed_are_dropped_and_asked_for_again() {
        let dir = std::env::temp_dir().join(format!("djsugar-nana-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("j4JBXFaRDas.m4a");
        let lrc = song.with_extension("lrc");
        let crew = "[re:DJ Sugar asked the video v2]\n[00:05.00]კომპანია - Filmorium Pictures\n\
                    [00:09.00]ლაინ-პროდიუსერი - ვაჟა ჩიხრაძე\n[00:13.00]გრიმი - ქრისტინა პეტროსიანი\n\
                    [00:17.00]მსახიობები - მარიამ ერაძე; ნუკრი არჩვაძე";
        std::fs::write(&lrc, crew).unwrap();
        let shown = find(&song, "Mgzavrebi", "Nana", 190.0, false);
        assert!(shown.lines.is_empty(), "credits are not shown as lyrics");
        assert!(!lrc.exists(), "credits are not kept, so the song is asked for again");
        let real = "[00:05.00]nana nana my love\n[00:09.00]where did you go\n[00:13.00]the night is long";
        std::fs::write(&lrc, real).unwrap();
        assert_eq!(find(&song, "Mgzavrebi", "Nana", 190.0, false).lines.len(), 3, "a song kept stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_uploads_named_for_the_song_count_as_it() {
        // The "Mgzavrebi Nana" search, as YouTube answered it: the band's other songs of the same length or a name
        // holding "nana" gave the TIDAL file another song's words ("Tu Gamomicvdi Xels", heard at 5%).
        assert!(names_song("MGZAVREBI - Nana (Official Music Video)", "Nana"));
        assert!(
            !names_song("MGZAVREBI — Tu Gamomicvdi Xels (official music video)", "Nana"),
            "same length, other song"
        );
        assert!(!names_song("Mgzavrebi - Iavnana", "Nana"), "a word holding the title is another word");
        assert!(!near_upload("Mgzavrebi - Iavnana", 205, "Nana", 191));
        assert!(names_song("მგზავრები - ნანა", "ნანა"), "Georgian names as written");
        assert!(names_song("IV დასი – Old School", "Old School (feat. X)"));
    }

    #[test]
    fn captions_by_ear_take_over_georgian_words_the_aligner_drops() {
        let dir = std::env::temp_dir().join(format!("djsugar-ear-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("tidal581893600.flac");
        assert!(fall_back(&song).is_none(), "nothing kept, nothing shown");
        // The words written under the video are tried first, then the captions made by ear.
        let comment = "ბევრი რამ წარსულს ჩაბარდა\nრამდენი კიდევ წინ არის\nჩვენ ყველა ვეძებთ სიყვარულს";
        std::fs::write(song.with_extension(ALT), comment).unwrap();
        let ear = format!(
            "{}\n[00:37.80]ბევრი რამ წარსულ ჩავარდა\n[00:40.20]რამდენი კიდევ წინ არის ჩვენ\n\
             [00:42.80]ყველა ვეძებთ სიყვარულს ასეა ადამიანი",
            lrc::AUTO
        );
        std::fs::write(song.with_extension(EAR), &ear).unwrap();
        let Some(Next::Words(words)) = fall_back(&song) else { panic!("the comment's words come first") };
        assert!(words.untimed() && words.lines[2].text.starts_with("ჩვენ"), "to be timed by the aligner");
        assert!(!song.with_extension(ALT).exists(), "tried once");
        let Some(Next::ByEar(got)) = fall_back(&song) else { panic!("then the captions stand in") };
        assert_eq!(got.lines.len(), 3);
        assert_eq!(got.lines[0].start, Some(37.8));
        assert!(got.lines[1].text.starts_with("რამდენი"));
        let kept = std::fs::read_to_string(song.with_extension("lrc")).unwrap();
        assert!(lrc::is_auto(&kept), "kept as a program's, so a person's words found later replace them");
        assert!(!song.with_extension(EAR).exists() && fall_back(&song).is_none(), "used once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tidal_file_of_a_song_lined_up_from_youtube_is_asked_as_that_video() {
        // The phone played TIDAL's FLAC of "Nana" though the line came from YouTube's j4JBXFaRDas: the note
        // that led to the file names the video, whose comments and captions hold the words.
        let dir = std::env::temp_dir().join(format!("djsugar-asked-as-{}", std::process::id())).join("youtube_cache");
        std::fs::create_dir_all(&dir).unwrap();
        let flac = dir.join("tidal581893600.flac");
        assert_eq!(video_of(&flac), None, "no note, no video");
        std::fs::write(dir.join("youtube-j4JBXFaRDas.elsewhere2.txt"), flac.to_string_lossy().as_bytes()).unwrap();
        std::fs::write(
            dir.join("youtube-9876543.elsewhere2.txt"),
            dir.join("tidal1.flac").to_string_lossy().as_bytes(),
        )
        .unwrap();
        std::fs::write(dir.join("spotify-abc.elsewhere2.txt"), dir.join("tidal2.flac").to_string_lossy().as_bytes())
            .unwrap();
        assert_eq!(video_of(&flac).as_deref(), Some("j4JBXFaRDas"));
        assert_eq!(video_of(&dir.join("tidal1.flac")), None, "TIDAL's own track lined up as YouTube's is no video");
        assert_eq!(video_of(&dir.join("tidal2.flac")), None, "a Spotify track's match is not a video it was asked as");
        assert_eq!(video_of(&dir.join("j4JBXFaRDas.webm")).as_deref(), Some("j4JBXFaRDas"), "its own name first");
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn plain_sites_are_asked_few_at_once_and_a_slow_one_is_waited_for_fairly() {
        let tone = PAGES.iter().position(|p| p.0 == "tone").unwrap();
        let genius = PAGES.iter().position(|p| p.0 == "genius").unwrap();
        // Tone takes two pages, about 2 s: when a site after it answers first, it gets that and more, not 1.5 s.
        assert!(pace(tone, 1) > std::time::Duration::from_millis(2500) && pace(tone, 2) <= WAIT);
        assert!(pace(genius, 1) >= LATE);
        assert!(AT_ONCE <= 4 && PAGES.len().div_ceil(AT_ONCE) == 4);
        assert_eq!(FAILED.lock().unwrap().len(), PAGES.len());
    }

    #[test]
    fn a_service_that_cannot_be_reached_is_left_out_for_a_while_then_asked_again() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        fn dead(_: &str, _: &str, _: f64) -> sugar_net::Result<Option<String>> {
            ASKED.fetch_add(1, Relaxed);
            Err(sugar_net::Error::Network("timeout: connect".into()))
        }
        fn live(_: &str, _: &str, _: f64) -> sugar_net::Result<Option<String>> {
            Ok(Some("[00:01.00] la".into()))
        }
        let from: [(&'static str, Finder); 2] = [("dead-test", dead), ("live-test", live)];
        let names = [("A".to_string(), "T".to_string())];
        assert_eq!(ask(&from, &names, 100.0).len(), 1);
        assert_eq!(ASKED.load(Relaxed), 1);
        let got = ask(&from, &names, 100.0);
        assert_eq!((got.len(), got[0].1, ASKED.load(Relaxed)), (1, "live-test", 1));
        for d in DOWN.lock().unwrap().iter_mut().filter(|d| d.0 == "dead-test") {
            d.1 = std::time::Instant::now() - std::time::Duration::from_secs(1);
        }
        ask(&from, &names, 100.0);
        assert_eq!(ASKED.load(Relaxed), 2);
    }

    #[test]
    fn words_under_an_upload_of_another_length_are_read_when_it_names_the_song() {
        // The label's upload of "Nana" is 3:10; the band's video, with the words in its comments, runs longer.
        assert!(near_upload("MGZAVREBI - Nana (Official Video)", 236, "Nana", 190));
        assert!(!near_upload("MGZAVREBI - Nana live in Tbilisi 2019", 400, "Nana", 190), "too far off");
        assert!(!near_upload("MGZAVREBI - Gogona", 195, "Nana", 190), "another song of theirs");
        assert!(near_upload("IV დასი – Old School", 200, "Old School (feat. X)", 180), "the title's extras dropped");
        // One line from a site gives way to the song written out under a video.
        let one = "ნანა ნანა";
        let many = (1..=14).map(|i| format!("სტრიქონი {i}")).collect::<Vec<_>>().join("\n");
        assert!(more_of_a_song(&many, one) && !more_of_a_song(one, &many));
    }

    #[test]
    fn a_service_rests_longer_each_fault_in_a_row_and_by_its_kind() {
        let m = |f, n| rest_for(f, n).as_secs() / 60;
        assert_eq!((m(Fault::Silent, 1), m(Fault::Silent, 2), m(Fault::Silent, 3)), (2, 4, 8));
        assert_eq!((m(Fault::Busy, 1), m(Fault::Barred, 1)), (5, 30));
        assert_eq!(m(Fault::Barred, 9), 240, "never past four hours");
        assert_eq!(m(Fault::Silent, 40), 240);
        assert_eq!(Fault::of(&sugar_net::Error::Status(429)), Some(Fault::Busy));
        assert_eq!(Fault::of(&sugar_net::Error::Status(403)), Some(Fault::Barred));
        assert_eq!(Fault::of(&sugar_net::Error::Network("timeout: connect".into())), Some(Fault::Silent));
        assert_eq!(Fault::of(&sugar_net::Error::Status(404)), None);
        let e = sugar_net::Error::Status(429);
        went_down("busy-test", Fault::Busy, &e);
        assert!(down("busy-test"));
        // A fault from a job begun before it was left out changes nothing.
        went_down("busy-test", Fault::Busy, &e);
        let strikes = |w: &str| DOWN.lock().unwrap().iter().find(|d| d.0 == w).map(|d| d.2);
        assert_eq!(strikes("busy-test"), Some(1));
        for d in DOWN.lock().unwrap().iter_mut().filter(|d| d.0 == "busy-test") {
            d.1 = std::time::Instant::now() - std::time::Duration::from_secs(1);
        }
        assert!(!down("busy-test"), "asked again once its rest is over");
        went_down("busy-test", Fault::Busy, &e);
        assert_eq!(strikes("busy-test"), Some(2), "failing again right after rests it twice as long");
        came_back("busy-test");
        assert_eq!(strikes("busy-test"), None, "an answer forgets its faults");
    }

    #[test]
    fn a_file_called_off_is_not_listened_to_again() {
        let path = std::path::Path::new("/nowhere/called-off.m4a");
        want(0, path);
        call_off(path);
        let said: Said = std::sync::Arc::new(|_| panic!("listened"));
        assert!(by_ear(path, Lyrics::default(), said).is_none());
    }

    /// Run with `DJSUGAR_TRACK` naming a sung track that has untimed words in the `.lrc` beside it.
    #[test]
    #[ignore = "network, a model download and a track of one's own"]
    fn times_a_real_track() {
        let Some(path) = std::env::var_os("DJSUGAR_TRACK").map(std::path::PathBuf::from) else { return };
        crate::models::install();
        let l = find(&path, "", "", 0.0, false);
        assert!(l.untimed());
        let l = time(
            &path,
            l,
            std::sync::Arc::new(|news| {
                let News::Now(now) = news;
                println!("{now}")
            }),
        )
        .unwrap();
        let at: Vec<f64> = l.lines.iter().map(|l| l.start.unwrap()).collect();
        assert!(at.is_sorted() && at[0] < at[at.len() - 1], "{at:?}");
        println!("{}", lrc::to_lrc(&l.lines));
    }
    #[test]
    fn video_names_become_song_names() {
        let greek = names("Katerina Lioliou", "Κατερίνα Λιόλιου - Λογαριασμός - Official Music Video");
        assert_eq!(greek[0], ("Κατερίνα Λιόλιου".to_string(), "Λογαριασμός".to_string()));
        let n = names("DuaLipaVEVO", "Dua Lipa - Levitating (Official Video) [4K]");
        assert_eq!(n[0], ("Dua Lipa".to_string(), "Levitating".to_string()));
        assert!(n.contains(&(String::new(), "Dua Lipa - Levitating".to_string())));
        let n = names("Daft Punk - Topic", "One More Time (Club Mix) ft. Romanthony");
        assert_eq!(n[0], ("Daft Punk".to_string(), "One More Time (Club Mix)".to_string()));
        let n = names("Justice & Grand Theft Auto VI", "Speedboat Sunset [From GTAVI: Original Score]");
        assert_eq!(n[0], ("Justice & Grand Theft Auto VI".into(), "Speedboat Sunset".into()));
        assert_eq!(n[1], ("Justice".into(), "Speedboat Sunset".into()));
        let n = names("A", "Song");
        assert_eq!(n, [("A".to_string(), "Song".to_string()), (String::new(), "Song".to_string())]);
    }

    #[test]
    #[ignore = "network"]
    fn finds_timed_words_for_a_video_name() {
        let l = fetch(None, "DuaLipaVEVO", "Dua Lipa - Levitating (Official Video)", 203.0, None).text.unwrap();
        assert!(l.contains("[0"), "{l}");
    }

    #[test]
    fn what_a_video_says_of_itself_is_no_part_of_the_song() {
        assert_eq!(bare("Levitating Official Music Video"), "Levitating");
        assert_eq!(bare("Levitating +lyrics"), "Levitating");
        assert_eq!(bare("Levitating (Official Video) [HD] Lyrics"), "Levitating");
        assert_eq!(bare("01 - Bakélite"), "Bakélite");
        assert_eq!(bare("3. Song"), "Song");
        assert_eq!(bare("7 Rings"), "7 Rings");
        assert_eq!(bare("1999"), "1999");
        assert_eq!(
            names("", "Dua Lipa - Levitating (Official Video) [HD]")[0],
            ("Dua Lipa".into(), "Levitating".into())
        );
        let artist = |p: &str| folder_artist(std::path::Path::new(p));
        assert_eq!(artist("/sdcard/Music/3 Francs 6 sous/01 - Bakélite.mp3").as_deref(), Some("3 Francs 6 sous"));
        assert_eq!(artist("/sdcard/Music/01 - Bakélite.mp3"), None);
        assert_eq!(artist("/sdcard/Download/x.mp3"), None);
        assert_eq!(bare("Το Γράμμα Official Video HD"), "Το Γράμμα");
        assert_eq!(bare("Λογαριασμός στίχοι"), "Λογαριασμός");
        assert_eq!(bare("Something New"), "Something New");
        assert_eq!(bare("Music Video"), "Music Video");
        assert_eq!(bare("Lyrics"), "Lyrics");
        let n = names("Mazonakis Official", "Γιώργος Μαζωνάκης - Οινόπνευμα Φτηνό - Official Music Video");
        assert!(n.contains(&("giorgos mazonakis".to_string(), "oinopnevma ftino".to_string())), "{n:?}");
        assert_eq!(latin("Που είσαι αύριο"), "pou eisai avrio");
        assert_eq!(latin("Земфира"), "zemfira");
        assert!(n.last().unwrap().0.is_empty());
    }

    #[test]
    fn names_in_another_script_are_also_asked_in_latin_letters() {
        let names = names("Земфира", "Hello");
        assert!(names.contains(&("zemfira".into(), "hello".into())), "{names:?}");
        assert_eq!(super::names("Zemfira", "Hello").len(), 2, "a Latin name is never asked twice");
    }

    #[test]
    fn lyrics_in_cyrillic_are_the_same_song_as_spelled_in_latin() {
        let native = "Я искала тебя годами долгими искала тебя дворами тёмными в журналах в кино среди \
                      друзей и в день когда нашла с ума сошла";
        let spelled = sugar_net::latin::latin(native);
        assert!(alike(native, &spelled) >= SAME, "{spelled}");
    }

    #[test]
    fn lyrics_of_one_song_are_told_from_another() {
        let one = "[00:01.00]<00:01.00>Θέλω <00:01.40>να σε δω ξανά\n[00:05.00]μέσα στη βροχή περπατώ μόνος\nκαι ψάχνω τα μάτια σου";
        let same = "thelo na se do xana\nmesa sti vrochi perpato monos\nkai psachno ta matia sou paντού";
        let other = "You said the rain would never fall on summer nights like these\nand walking home alone again";
        assert!(alike(one, same) >= SAME, "{}", alike(one, same));
        assert!(alike(one, other) < SAME);
        assert!(alike("la la", "la la") < SAME);
        assert!(!spoken("Το Γράμμα", "[00:24.600]欠二两笔墨债\n[00:27.390]闲听梅雨窗外"));
        assert!(spoken("Το Γράμμα", "[00:19.23] Ήρθες εχθές μετά από χρόνια"));
        assert!(spoken("Lemon", "[00:01.00]夢ならばどれほどよかったでしょう"));
        // Georgian is a writing of its own: a Georgian title takes no Greek words, and its own.
        assert!(!spoken("შორს სადღაც შორს", "Θα πέσεις μόνος τώρα"));
        assert!(spoken("შორს სადღაც შორს", "მა, რატო ხარ ესეთი?"));
    }

    #[test]
    fn a_stream_is_kept_by_what_its_name_says() {
        let song = Some(("Giorgos Mazonakis".to_string(), "Inopnevma Ftino".to_string()));
        let k = known("Mazonakis", "Γιώργος Μαζωνάκης - Οινόπνευμα Φτηνό - Official Music Video", song.clone());
        assert_eq!(k, ("Γιώργος Μαζωνάκης".to_string(), "Οινόπνευμα Φτηνό".to_string()));
        assert_eq!(known("LightVEVO", "Baba Yaga", Some(("Light".into(), "Baba Yaga".into()))).0, "Light");
        assert_eq!(
            known("LightVEVO", "Baba Yaga (Official Video)", None),
            ("Light".to_string(), "Baba Yaga".to_string())
        );
    }

    #[test]
    fn downloaded_videos_are_known_by_their_names() {
        assert_eq!(video(std::path::Path::new("/c/TUVcZfQe-Kw.m4a")), Some("TUVcZfQe-Kw"));
        assert_eq!(video(std::path::Path::new("/c/fJ9rUzIMcZQ.webm")), Some("fJ9rUzIMcZQ"));
        assert_eq!(video(std::path::Path::new("/music/Some song.m4a")), None);
        assert_eq!(video(std::path::Path::new("/music/elevenchars.mp3")), None);
    }

    #[test]
    #[ignore = "network"]
    fn a_video_with_an_odd_name_is_found_by_what_it_is() {
        let found = fetch(Some("TUVcZfQe-Kw"), "", "dl lev mv", 231.0, None);
        assert_eq!(found.song, Some(("Dua Lipa".to_string(), "Levitating".to_string())));
        let l = found.text.unwrap();
        assert!(l.contains("[0"), "{l}");
    }

    #[test]
    fn untimed_lines_follow_the_singing() {
        let mut l = Lyrics::parse("one\ntwo\nsix");
        assert!(l.untimed());
        // Sung from 2 s to 5 s and from 10 s to 13 s, at one level a second.
        let levels: Vec<u8> =
            (0..20).map(|i| if (2..5).contains(&i) || (10..13).contains(&i) { 255 } else { 0 }).collect();
        assert!(spread(&mut l.lines, &levels, 1.0));
        let at: Vec<f64> = l.lines.iter().map(|l| l.start.unwrap()).collect();
        assert_eq!(at, [2.0, 4.0, 11.0]);
        assert!(!l.untimed());
        assert!(!spread(&mut l.lines, &[0; 20], 1.0));
    }

    #[test]
    fn parses_repeats_offset_and_finds_line() {
        let l = Lyrics::parse("[ar:Someone]\n[offset:500]\n[00:01.50][00:10.00]Chorus\n[00:05.25]Verse");
        assert_eq!(l.lines.len(), 3);
        assert_eq!(l.lines[0].text, "Chorus");
        assert!((l.lines[0].start.unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(l.current(0.5), None);
        assert_eq!(l.current(5.0), Some(1));
        assert_eq!(l.current(60.0), Some(2));
    }

    #[test]
    fn a_sigma_ending_a_greek_word_takes_its_final_form() {
        let mended = |t: &str| {
            let mut t = t.to_owned();
            let _ = final_sigmas(&mut t);
            t
        };
        assert_eq!(mended("σαν τουσ φίλουσ μασ"), "σαν τους φίλους μας");
        assert_eq!(mended("είσαι εσύ, ο κόσμοσ!"), "είσαι εσύ, ο κόσμος!");
        assert_eq!(mended("πωσ? ναι... ποιοσ"), "πως? ναι... ποιος");
        assert_eq!(mended("σ' αγαπώ σ ΣΑΣ"), "σ' αγαπώ σ ΣΑΣ");
        assert_eq!(mended("ο λόγοσ-μασ (τέλοσ) ok σας"), "ο λόγος-μας (τέλος) ok σας");
        let by_syllable = Lyrics::parse("[00:10.00]<00:10.00>Κόσ<00:10.40>μοσ <00:11.00>μασ<00:11.50>");
        let pieces: Vec<&str> = by_syllable.lines[0].words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(pieces.concat(), "Κόσμος μας", "a sigma ending a syllable but not its word stays");
        let l = Lyrics::parse("[00:10.00]<00:10.00>Είσαι <00:10.40>ο κόσμοσ<00:11.50>");
        assert_eq!(l.lines[0].text, "Είσαι ο κόσμος");
        assert_eq!(l.lines[0].words.last().unwrap().text.trim(), "ο κόσμος");
    }

    #[test]
    fn word_fill() {
        let l = Lyrics::parse("[00:10.00]<00:10.00>Hold <00:10.40>the <00:10.70>line<00:11.50>");
        let f = l.fill(0, 10.5);
        assert_eq!((f.sung.as_str(), f.word.as_str()), ("Hold ", "the"));
    }
}
