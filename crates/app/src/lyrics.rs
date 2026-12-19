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
    let tail = words.iter().rev().take_while(|w| SAID.contains(&w.to_lowercase().as_str())).count();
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
    crate::library::fold(&bare).split_whitespace().filter(|w| w.chars().count() > 2).map(str::to_owned).collect()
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
    let mut seen = [0usize; 5];
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        seen[match c as u32 {
            0x370..=0x3ff | 0x1f00..=0x1fff => 1,
            0x400..=0x52f => 2,
            0x3040..=0x30ff | 0x3400..=0x9fff => 3,
            0xac00..=0xd7af => 4,
            _ => 0,
        }] += 1;
    }
    (0..5).max_by_key(|&i| (seen[i], 5 - i)).unwrap_or(0) as u8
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
const REFUSED: &str = "lrc.not";

/// An artist without what a channel adds to the name.
fn act(artist: &str) -> String {
    let mut a = artist.trim();
    for tail in [" - Topic", "VEVO", "Vevo", " Official", " Music", " TV"] {
        a = a.strip_suffix(tail).unwrap_or(a).trim();
    }
    a.to_string()
}

/// A Greek name as it is written in Latin letters.
fn latin(name: &str) -> String {
    let mut low = name.to_lowercase();
    for (greek, latin) in [("ου", "ou"), ("ού", "ou"), ("ευ", "ev"), ("εύ", "ev"), ("αυ", "av"), ("αύ", "av")]
    {
        low = low.replace(greek, latin);
    }
    crate::library::fold(&low)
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
    // Greek names are kept in Latin letters by some.
    let latin = (latin(&out[0].0), latin(&out[0].1));
    if latin.1.is_ascii() && !out[0].1.is_ascii() {
        out.push(latin);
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

/// The YouTube video a downloaded file is of, from its name.
pub fn video(path: &std::path::Path) -> Option<&str> {
    sugar_net::youtube::kept_id(path)
}

/// The sites with plain words only, in the order they are trusted.
const PAGES: [(&str, Page); 10] = [
    ("genius", sugar_net::genius::find),
    ("lyrics.ovh", sugar_net::lyricsovh::find),
    ("azlyrics", sugar_net::pages::azlyrics),
    ("lyricsweb", sugar_net::pages::lyricsweb),
    ("tone", sugar_net::pages::tone),
    ("lyricstranslate", sugar_net::pages::lyricstranslate),
    ("stixoi.info", sugar_net::pages::stixoi),
    ("greeklyrics", sugar_net::pages::greeklyrics),
    ("hiphoplyrics", sugar_net::pages::hiphoplyrics),
    ("j-lyric", sugar_net::pages::jlyric),
];

/// Each of [`PAGES`] asked by `names` (the likeliest two), all at once: what each had, in their order. One log
/// line says how each answered.
fn plain_pages(names: &[(String, String)]) -> Vec<(&'static str, Option<String>)> {
    let began = std::time::Instant::now();
    let jobs: Vec<Job<Result<String, String>>> = PAGES
        .iter()
        .map(|&(_, find)| {
            let names = names.to_vec();
            Box::new(move || {
                let mut why = None;
                for (a, t) in &names {
                    match find(a, t) {
                        Ok(Some(text)) => return Some(Ok(text)),
                        Ok(None) => {}
                        Err(e) => why = Some(e.to_string()),
                    }
                }
                why.map(Err)
            }) as Job<Result<String, String>>
        })
        .collect();
    let got = at_once(jobs);
    let said: Vec<String> = PAGES
        .iter()
        .zip(&got)
        .map(|((who, _), g)| match g {
            Some(Ok(_)) => format!("{who} plain"),
            Some(Err(why)) => format!("{who} refused ({why})"),
            None => format!("{who} none"),
        })
        .collect();
    crate::log::note(&format!(
        "lyrics pages: asked {} sites in {} ms: {}",
        PAGES.len(),
        began.elapsed().as_millis(),
        said.join(", ")
    ));
    PAGES.iter().map(|p| p.0).zip(got.into_iter().map(|g| g.and_then(Result::ok))).collect()
}

/// What was found online for a track.
#[derive(Default)]
struct Found {
    text: Option<String>,
    /// Found by a title alone, and borne out by nothing else.
    unsure: bool,
    /// What YouTube Music calls the song a video is of.
    song: Option<(String, String)>,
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

/// Services that timed out or could not be reached, and when: each round of asking would wait on them for nothing.
static DOWN: std::sync::Mutex<Vec<(&'static str, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
/// How long a service that did not answer is left out.
const DOWN_FOR: std::time::Duration = std::time::Duration::from_secs(10 * 60);

fn down(who: &str) -> bool {
    let mut down = DOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    down.retain(|(w, at)| {
        let back = at.elapsed() >= DOWN_FOR;
        if back {
            crate::log::note(&format!("lyrics: asking {w} again, {} minutes on", DOWN_FOR.as_secs() / 60));
        }
        !back
    });
    down.iter().any(|(w, _)| *w == who)
}

/// Leaves `who` out of the asking for [`DOWN_FOR`]; said once, not at every lookup it is left out of.
fn went_down(who: &'static str, why: &sugar_net::Error) {
    let mut down = DOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if down.iter().any(|(w, _)| *w == who) {
        return;
    }
    down.push((who, std::time::Instant::now()));
    crate::log::note(&format!("lyrics: {who} is left out for {} minutes after {why}", DOWN_FOR.as_secs() / 60));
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
                Ok(got) => Some((n, who, got?)),
                Err(e) => {
                    // Too many asks: the service said so once already, and is left alone for a while.
                    let busy = matches!(e, sugar_net::Error::Status(429));
                    if !busy && !settled.load(std::sync::atomic::Ordering::Relaxed) {
                        crate::log::note(&format!("lyrics {who} \"{a}\" \"{t}\": {e}"));
                    }
                    if matches!(e, sugar_net::Error::Unreachable) || e.to_string().contains("timeout") {
                        went_down(who, &e);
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

/// What is written under a video and in its captions, and under and in the other uploads of the song: timed
/// lines where anybody has them, else the plain words under the video itself.
fn youtube() -> &'static sugar_net::youtube::YouTube {
    static YOUTUBE: std::sync::OnceLock<sugar_net::youtube::YouTube> = std::sync::OnceLock::new();
    YOUTUBE.get_or_init(|| sugar_net::youtube::YouTube::new("US", ""))
}

fn written(video: Option<&str>, name: Option<&(String, String)>, seconds: f64) -> Option<String> {
    let mut videos: Vec<String> = video.iter().map(|v| v.to_string()).collect();
    let long = seconds.round() as u32;
    if let Some((a, t)) = name.filter(|_| long > 0)
        && let Ok(page) = youtube().search(&format!("{a} {t}"), None)
    {
        // Another upload of the same length is the same recording, and what is timed for it fits this one.
        let same = page.hits.into_iter().filter(|h| h.seconds.abs_diff(long) <= SAME_LENGTH);
        let others: Vec<String> = same.map(|h| h.id).filter(|id| !videos.contains(id)).take(UPLOADS).collect();
        videos.extend(others);
    }
    let mut jobs: Vec<Job<String>> = Vec::new();
    for v in &videos {
        let (under, shown) = (v.clone(), v.clone());
        jobs.push(Box::new(move || sugar_net::said::find(&under).ok().flatten()));
        jobs.push(Box::new(move || youtube().captions(&shown).ok().flatten()));
    }
    let got = at_once(jobs);
    let timed = got.iter().flatten().find(|text| text.starts_with('['));
    // Plain words under another upload may be of another version; only the video's own are taken.
    timed.or(got.first().and_then(Option::as_ref).filter(|_| video.is_some())).cloned()
}

/// Lyrics found online, those timed word by word wanted most, then timed lines. A downloaded video goes by its
/// YouTube Music name first, and its words there are what the others' are held against; those like `refused`
/// are passed over. Plain words are the last resort.
fn fetch(video: Option<&str>, artist: &str, title: &str, seconds: f64, refused: Option<&str>) -> Found {
    let began = std::time::Instant::now();
    let mut names = names(artist, title);
    let song = video.and_then(|v| sugar_net::ytmusic::song_of(v).ok()).unwrap_or_default();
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
    let mut plain: Option<String> = sure.clone();
    // Everything any service has said, for telling whether two of them agree.
    let mut seen: Vec<String> = Vec::new();
    let mut asked = 0;
    let all: [(&str, Finder); 6] = [
        ("lrclib", sugar_net::lrclib::find),
        ("netease", sugar_net::netease::find),
        ("kugou", sugar_net::kugou::find),
        ("qq", sugar_net::qq::find),
        ("lrc.red", sugar_net::lrcred::find),
        ("deezer", sugar_net::deezer::find),
    ];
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
    let own = video.map(str::to_owned).map(|v| started(move || youtube().captions(&v).ok().flatten()));
    if let Some(text) =
        own.and_then(|own| taken(own, std::time::Instant::now() + WAIT)).flatten().filter(|t| fits("YouTube", t))
    {
        crate::log::note(&format!("lyrics from the video's own captions in {} ms", began.elapsed().as_millis()));
        found.text = Some(format!("{CAPTIONS}\n{CHECKED}\n{text}"));
        return found;
    }
    let first = names.first().cloned();
    let spotify = first.clone().map(|(a, t)| started(move || crate::spotify::words(&a, &t, seconds)));
    let under = {
        let (video, name) = (video.map(str::to_owned), first.clone().filter(|n| !n.0.is_empty()));
        started(move || written(video.as_deref(), name.as_ref(), seconds))
    };
    let pages = (sure.is_none()).then(|| {
        let two: Vec<_> = names.iter().take(2).cloned().collect();
        started(move || plain_pages(&two))
    });
    // Each source gives up on its own after [`WAIT`]; a search first can take as long again.
    let until = std::time::Instant::now() + WAIT * 2;
    for (round, answers) in asking.into_iter().flatten() {
        let round = &round[..];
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
            return found;
        }
        plain = plain.or_else(|| got.iter().find(|g| !doubted(g)).map(|g| g.2.clone()));
        seen.extend(got.into_iter().map(|g| g.2));
    }
    if let (Some((a, t)), Some(spotify)) = (names.first(), spotify) {
        let got = taken(spotify, until).flatten().filter(|text| fits("spotify", text));
        if timed(got.as_deref()) {
            crate::log::note(&format!("lyrics timed from spotify as \"{a}\" \"{t}\""));
            found.text = got;
            return found;
        }
        plain = plain.or(got);
    }
    let under = taken(under, until).flatten().filter(|text| fits("YouTube", text));
    if timed(under.as_deref()) {
        crate::log::note("lyrics timed from what is written under an upload of the song, or in its captions");
        found.text = under;
        return found;
    }
    if plain.is_none() {
        let got = pages.and_then(|p| taken(p, until)).unwrap_or_default();
        let had = got.into_iter().find_map(|(who, text)| Some((who, text.filter(|t| spoken(title, t))?)));
        if let Some((who, text)) = had {
            crate::log::note(&format!("lyrics: plain words from {who}"));
            plain = Some(text);
        }
        plain = plain.or(under);
    }
    let what = if plain.is_some() { "plain words only" } else { "nothing" };
    let took = began.elapsed().as_millis();
    crate::log::note(&format!("lyrics for \"{artist}\" \"{title}\": {what} after {asked} asks, {took} ms"));
    found.text = plain;
    found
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

/// [`find`], and with it what YouTube Music calls the song, where it was asked.
pub fn find_named(
    path: &std::path::Path,
    artist: &str,
    title: &str,
    seconds: f64,
    online: bool,
) -> (Lyrics, Option<(String, String)>) {
    let lrc = path.with_extension("lrc");
    let kept = std::fs::read_to_string(&lrc).ok();
    // Words this app wrote down by ear give way to a person's, once those are found with times.
    let ours = kept.as_deref().is_some_and(lrc::is_auto);
    if !online || (timed(kept.as_deref()) && !ours) {
        // Kept from a site, which may spell the song wrong: the video's own captions, written by a person, take
        // over once found. Asked once a video: the mark says it was.
        if let (true, Some(v), Some(text)) = (online, video(path), &kept)
            && !text.lines().take(20).any(|l| l.trim() == CAPTIONS)
        {
            // Only a clear answer is kept: turned away now, they are asked for again next time.
            let own = match youtube().captions(v) {
                Ok(own) => own.filter(|t| spoken(title, t)),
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
    let found = fetch(video(path), artist, title, seconds, refused.as_deref());
    if let Some(text) = &found.text
        && (kept.is_none() || text.contains('['))
    {
        let mark = if found.unsure { format!("{UNSURE}\n") } else { String::new() };
        let _ = std::fs::write(&lrc, format!("{mark}{text}"));
        return (Lyrics::parse(text), found.song);
    }
    (kept.map(|t| Lyrics::parse(&t)).unwrap_or_default(), found.song)
}

/// The vocal level, of 255, from which a moment counts as sung.
const SUNG: u8 = 128;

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
    /// The lyrics timed so far, shown while the rest are listened for.
    Timed(Lyrics),
}

fn report(said: Said) -> djsugar_engine::word_timing::Report {
    use djsugar_engine::word_timing::Stage;
    std::sync::Arc::new(move |stage| {
        said(match stage {
            Stage::Downloading => News::Now("Getting ready to listen".to_owned()),
            Stage::Listening(part) => News::Now(format!("Listening {part}%")),
            Stage::Timed(lines) => News::Timed(Lyrics::of(lines)),
        });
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

/// Gives a file's lyrics what they lack by listening to it, one track at a time: times for words that have none,
/// or times set right. None when the track has left its deck meanwhile, has no lyrics to time, or nothing sung was
/// made out. Words are never written down by ear: that took a second, larger model and minutes of every core.
pub fn by_ear(path: &std::path::Path, lyrics: Lyrics, said: Said, again: impl Fn() -> Lyrics) -> Option<Lyrics> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    if called_off(path) || !WANTED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(_, p)| p == path) {
        return None;
    }
    *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.to_owned());
    let heard = if lyrics.lines.is_empty() {
        Ok(None)
    } else if lyrics.untimed() {
        time(path, lyrics, said).map(Some)
    } else if unchecked(path) {
        check(path, &lyrics, said.clone()).and_then(|checked| match checked {
            Some(lines) => Ok(lines),
            // Not what is sung: looked for again without them, another site may have the song's own words.
            None => match again() {
                // Nothing else: the shown words, another song's, are taken away.
                found if found.lines.is_empty() => Ok(Some(Lyrics::default())),
                found if found.untimed() => time(path, found, said).map(Some),
                found => check(path, &found, said.clone()).map(Option::flatten),
            },
        })
    } else {
        Ok(None)
    };
    *HEARD.lock().unwrap_or_else(|e| e.into_inner()) = None;
    heard.map_err(|why| crate::log::note(&format!("lyrics not heard: {why}"))).ok().flatten()
}

/// Whether the timed lyrics kept beside the file at `path` have yet to be held against it: those found online
/// or put there by hand. What this app heard itself, it need not check.
pub fn unchecked(path: &std::path::Path) -> bool {
    std::fs::read_to_string(path.with_extension("lrc")).is_ok_and(|kept| {
        timed(Some(&kept)) && !lrc::is_auto(&kept) && !kept.lines().take(20).any(|l| l.trim() == CHECKED)
    })
}

/// Holds a file's timed lyrics against the singing, once: Some of Some, with every word where it is heard,
/// when they were off. The `.lrc` is marked, so the track is not listened to again. None when they were found
/// by a title alone and are not what is sung: they are put aside, never to be taken for this file again.
fn check(path: &std::path::Path, lyrics: &Lyrics, said: Said) -> Result<Option<Option<Lyrics>>, String> {
    use djsugar_engine::word_timing::Checked;
    let began = std::time::Instant::now();
    // Lyrics timed to the song are late in its video by what the video adds; viewers may have marked that.
    let parts = crate::skips::marked(path);
    let on = |at: f64| crate::skips::within(&parts, at);
    let moved: Vec<Line> = lyrics
        .lines
        .iter()
        .map(|l| Line {
            start: l.start.map(on),
            end: l.end.map(on),
            words: l.words.iter().map(|w| lrc::Word { start: on(w.start), text: w.text.clone() }).collect(),
            text: l.text.clone(),
        })
        .collect();
    let moved = (!parts.is_empty()).then_some(&moved[..]);
    let checked = djsugar_engine::word_timing::check_words(path, &lyrics.lines, moved, report(said))?;
    let lrc = path.with_extension("lrc");
    let kept = std::fs::read_to_string(&lrc).unwrap_or_default();
    let what = match &checked {
        Checked::Mended(_) => "the times were off and are set by ear",
        Checked::Wrong => "they are not what is sung, and are put aside",
        Checked::Right => "the times are left as they came",
        Checked::Placed(_) => "the lines are left as they came, their words set by ear",
    };
    crate::log::note(&format!("lyrics checked in {:.0} s: {what}", began.elapsed().as_secs_f64()));
    // Not what is sung: another song's, found by its name. Kept, they would show every time the track plays.
    if checked == Checked::Wrong {
        let _ = std::fs::rename(&lrc, path.with_extension(REFUSED));
        return Ok(None);
    }
    let mended = if let Checked::Mended(lines) | Checked::Placed(lines) = checked { Some(lines) } else { None };
    let kept = match &mended {
        Some(lines) => lrc::to_lrc(lines),
        None => kept.strip_prefix(UNSURE).unwrap_or(&kept).trim_start().to_owned(),
    };
    let _ = std::fs::write(lrc, format!("{CHECKED}\n{kept}"));
    Ok(Some(mended.map(Lyrics::of)))
}

/// Times a file's untimed lyrics and keeps them beside it as an `.lrc`: each word where it is heard sung, or, when
/// the words can't be made out, the lines spread over the sung stretches.
pub fn time(path: &std::path::Path, mut lyrics: Lyrics, said: Said) -> Result<Lyrics, String> {
    let began = std::time::Instant::now();
    match djsugar_engine::word_timing::time_words(path, &lyrics.lines, report(said)) {
        Ok(lines) => lyrics = Lyrics::of(lines),
        Err(why) if called_off(path) => return Err(why),
        Err(why) => {
            crate::log::note(&format!("lyrics not timed by word: {why}"));
            let levels = djsugar_engine::vocals::analyse(path, None, || true)?;
            if !spread(&mut lyrics.lines, &levels, djsugar_engine::vocals::RATE) {
                return Err("No vocals were heard to time the lyrics by".into());
            }
        }
    }
    let words: String = lyrics.lines.iter().map(|l| l.text.as_str()).collect();
    let npu = djsugar_engine::aligner::on_npu() && djsugar_engine::aligner::covers(&words);
    let by = if npu { "Qwen3-ForcedAligner on the NPU" } else { "Whisper" };
    crate::log::note(&format!("lyrics timed by {by} in {:.0} s", began.elapsed().as_secs_f64()));
    let _ = std::fs::write(path.with_extension("lrc"), format!("{CHECKED}\n{}", lrc::to_lrc(&lyrics.lines)));
    Ok(lyrics)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            d.1 = std::time::Instant::now() - DOWN_FOR;
        }
        ask(&from, &names, 100.0);
        assert_eq!(ASKED.load(Relaxed), 2);
    }

    #[test]
    fn a_file_called_off_is_not_listened_to_again() {
        let path = std::path::Path::new("/nowhere/called-off.m4a");
        want(0, path);
        call_off(path);
        let said: Said = std::sync::Arc::new(|_| panic!("listened"));
        assert!(by_ear(path, Lyrics::default(), said, Lyrics::default).is_none());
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
                if let News::Now(now) = news {
                    println!("{now}")
                }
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
        assert_eq!(bare("Το Γράμμα Official Video HD"), "Το Γράμμα");
        assert_eq!(bare("Λογαριασμός στίχοι"), "Λογαριασμός");
        assert_eq!(bare("Something New"), "Something New");
        assert_eq!(bare("Music Video"), "Music Video");
        assert_eq!(bare("Lyrics"), "Lyrics");
        let n = names("Mazonakis Official", "Γιώργος Μαζωνάκης - Οινόπνευμα Φτηνό - Official Music Video");
        assert!(n.contains(&("giorgos mazonakis".to_string(), "oinopnevma ftino".to_string())), "{n:?}");
        assert_eq!(latin("Που είσαι αύριο"), "pou eisai avrio");
        assert!(n.last().unwrap().0.is_empty());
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
