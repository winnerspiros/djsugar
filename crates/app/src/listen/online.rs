//! What the player shows from outside the library: the songs and artists played most right now, what a search
//! finds in every service a page at a time, artists' and albums' own pages, and the artists followed. All of it is asked for on threads of its own and read
//! here as it comes; the pictures come last, each once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use sugar_net::Hit;
use sugar_net::catalog::{self, Album, Artist, ArtistPage, Chart};

use crate::hub::{Search, Service};
use crate::state::Art;

/// How many pictures are fetched at once: the net is shared with the sound playing.
const HANDS: usize = 2;
/// The side of the pictures asked for, in pixels: the catalogue names its sizes in the address.
const SIDE: &str = "250x250";
/// The mark on a picture's address that asks for it large, for a page's head.
pub const LARGE: &str = "#large";
/// The services a search asks, each on its own thread, a page of each at a time.
pub const SOURCES: [Service; 10] = [
    Service::YouTube,
    Service::SoundCloud,
    Service::Deezer,
    Service::AppleMusic,
    Service::Audius,
    Service::Bandcamp,
    Service::Audiomack,
    Service::HearThis,
    Service::Archive,
    Service::Panik,
];
/// How long a search waits for the slowest sources before it stops showing it is looking.
const BUDGET: std::time::Duration = std::time::Duration::from_secs(6);
/// Longer than this is a mix or a talk, not a song.
const LONGEST: u32 = 20 * 60;

#[derive(Debug)]
enum Got {
    Chart(Chart, Vec<Artist>),
    Local((String, Chart, Vec<Hit>)),
    /// Songs picked for one who plays the artists named.
    Picks(Vec<String>, Vec<Hit>),
    Artists(String, Vec<Artist>),
    Albums(String, Vec<Album>),
    /// For the words, a page from one source: which, and the page or nothing when it failed.
    Songs(String, usize, Option<crate::hub::Page>),
    /// More rows of an account's list as they come, by the page's key; whether they are the first of an ask.
    Rows(String, Vec<Hit>, bool),
    /// A page's songs and the rest, by the page's key.
    Page(String, Option<ArtistPage>),
    Picture(String, Option<Art>),
    /// An ask of words searched for before the last: let go unasked, as nobody waits for it.
    Stale,
    /// The lists kept by the last launch, read on a thread at start, and how long that took in ms.
    Kept(Vec<(String, Vec<Hit>)>, u128),
}

/// An artist's page, or an album's: who made it, the songs, what they put out, and those like them.
#[derive(Debug, Default)]
pub struct Page {
    pub who: Artist,
    /// The album it is the page of; none on an artist's.
    pub album: Option<Album>,
    pub top: Vec<Hit>,
    pub albums: Vec<Album>,
    pub near: Vec<Artist>,
    pub loading: bool,
    /// How far down it was scrolled when another was opened over it.
    pub at: f32,
    /// The account a page of one of its lists is of: its songs come from that service.
    pub service: Option<Service>,
    /// Its rows are the account's playlists, each opening its own page.
    pub playlists: bool,
    /// The account's list it shows, by the service's own name for it, to ask for it again.
    pub list: String,
    /// Set while its rows are asked for; cleared when the page is left, to stop the asking.
    pub asking: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Its rows are the last look's, standing until the fresh fetch has come whole: pages coming in are not
    /// shown one by one over them.
    pub held: bool,
    /// What its head draws, made once when first drawn and again when who it is of comes, not every frame.
    pub head: std::cell::OnceCell<std::rc::Rc<Head>>,
}

/// The head of a page: the big picture's address, the name, the line under it, and whether the face is round.
#[derive(Debug, Default)]
pub struct Head {
    pub large: String,
    pub name: String,
    pub under: String,
    pub round: bool,
}

/// Artists' and albums' pages got lately, by page key, and when: one opened again shows at once while it is
/// asked afresh behind, and one got on a finger's touch is not asked again as the finger lifts.
static PAGES: std::sync::Mutex<Vec<(String, ArtistPage, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
/// The pages being asked for now, and the signal each is in.
static ASKING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static ASKED: std::sync::Condvar = std::sync::Condvar::new();
/// Pages kept in memory at most.
const PAGES_KEPT: usize = 32;
/// How long a page got is taken as it is rather than asked again.
const PAGE_FRESH: std::time::Duration = std::time::Duration::from_secs(60);
/// How long an open waits on the same page asked on the touch before it.
const PAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// The page kept for `key`, and whether it was got within [`PAGE_FRESH`].
fn page_kept(key: &str) -> Option<(ArtistPage, bool)> {
    let pages = PAGES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    pages.iter().find(|p| p.0 == key).map(|p| (p.1.clone(), p.2.elapsed() < PAGE_FRESH))
}

/// The page `key` by `ask`, kept for the next look: one got moments ago is taken as it is, and one being asked
/// already, as on the touch before a tap, is waited on rather than asked twice.
fn page_got(key: &str, ask: impl FnOnce() -> Option<ArtistPage>) -> Option<ArtistPage> {
    {
        let mut asking = ASKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if asking.iter().any(|k| k == key) {
            let still = |a: &mut Vec<String>| a.iter().any(|k| k == key);
            let _ = ASKED.wait_timeout_while(asking, PAGE_WAIT, still);
            return page_kept(key).map(|p| p.0);
        }
        if let Some((page, true)) = page_kept(key) {
            return Some(page);
        }
        asking.push(key.to_owned());
    }
    let got = ask();
    if let Some(page) = &got {
        let mut pages = PAGES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        pages.retain(|p| p.0 != key);
        if pages.len() >= PAGES_KEPT {
            pages.remove(0);
        }
        pages.push((key.to_owned(), page.clone(), std::time::Instant::now()));
    }
    ASKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|k| k != key);
    ASKED.notify_all();
    got
}

/// An album's page asked of the catalogue: its songs in order.
fn album_page(id: &str, art: &str) -> Option<ArtistPage> {
    catalog::album_songs(id, art).ok().map(|top| ArtistPage { top, ..ArtistPage::default() })
}

impl Page {
    /// Shows the page kept from the last look at once, while it is asked afresh.
    fn shown_kept(&mut self, key: &str) {
        let Some((kept, _)) = page_kept(key) else { return };
        if self.album.is_none() {
            self.who = kept.who;
        }
        (self.top, self.albums, self.near) = (kept.top, kept.albums, kept.near);
    }

    fn key(&self) -> String {
        self.album.as_ref().map_or_else(|| format!("a{}", self.who.id), |a| format!("r{}", a.id))
    }

    /// Whether `key` is this page's, read without building the key: the queue asks it every frame.
    fn is(&self, key: &str) -> bool {
        match &self.album {
            Some(a) => key.strip_prefix('r') == Some(a.id.as_str()),
            None => key.strip_prefix('a') == Some(self.who.id.as_str()),
        }
    }
}

/// Asks for an account's list, handing each page's new rows to the sink as they come (the sink answers
/// false once nobody looks), and gives all the rows at the end, or nothing when the first page failed.
pub trait Asker: FnOnce(&mut dyn FnMut(Vec<Hit>) -> bool) -> Option<Vec<Hit>> + Send + 'static {}
impl<F: FnOnce(&mut dyn FnMut(Vec<Hit>) -> bool) -> Option<Vec<Hit>> + Send + 'static> Asker for F {}

/// Empty pages in a row after which a source's results end, though it names a next page.
const EMPTIES: u8 = 5;

/// What a search found: the songs of every source, best match first and each song once, which source each is
/// got from and which others have it, the artists, and where each source's next page starts.
#[derive(Debug, Default)]
pub struct Found {
    pub words: String,
    pub songs: Vec<Hit>,
    pub from: Vec<Service>,
    /// The other sources each song was found in.
    pub also: Vec<Vec<Service>>,
    score: Vec<f32>,
    /// How many songs from the top keep their places: those the DJ has scrolled past.
    pub held: usize,
    /// The sources whose answers had songs, in the order they came, and those yet to answer.
    pub answered: Vec<Service>,
    asking: Vec<bool>,
    since: Option<std::time::Instant>,
    pub artists: Vec<Artist>,
    /// The albums, asked for only by [`Online::albums`].
    pub albums: Vec<Album>,
    /// Each source's next page: where it starts, or `None` once the source has no more.
    next: Vec<Option<Option<String>>>,
    /// Each song's place, by [`same`].
    seen: HashMap<String, usize>,
    /// Each source's empty pages in a row, and whether its last page failed.
    empties: Vec<u8>,
    failed: Vec<bool>,
    /// Whether a page is on its way, and whether any has come.
    pub getting: bool,
    pub any: bool,
    /// Each source's first answer, how many songs in how many ms, until the search's line is logged.
    tally: Vec<(Service, usize, u128)>,
}

impl Found {
    /// Where the `n`th source's next page starts after `page` came (`None`: it failed). An empty page that
    /// names a next one is gone on from, up to [`EMPTIES`] in a row; a failed page is asked once more, at the
    /// next reach of the list's end.
    fn next_after(&mut self, n: usize, sv: Service, page: Option<&crate::hub::Page>) {
        if self.empties.len() <= n {
            self.empties.resize(n + 1, 0);
            self.failed.resize(n + 1, false);
        }
        let Some(next) = self.next.get_mut(n) else { return };
        let Some(page) = page else {
            if std::mem::replace(&mut self.failed[n], true) || next.is_none() {
                crate::log::note(&format!("search: {} failed twice for a next page, its results end", sv.title()));
                *next = None;
            }
            return;
        };
        self.failed[n] = false;
        self.empties[n] = if page.hits.is_empty() { self.empties[n] + 1 } else { 0 };
        *next = page.more.clone().map(Some);
        if self.empties[n] >= EMPTIES && next.is_some() {
            crate::log::note(&format!("search: {} gave {EMPTIES} empty pages in a row, its results end", sv.title()));
            *next = None;
        }
    }

    pub fn more(&self) -> bool {
        self.next.iter().zip(&self.asking).any(|(n, a)| n.is_some() && !a)
    }

    /// Takes in a page of `sv`'s, the `n`th of the sources; new songs go below those held, by how well they
    /// match, and a song had already is got from the better of the two sources.
    fn merge(&mut self, n: usize, sv: Service, page: Option<crate::hub::Page>) {
        if !self.tally.iter().any(|t| t.0 == sv) {
            let ms = self.since.map_or(0, |t| t.elapsed().as_millis());
            self.tally.push((sv, page.as_ref().map_or(0, |p| p.hits.len()), ms));
        }
        if let Some(a) = self.asking.get_mut(n) {
            *a = false;
        }
        self.next_after(n, sv, page.as_ref());
        let page = page.unwrap_or_default();
        self.any = true;
        self.getting = self.asking.iter().any(|&a| a);
        if !page.hits.is_empty() && !self.answered.contains(&sv) {
            self.answered.push(sv);
        }
        let asked = words(&self.words);
        for (place, h) in page.hits.into_iter().enumerate() {
            if h.seconds > LONGEST {
                continue;
            }
            let score = score(&asked, &h, place);
            match self.seen.get(&same(&h)).copied() {
                Some(i) if self.from[i] == sv || self.also[i].contains(&sv) => {}
                Some(i) => {
                    // The label's own file is the song itself, so a Panik find plays from Panik.
                    let label = |s: Service| s == Service::Panik;
                    let better =
                        (plays(sv), label(sv), score) > (plays(self.from[i]), label(self.from[i]), self.score[i]);
                    if better {
                        let was = std::mem::replace(&mut self.from[i], sv);
                        self.also[i].push(was);
                        // A row that shows a picture keeps it: a new address would fetch and fade it in again.
                        let art = std::mem::take(&mut self.songs[i].art);
                        self.songs[i] = h;
                        if !art.is_empty() {
                            self.songs[i].art = art;
                        }
                        self.score[i] = self.score[i].max(score);
                    } else {
                        self.also[i].push(sv);
                    }
                }
                None => {
                    self.seen.insert(same(&h), self.songs.len());
                    self.songs.push(h);
                    self.from.push(sv);
                    self.also.push(Vec::new());
                    self.score.push(score);
                }
            }
        }
        self.rank();
        if self.tally.len() == SOURCES.len() {
            let each: Vec<String> =
                self.tally.iter().map(|(s, n, ms)| format!("{} {n} in {ms} ms", s.title())).collect();
            crate::log::note(&format!(
                "search \"{}\": {}; {} rows after merging",
                self.words,
                each.join(", "),
                self.songs.len()
            ));
            self.tally.push((Service::Panik, 0, 0));
        }
    }

    /// Keeps the songs shown where they are while the list is touched or scrolled: the sources answer one by one
    /// for seconds, and ranking each answer in moved the rows under the finger.
    pub fn hold(&mut self, scrolled: bool) {
        if scrolled {
            self.held = self.songs.len();
        }
    }

    /// Keeps the first `drawn` songs where they are for these words: rows once in sight never move under the eye,
    /// and better songs found later go below them.
    pub fn drawn(&mut self, drawn: usize) {
        self.held = self.held.max(drawn.min(self.songs.len()));
    }

    /// Puts the songs below those held in order of how well they match, keeping their places otherwise.
    fn rank(&mut self) {
        let held = self.held.min(self.songs.len());
        let mut order: Vec<usize> = (held..self.songs.len()).collect();
        order.sort_by(|&a, &b| self.score[b].total_cmp(&self.score[a]));
        if order.iter().copied().eq(held..self.songs.len()) {
            return;
        }
        reorder(&mut self.songs, &order);
        reorder(&mut self.from, &order);
        reorder(&mut self.also, &order);
        reorder(&mut self.score, &order);
        self.seen = self.songs.iter().enumerate().map(|(i, h)| (same(h), i)).collect();
    }

    /// Stops showing the search is looking once its time is up; the slow sources' songs still come in below.
    fn waited(&mut self, now: std::time::Instant) {
        if self.since.is_some_and(|t| now.duration_since(t) >= BUDGET) {
            self.getting = false;
        }
    }

    /// The sources asked that have yet to give any songs.
    pub fn silent(&self) -> impl Iterator<Item = Service> + '_ {
        // The label has only its own artists: having nothing for the rest is no news to show.
        SOURCES.into_iter().filter(|sv| *sv != Service::Panik && !self.answered.contains(sv))
    }
}

/// The ask of the `n`th source's page from `at` for `words`, made as search `now`: by the time a thread takes it
/// up the words may have been typed on, and then it is let go without asking the net.
fn page_ask(
    search: Search,
    words: String,
    n: usize,
    at: Option<String>,
    asked: Arc<AtomicU64>,
    now: u64,
) -> impl FnOnce() -> Got + Send + 'static {
    move || {
        if asked.load(Ordering::Relaxed) != now {
            return Got::Stale;
        }
        let page = search(SOURCES[n], &words, at.as_deref()).ok();
        Got::Songs(words, n, page)
    }
}

/// Puts the items from where `order` starts in the order its places name.
fn reorder<T: Clone>(v: &mut Vec<T>, order: &[usize]) {
    let Some(&from) = order.iter().min() else { return };
    let tail: Vec<T> = order.iter().map(|&i| v[i].clone()).collect();
    v.truncate(from);
    v.extend(tail);
}

/// Whether the source keeps the sound itself; the catalogues only name a song, played from its match elsewhere.
fn plays(sv: Service) -> bool {
    !matches!(sv, Service::Deezer | Service::AppleMusic)
}

/// The words of a search or a name, folded, without what only dresses a video's title.
fn words(text: &str) -> Vec<String> {
    const DRESSING: [&str; 7] = ["official", "video", "audio", "lyrics", "lyric", "hd", "visualizer"];
    crate::library::fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !DRESSING.contains(w))
        .map(str::to_owned)
        .collect()
}

/// The same song from any source: its title's words and its first maker's, a video's \"maker - title\" taken
/// apart and what is in brackets left out.
fn same(h: &Hit) -> String {
    let plain = |t: &str| {
        let mut out = String::new();
        let mut depth = 0u32;
        for c in t.chars() {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                _ if depth == 0 => out.push(c),
                _ => {}
            }
        }
        out
    };
    let first = crate::library::credits(&h.artist).next().unwrap_or_default().to_owned();
    let (artist, title) = match plain(&h.title).split_once(" - ") {
        Some((a, t)) if words(a) == words(&first) || first.is_empty() => (a.to_owned(), t.to_owned()),
        _ => (first, plain(&h.title)),
    };
    format!("{}\n{}", words(&title).join(" "), words(&artist).join(" "))
}

/// How well a song matches the words asked: the share of them its title and maker name, more when its title
/// is them alone, less for a version not asked for; the source's own order counts a little, as its popularity.
fn score(asked: &[String], h: &Hit, place: usize) -> f32 {
    const VERSIONS: [&str; 6] = ["remix", "cover", "live", "karaoke", "instrumental", "nightcore"];
    let title = words(&h.title);
    let name: Vec<String> = title.iter().chain(&words(&h.artist)).cloned().collect();
    let had = asked.iter().filter(|w| name.contains(w)).count();
    let share = if asked.is_empty() { 0.0 } else { had as f32 / asked.len() as f32 };
    let exact = !title.is_empty() && title.iter().all(|w| asked.contains(w));
    let unasked = title.iter().filter(|w| VERSIONS.contains(&w.as_str()) && !asked.contains(w)).count();
    2.0 * share + if exact { 0.5 } else { 0.0 } - 0.4 * unasked as f32 + 0.5 / (1.0 + place as f32 * 0.2)
}

pub struct Online {
    /// The first row of the open page in sight, set by whoever draws it.
    pub sight: usize,
    /// How many rows a fresh fetch put above the row in sight: the page's scroll moves down by as many, so the
    /// row under the finger stays where it is.
    pub above: usize,
    tx: Sender<Got>,
    rx: Receiver<Got>,
    /// Which search is the last, counted up by each: an ask of an earlier one is let go untaken.
    asked: Arc<AtomicU64>,
    /// The pictures had, by address; nothing for one still on its way or not to be had.
    /// Each picture, none while on its way, and the frame it was last asked for.
    art: HashMap<String, (Option<Art>, u64)>,
    /// Pictures asked for but not yet sent to the threads, oldest first, and how many the threads hold.
    queued: std::collections::VecDeque<String>,
    fetching: usize,
    frame: u64,
    pub chart: (Chart, Vec<Artist>),
    charted: bool,
    /// Where the phone is, what is played most there, and what of that came out lately.
    pub local: (String, Chart, Vec<Hit>),
    local_asked: bool,
    /// Songs picked for the listener from what is streamed, and the artists they were picked for.
    pub picks: (Vec<String>, Vec<Hit>),
    pub found: Found,
    search: Option<Search>,
    /// The pages opened, the one shown last.
    pub pages: Vec<Page>,
    pub follows: Vec<Artist>,
    file: Option<PathBuf>,
    /// How many answers are still awaited.
    waiting: usize,
    /// Whether the charts are asked of the net: never in tests, which must not touch it.
    pub ask_net: bool,
    /// Each account list's rows from its last look this run, by page, the latest last: shown at once when the
    /// list is opened again. At most KEPT_LISTS lists of KEPT_ROWS rows.
    kept: Vec<(String, Vec<Hit>)>,
    /// Whether the lists kept by the last launch have been read in.
    kept_read: bool,
    /// The services whose accounts signed out before the kept lists were read in: their lists are let go then.
    signed_out_early: Vec<Service>,
    /// The related songs of the song playing, as its panel shows them.
    pub alike: super::alike::Alike,
    /// The opened list the player goes on down, read in place when its next song is wanted.
    pub line: Option<Line>,
}

/// The player's place in an account's list: which list, by its page key, the service its songs come from, the
/// next place in it, and its order: straight, or a stride through it from a start, so no copy of its rows is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub key: String,
    pub service: Service,
    /// How many songs of the list have been taken since it began.
    pub at: usize,
    /// Shuffled: the round played now.
    pub shuffle: Option<Round>,
}

/// A shuffled round: the rows known when it began, each once, by a stride from a start; rows that come later
/// make the next round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Round {
    /// The first row of the round and how many it has.
    pub base: usize,
    pub span: usize,
    /// The place of the line the round began at.
    pub from: usize,
    pub start: usize,
    pub stride: usize,
}

impl Round {
    /// A round over the rows `base..len` from the line's place `from`, its first song the row `first`.
    pub fn new(base: usize, len: usize, from: usize, first: usize) -> Self {
        let span = len.saturating_sub(base);
        Self { base, span, from, start: first.saturating_sub(base), stride: crate::listen::Player::stride(span) }
    }
}

impl Line {
    /// The row of the place `n` in a list of `len` rows, if there is one.
    pub fn row(&self, n: usize, len: usize) -> Option<usize> {
        let Some(r) = self.shuffle else { return (n < len).then_some(n) };
        let k = n.checked_sub(r.from).filter(|k| *k < r.span)?;
        Some(r.base + (r.start + k * (r.stride % r.span.max(1))) % r.span).filter(|row| *row < len)
    }

    /// Begins the next shuffled round when this one is played out and rows came since it began; whether it did.
    pub fn next_round(&mut self, len: usize, seed: usize) -> bool {
        let Some(r) = self.shuffle else { return false };
        let base = r.base + r.span;
        if self.at < r.from + r.span || len <= base {
            return false;
        }
        self.shuffle = Some(Round::new(base, len, self.at, base + seed % (len - base)));
        true
    }

    /// How many places are left in the round played now, or in the list when it is played straight.
    pub fn left(&self, len: usize) -> usize {
        self.shuffle.map_or(len, |r| r.from + r.span).saturating_sub(self.at)
    }
}

fn kept_file() -> Option<PathBuf> {
    djsugar_engine::cache::cache_dir().map(|d| d.join("lists-kept.txt"))
}

/// The lists as kept on disk: a line `#<tab>page` opens each, then a line a row, its fields apart by tabs.
fn kept_text(kept: &[(String, Vec<Hit>)]) -> String {
    let clean = |t: &str| t.replace(['\t', '\n', '\r'], " ");
    let mut text = String::new();
    for (key, rows) in kept {
        text.push_str(&format!("#\t{}\n", clean(key)));
        for h in rows {
            let (id, title, artist, art) = (clean(&h.id), clean(&h.title), clean(&h.artist), clean(&h.art));
            text.push_str(&format!("{id}\t{title}\t{artist}\t{}\t{art}\n", h.seconds));
        }
    }
    text
}

/// Writes the kept lists whole or not at all: to a `.part` file first, then put in place, one writer at a time,
/// so a launch after a kill mid-write reads the last whole lists.
fn keep_text(f: &Path, text: &str) -> std::io::Result<()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let part = f.with_extension("txt.part");
    std::fs::write(&part, text)?;
    std::fs::rename(&part, f)
}

/// Keeps the lists for the next launch, off the frame's thread.
fn save_kept(ask_net: bool, kept: &[(String, Vec<Hit>)]) {
    if ask_net && let Some(f) = kept_file() {
        let text = kept_text(kept);
        let _ = std::thread::Builder::new().name("keep".into()).spawn(move || {
            if let Err(why) = keep_text(&f, &text) {
                crate::log::note(&format!("the lists were not kept for the next launch: {why}"));
            }
        });
    }
}

fn kept_lists(text: &str) -> Vec<(String, Vec<Hit>)> {
    let mut kept: Vec<(String, Vec<Hit>)> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match (f.as_slice(), kept.last_mut()) {
            (["#", key], _) => kept.push(((*key).to_owned(), Vec::new())),
            ([id, title, artist, seconds, art], Some((_, rows))) if rows.len() < KEPT_ROWS => rows.push(Hit {
                id: (*id).to_owned(),
                title: (*title).to_owned(),
                artist: (*artist).to_owned(),
                seconds: seconds.parse().unwrap_or(0),
                art: (*art).to_owned(),
                isrc: None,
            }),
            _ => {}
        }
    }
    let over = kept.len().saturating_sub(KEPT_LISTS);
    kept.drain(..over);
    kept
}

/// How many account lists are kept from their last look, and how many rows of each (about 200 bytes a row:
/// 8 lists of 20 000 rows stay under 32 MB, and a list of 4534 rows under 1 MB).
const KEPT_LISTS: usize = 8;
const KEPT_ROWS: usize = 20_000;

impl std::fmt::Debug for Online {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Online").field("found", &self.found).field("pages", &self.pages.len()).finish_non_exhaustive()
    }
}

impl Default for Online {
    fn default() -> Self {
        let (tx, rx) = channel();
        // The lists kept by the last launch are read on a thread of their own, never on the frame's.
        if !cfg!(test) {
            let tx = tx.clone();
            let read = move || {
                let start = std::time::Instant::now();
                let text = kept_file().and_then(|f| std::fs::read_to_string(f).ok());
                let _ = tx.send(Got::Kept(text.map_or_else(Vec::new, |t| kept_lists(&t)), start.elapsed().as_millis()));
            };
            if let Err(why) = std::thread::Builder::new().name("kept lists".into()).spawn(read) {
                crate::log::note(&format!("the lists kept by the last launch were not read: {why}"));
            }
        }
        if let Some(dir) = kept_as("").and_then(|f| f.parent().map(Path::to_path_buf)) {
            let trim = move || {
                let gone = trim_kept(&dir, KEPT_BYTES);
                if gone > 0 {
                    crate::log::note(&format!("{gone} kept pictures of online rows were let go, the oldest first."));
                }
            };
            let _ = std::thread::Builder::new().name("pictures trim".into()).spawn(trim);
        }
        let file = crate::store::dir().map(|d| d.join("follows"));
        let follows = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| read(&t)).unwrap_or_default();
        Self {
            sight: 0,
            above: 0,
            tx,
            rx,
            art: HashMap::new(),
            queued: Default::default(),
            fetching: 0,
            frame: 0,
            chart: Default::default(),
            charted: false,
            local: Default::default(),
            local_asked: false,
            picks: Default::default(),
            found: Found::default(),
            search: None,
            pages: Vec::new(),
            follows,
            file,
            waiting: 0,
            asked: Arc::default(),
            ask_net: !cfg!(test),
            kept: Vec::new(),
            kept_read: cfg!(test),
            signed_out_early: Vec::new(),
            alike: super::alike::Alike::default(),
            line: None,
        }
    }
}

/// The artists followed, as their file keeps them: a line each of number, picture and name.
/// A song by its title and who made it, as one name to tell it by.
pub fn named(title: &str, artist: &str) -> String {
    let first = crate::library::credits(artist).next().unwrap_or_default();
    format!("{}\n{}", crate::library::fold(title), crate::library::fold(first))
}

fn read(text: &str) -> Vec<Artist> {
    text.lines()
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let (id, art, name) = (parts.next()?, parts.next()?, parts.next()?);
            Some(Artist { id: id.into(), name: name.into(), art: art.into(), fans: 0 })
        })
        .collect()
}

fn written(follows: &[Artist]) -> String {
    follows.iter().map(|a| format!("{}\t{}\t{}\n", a.id, a.art, a.name)).collect()
}

/// Fetches the picture at `url`, or takes it from those kept.
fn picture(url: String) -> Got {
    // A page's head asks for its picture large, marked so; a row's comes at the row's size.
    let side = if url.ends_with(LARGE) { sugar_ui::BIG } else { sugar_ui::CELL };
    let file = kept_as(&url);
    let cover = kept_or_fetched(file.as_deref(), side as u32, || {
        let large = url.ends_with(LARGE);
        let base = url.strip_suffix(LARGE).unwrap_or(&url);
        let base = match base.strip_prefix(catalog::FACE) {
            Some(id) => face(id)?,
            None => base.to_owned(),
        };
        let asked = if large { catalog::larger(&base) } else { base.replace("500x500", SIDE) };
        sugar_net::http::picture(&asked).or_else(|_| sugar_net::http::picture(&base)).ok()
    });
    let art = cover.and_then(|c| Art::square(&url, &c, side));
    Got::Picture(url, art)
}

impl Online {
    fn ask(&mut self, what: impl FnOnce() -> Got + Send + 'static) {
        self.waiting += 1;
        let tx = self.tx.clone();
        if !crate::pool::run("online", move || drop(tx.send(what()))) {
            self.waiting -= 1;
        }
    }

    /// Asks on the search's own threads, so every source of a search is asked at once.
    fn ask_now(&mut self, what: impl FnOnce() -> Got + Send + 'static) {
        self.waiting += 1;
        let tx = self.tx.clone();
        if !crate::pool::search("search", move || drop(tx.send(what()))) {
            self.waiting -= 1;
        }
    }

    /// A search for `words` asked and its first source's songs on their way back, as a thread hands them in.
    #[cfg(test)]
    pub(crate) fn found_coming(&mut self, words: &str, hits: Vec<Hit>) {
        self.found = Found { words: words.into(), ..Found::default() };
        self.waiting += 1;
        drop(self.tx.send(Got::Songs(words.into(), 0, Some(crate::hub::Page { hits, more: None }))));
    }

    /// Whether anything asked for has yet to come.
    pub fn waiting(&self) -> bool {
        self.waiting > 0 || !self.queued.is_empty()
    }

    /// Hands the threads the pictures still on screen while they have room. One scrolled away before its turn is
    /// forgotten, to be asked again if it comes back.
    fn send_queued(&mut self) {
        let frame = self.frame;
        let art = &mut self.art;
        self.queued.retain(|url| {
            let seen = art.get(url).is_some_and(|(_, seen)| frame - *seen <= 1);
            if !seen {
                art.remove(url);
            }
            seen
        });
        while self.fetching < HANDS {
            let Some(url) = self.queued.pop_front() else { break };
            let tx = self.tx.clone();
            let again = url.clone();
            if !crate::pool::run("picture", move || drop(tx.send(picture(url)))) {
                self.queued.push_front(again);
                break;
            }
            self.fetching += 1;
            self.waiting += 1;
        }
    }

    /// Takes in what has come since last asked.
    pub fn poll(&mut self) {
        self.frame += 1;
        while let Ok(got) = self.rx.try_recv() {
            self.waiting = self.waiting.saturating_sub(1);
            match got {
                Got::Chart(songs, artists) => {
                    // Nothing came: asked again the next time the page is shown.
                    self.charted = !songs.songs.is_empty() || !artists.is_empty();
                    self.chart = (songs, artists);
                }
                Got::Local(local) => {
                    self.local_asked = !local.1.songs.is_empty();
                    self.local = local;
                }
                // Nothing came: what was picked before stays.
                Got::Picks(_, songs) if songs.is_empty() => {}
                Got::Picks(seeds, songs) => self.picks = (seeds, songs),
                Got::Artists(words, artists) if words == self.found.words => self.found.artists = artists,
                Got::Songs(words, n, page) if words == self.found.words => {
                    self.found.merge(n, SOURCES[n], page);
                }
                Got::Albums(words, albums) if words == self.found.words => self.found.albums = albums,
                Got::Artists(..) | Got::Albums(..) | Got::Songs(..) => {}
                Got::Kept(read, ms) => self.took_kept(read, ms),
                Got::Stale => {}
                Got::Rows(key, rows, first) => {
                    // Not an answer: the list's last word is still to come.
                    self.waiting += 1;
                    if let Some(open) = self.pages.iter_mut().find(|p| p.is(&key)) {
                        if open.held {
                            // A list looked at again shows its newest rows at once, the first page's rows it lacks
                            // put on top; the rest waits for the whole list.
                            if first {
                                let had: std::collections::HashSet<&str> =
                                    open.top.iter().map(|h| h.id.as_str()).collect();
                                let new: Vec<Hit> = rows.into_iter().filter(|h| !had.contains(h.id.as_str())).collect();
                                if !new.is_empty() {
                                    crate::log::note(&format!(
                                        "list {key}: {} new rows on top from its first page",
                                        new.len()
                                    ));
                                    open.top.splice(0..0, new);
                                }
                            }
                        } else if first {
                            open.top = rows;
                        } else {
                            open.top.extend(rows);
                        }
                    }
                }
                Got::Page(key, got) => {
                    let blank = got.as_ref().map_or(0, |g| g.top.iter().filter(|h| h.title.trim().is_empty()).count());
                    if blank > 0 {
                        crate::log::note(&format!("{blank} songs of the page {key} came with no title"));
                    }
                    if let Some(open) = self.pages.iter_mut().find(|p| p.is(&key)) {
                        open.loading = false;
                        let held = std::mem::take(&mut open.held);
                        if let (Some(got), true) = (&got, open.service.is_some()) {
                            let had: std::collections::HashSet<&str> = open.top.iter().map(|h| h.id.as_str()).collect();
                            let now: std::collections::HashSet<&str> = got.top.iter().map(|h| h.id.as_str()).collect();
                            let came = now.difference(&had).count();
                            let went = had.difference(&now).count();
                            if held {
                                crate::log::note(&format!(
                                    "list {key}: fetched behind, {came} rows came new and {went} went"
                                ));
                            }
                            let rows: Vec<Hit> = got.top.iter().take(KEPT_ROWS).cloned().collect();
                            self.kept.retain(|k| k.0 != key);
                            if self.kept.len() >= KEPT_LISTS {
                                self.kept.remove(0);
                            }
                            self.kept.push((key.clone(), rows));
                            save_kept(self.ask_net, &self.kept);
                            // An unchanged list keeps the rows it shows: nothing moves and nothing is drawn anew.
                            let same = open.top.len() == got.top.len()
                                && open.top.iter().zip(&got.top).all(|(a, b)| a.id == b.id);
                            if same {
                                continue;
                            }
                        }
                        if let Some(got) = got {
                            if open.album.is_none() {
                                open.who = got.who;
                                open.head = Default::default();
                            }
                            if let Some(seen) = open.top.get(self.sight).filter(|_| self.sight > 0) {
                                let now = got.top.iter().position(|h| h.id == seen.id);
                                self.above = now.map_or(0, |n| n.saturating_sub(self.sight));
                            }
                            (open.top, open.albums, open.near) = (got.top, got.albums, got.near);
                        }
                    }
                }
                Got::Picture(url, art) => {
                    self.fetching = self.fetching.saturating_sub(1);
                    self.art.insert(url, (art, self.frame));
                }
            }
        }
        self.send_queued();
        self.found.waited(std::time::Instant::now());
    }

    /// Asks for what is played most right now, once.
    pub fn chart(&mut self) {
        if !self.ask_net {
            return;
        }
        if !std::mem::replace(&mut self.charted, true) {
            self.ask(|| {
                let (songs, artists) = catalog::chart().unwrap_or_default();
                Got::Chart(songs, artists)
            });
        }
        if !std::mem::replace(&mut self.local_asked, true) {
            self.ask(|| Got::Local(catalog::local_chart().unwrap_or_default()));
        }
    }

    /// Asks for songs picked for one who plays `artists`, unless those shown were picked for them; `owned` gives
    /// the songs the library has, each as [`named`], which are not ones to pick.
    pub fn pick(&mut self, artists: Vec<String>, owned: impl FnOnce() -> std::collections::HashSet<String>) {
        if artists.is_empty() || self.picks.0 == artists {
            return;
        }
        let owned = owned();
        self.ask(move || {
            let began = std::time::Instant::now();
            let mut songs = catalog::picks(&artists, 36);
            songs.retain(|h| !owned.contains(&named(&h.title, &h.artist)));
            // The same choice as for the songs played next: one cut of each song, no artist twice in a row.
            let offered = songs.len();
            let (songs, refused) = crate::related::line_up("", songs, &Default::default(), &Default::default(), "");
            crate::log::note(&format!(
                "songs picked for the listener: {} of {offered} kept in {} ms, {} refused as other cuts or doubles",
                songs.len(),
                began.elapsed().as_millis(),
                refused.len()
            ));
            Got::Picks(artists, songs)
        });
    }

    /// The albums of a shelf of [`super::browse`]'s numbering: those played most in the country, or anywhere.
    pub fn records(&self, shelf: u8) -> &[Album] {
        match shelf {
            super::browse::LOCAL => &self.local.1.albums,
            super::browse::CHART => &self.chart.0.albums,
            super::browse::FOUND => &self.found.albums,
            _ => &[],
        }
    }

    /// Opens the page of the album `n` of a shelf's.
    pub fn open_record(&mut self, shelf: u8, n: usize, from: f32) {
        let Some(album) = self.records(shelf).get(n).cloned() else { return };
        let who = Artist { name: album.artist.clone(), ..Artist::default() };
        let service = catalog::of_apple(&album.id).then_some(Service::AppleMusic);
        let mut page = Page { who, album: Some(album), loading: true, service, ..Page::default() };
        let key = page.key();
        let (id, art) = page.album.as_ref().map(|a| (a.id.clone(), a.art.clone())).unwrap_or_default();
        page.shown_kept(&key);
        self.over(page, from);
        self.ask(move || Got::Page(key.clone(), page_got(&key, || album_page(&id, &art))));
    }

    /// Searches every service for `words`, unless they are what was last searched for.
    pub fn find(&mut self, words: &str, search: Search) {
        let words = words.trim().to_owned();
        if words.is_empty() || words == self.found.words {
            return;
        }
        self.found = Found {
            words: words.clone(),
            next: vec![Some(None); SOURCES.len()],
            asking: vec![false; SOURCES.len()],
            ..Found::default()
        };
        self.search = Some(search);
        let (asked, now) = (self.asked.clone(), self.asked.fetch_add(1, Ordering::Relaxed) + 1);
        self.ask_now(move || {
            if asked.load(Ordering::Relaxed) != now {
                return Got::Stale;
            }
            let artists = catalog::artists(&words).unwrap_or_default();
            Got::Artists(words, artists)
        });
        self.more();
    }

    /// Asks for the albums the words last searched for name.
    pub fn albums(&mut self) {
        let words = self.found.words.clone();
        if !words.is_empty() {
            self.ask_now(move || {
                let albums = catalog::albums(&words).unwrap_or_default();
                Got::Albums(words, albums)
            });
        }
    }

    /// Takes in the lists kept by the last launch as they were read: those looked at again this run stay as
    /// they are now, and those of an account signed out since are let go.
    fn took_kept(&mut self, read: Vec<(String, Vec<Hit>)>, ms: u128) {
        self.kept_read = true;
        let gone: Vec<String> = self.signed_out_early.drain(..).map(|sv| format!("r{}:", sv.name())).collect();
        let had = read.len();
        let fresh = std::mem::take(&mut self.kept);
        let old =
            read.into_iter().filter(|k| !fresh.iter().any(|f| f.0 == k.0) && !gone.iter().any(|g| k.0.starts_with(g)));
        let mut kept: Vec<_> = old.collect();
        kept.extend(fresh);
        self.kept = kept;
        let over = self.kept.len().saturating_sub(KEPT_LISTS);
        self.kept.drain(..over);
        crate::log::note(&format!("{had} lists kept by the last launch read in {ms} ms, on a thread of their own"));
        if !gone.is_empty() {
            self.save_kept();
        }
    }

    /// Keeps the lists for the next launch.
    fn save_kept(&self) {
        save_kept(self.ask_net, &self.kept);
    }

    /// Lets go of a service's kept lists when its account signs out, so the next account never sees them.
    pub fn signed_out(&mut self, sv: Service) {
        if !self.kept_read {
            self.signed_out_early.push(sv);
        }
        let mine = format!("r{}:", sv.name());
        let had = self.kept.len();
        self.kept.retain(|k| !k.0.starts_with(&mine));
        if self.kept.len() != had {
            crate::log::note(&format!(
                "{} lists kept of {} let go as its account signed out",
                had - self.kept.len(),
                sv.name()
            ));
            self.save_kept();
        }
    }

    /// Forgets what was found, so the same words are asked for again.
    pub fn forget(&mut self) {
        self.found = Found::default();
    }

    /// Asks each service that has more for its next page of what was searched for.
    pub fn more(&mut self) {
        let Some(search) = self.search.clone() else { return };
        if !self.found.more() {
            return;
        }
        let f = &mut self.found;
        f.getting = true;
        f.since = Some(std::time::Instant::now());
        let asks: Vec<(usize, Option<String>)> = f
            .next
            .iter()
            .zip(&f.asking)
            .enumerate()
            .filter_map(|(n, (at, asking))| Some((n, at.clone().filter(|_| !asking)?)))
            .collect();
        let now = self.asked.load(Ordering::Relaxed);
        for (n, at) in asks {
            self.found.asking[n] = true;
            let ask = page_ask(search.clone(), self.found.words.clone(), n, at, self.asked.clone(), now);
            self.ask_now(ask);
        }
    }

    /// The page key of the page shown, to tell its list by.
    pub fn page_key(&self) -> Option<String> {
        self.page().map(Page::key)
    }

    /// An account list's rows by its page key: an open page's, else those kept from its last look; and whether
    /// more may still come.
    pub fn list_rows(&self, key: &str) -> Option<(&[Hit], bool)> {
        if let Some(p) = self.pages.iter().rev().find(|p| p.is(key)) {
            return Some((&p.top, p.loading));
        }
        self.kept.iter().find(|k| k.0 == key).map(|k| (k.1.as_slice(), false))
    }

    /// The page shown, if one is open.
    pub fn page(&self) -> Option<&Page> {
        self.pages.last()
    }

    /// Opens an artist's page over what is shown, with what is known of them until the rest comes.
    pub fn open(&mut self, who: Artist, from: f32) {
        let mut page = Page { who, loading: true, ..Page::default() };
        let (id, key) = (page.who.id.clone(), page.key());
        page.shown_kept(&key);
        self.over(page, from);
        self.ask(move || Got::Page(key.clone(), page_got(&key, || catalog::artist_page(&id).ok())));
    }

    /// Asks for the page of the artist or album a finger has just landed on, before it lifts: the open that
    /// follows finds it in, or waits on it rather than asking twice.
    fn warm(key: String, ask: impl FnOnce() -> Option<ArtistPage> + Send + 'static) {
        if page_kept(&key).is_some_and(|p| p.1) {
            return;
        }
        let _ = crate::pool::run("online", move || drop(page_got(&key, ask)));
    }

    /// [`Self::warm`] for the artist `n` of a shelf's.
    pub fn warm_artist(&self, shelf: u8, n: usize) {
        let Some(id) = self.artists(shelf).get(n).map(|a| a.id.clone()) else { return };
        Self::warm(format!("a{id}"), move || catalog::artist_page(&id).ok());
    }

    /// [`Self::warm`] for the album `n` of the page shown.
    pub fn warm_album(&self, n: usize) {
        let Some(a) = self.page().and_then(|p| p.albums.get(n)).cloned() else { return };
        Self::warm(format!("r{}", a.id), move || album_page(&a.id, &a.art));
    }

    /// [`Self::warm`] for the album `n` of a shelf's.
    pub fn warm_record(&self, shelf: u8, n: usize) {
        let Some(a) = self.records(shelf).get(n).cloned() else { return };
        Self::warm(format!("r{}", a.id), move || album_page(&a.id, &a.art));
    }

    /// Opens the page of the artist called `name`, found by that name: theirs whose name it is whole, or
    /// failing that the first it finds.
    pub fn open_named(&mut self, name: String, from: f32) {
        let page = Page {
            who: Artist { id: format!("named {name}"), name, ..Artist::default() },
            loading: true,
            ..Page::default()
        };
        let (name, key) = (page.who.name.clone(), page.key());
        self.over(page, from);
        self.ask(move || {
            let found = catalog::artists(&name).unwrap_or_default();
            let whole = found.iter().find(|a| a.name.eq_ignore_ascii_case(&name));
            let who = whole.or(found.first()).map(|a| a.id.clone());
            Got::Page(key, who.and_then(|id| catalog::artist_page(&id).ok()))
        });
    }

    /// Opens the page of the album `n` of the page shown.
    pub fn open_album(&mut self, n: usize, from: f32) {
        let Some((who, album)) = self.page().and_then(|p| Some((p.who.clone(), p.albums.get(n)?.clone()))) else {
            return;
        };
        let mut page = Page { who, album: Some(album), loading: true, ..Page::default() };
        let key = page.key();
        let (id, art) = page.album.as_ref().map(|a| (a.id.clone(), a.art.clone())).unwrap_or_default();
        page.shown_kept(&key);
        self.over(page, from);
        self.ask(move || Got::Page(key.clone(), page_got(&key, || album_page(&id, &art))));
    }

    /// Opens a page of an account's list: `title` over what `ask` brings.
    pub fn open_list(&mut self, title: &str, (sv, list): (Service, &str), playlists: bool, ask: impl Asker, from: f32) {
        let album = Album { id: format!("{}:{title}", sv.name()), title: title.to_owned(), ..Album::default() };
        let who = Artist { name: sv.title().to_owned(), ..Artist::default() };
        let (service, list) = (Some(sv), list.to_owned());
        let mut page = Page { who, album: Some(album), loading: true, service, playlists, list, ..Page::default() };
        let (key, asking) = (page.key(), page.asking.clone());
        let start = std::time::Instant::now();
        if !self.kept_read {
            crate::log::note(&format!(
                "list {} {title}: the lists kept are not read in yet, so it is fetched",
                sv.name()
            ));
        }
        if let Some((_, rows)) = self.kept.iter().find(|k| k.0 == key) {
            (page.top, page.held) = (rows.clone(), true);
            let ms = start.elapsed().as_millis();
            crate::log::note(&format!(
                "list {} {title}: {} rows shown from the last look in {ms} ms",
                sv.name(),
                rows.len()
            ));
        }
        self.over(page, from);
        self.ask_list(key, asking, ask);
    }

    /// Asks for an account's list on a thread of its own (it may take thirty pages, one after another, and
    /// must not hold one of the pool's few workers): each page's rows are sent as they come, and the asking
    /// stops once the page is left.
    fn ask_list(&mut self, key: String, asking: std::sync::Arc<std::sync::atomic::AtomicBool>, ask: impl Asker) {
        use std::sync::atomic::Ordering;
        asking.store(true, Ordering::Release);
        self.waiting += 1;
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new().name("list".into()).spawn(move || {
            let mut first = true;
            let mut sink = |rows: Vec<Hit>| {
                let open = asking.load(Ordering::Acquire);
                if open {
                    let _ = tx.send(Got::Rows(key.clone(), rows, std::mem::take(&mut first)));
                }
                open
            };
            let top = ask(&mut sink);
            let _ = tx.send(Got::Page(key, top.map(|top| ArtistPage { top, ..ArtistPage::default() })));
        });
        if spawned.is_err() {
            self.waiting -= 1;
        }
    }

    /// Asks again for the page shown, keeping what it shows until the answer replaces it: an account's list
    /// by `ask`, the others as they were first asked for.
    pub fn page_again(&mut self, ask: impl Asker) {
        let Some(page) = self.pages.last_mut() else { return };
        // A list still coming is not asked a second time: its whole fetch would run twice side by side.
        if page.loading && page.service.is_some() {
            crate::log::note(&format!("list {}: still coming, not asked again", page.list));
            return;
        }
        page.loading = true;
        // A list looked at again keeps its rows until the fresh ones have all come.
        page.held = page.service.is_some() && !page.top.is_empty();
        let (key, listed, asking) = (page.key(), page.service.is_some(), page.asking.clone());
        let (id, album) = (page.who.id.clone(), page.album.as_ref().map(|a| (a.id.clone(), a.art.clone())));
        let name = page.who.name.clone();
        if listed {
            self.ask_list(key, asking, ask);
        } else if let Some((id, art)) = album {
            self.ask(move || {
                let top = catalog::album_songs(&id, &art).ok();
                Got::Page(key, top.map(|top| ArtistPage { top, ..ArtistPage::default() }))
            });
        } else if id.starts_with("named ") {
            self.ask(move || {
                let found = catalog::artists(&name).unwrap_or_default();
                let whole = found.iter().find(|a| a.name.eq_ignore_ascii_case(&name));
                let who = whole.or(found.first()).map(|a| a.id.clone());
                Got::Page(key, who.and_then(|id| catalog::artist_page(&id).ok()))
            });
        } else {
            self.ask(move || Got::Page(key, catalog::artist_page(&id).ok()));
        }
    }

    /// Asks again for what the words last searched for found, the songs shown staying until the answers come
    /// in among them; with nothing searched, for the songs suggested instead.
    pub fn find_again(&mut self, search: Search) {
        let words = self.found.words.clone();
        if words.is_empty() {
            (self.charted, self.local_asked) = (false, false);
            self.chart();
            return;
        }
        self.found.next = vec![Some(None); SOURCES.len()];
        self.found.asking = vec![false; SOURCES.len()];
        self.search = Some(search);
        self.ask(move || {
            let artists = catalog::artists(&words).unwrap_or_default();
            Got::Artists(words, artists)
        });
        self.more();
    }

    fn over(&mut self, page: Page, from: f32) {
        if let Some(shown) = self.pages.last_mut() {
            shown.at = from;
        }
        self.pages.push(page);
    }

    /// Goes back from the page shown; returns how far down the one under it was, if there is one.
    pub fn back(&mut self) -> Option<f32> {
        if let Some(left) = self.pages.pop() {
            left.asking.store(false, std::sync::atomic::Ordering::Release);
        }
        self.pages.last().map(|p| p.at)
    }

    /// The songs of a shelf of [`super::browse`]'s numbering.
    pub fn songs(&self, shelf: u8) -> &[Hit] {
        match shelf {
            super::browse::CHART => &self.chart.0.songs,
            super::browse::LOCAL => &self.local.1.songs,
            super::browse::PICKS => &self.picks.1,
            super::browse::NEW => &self.local.2,
            super::browse::FOUND => &self.found.songs,
            super::browse::PAGE => self.page().map_or(&[], |p| &p.top),
            super::browse::ALIKE => &self.alike.songs,
            _ => &[],
        }
    }

    /// The other sources a found song `n` is in.
    pub fn also(&self, shelf: u8, n: usize) -> &[Service] {
        match shelf {
            super::browse::FOUND => self.found.also.get(n).map_or(&[], Vec::as_slice),
            _ => &[],
        }
    }

    /// Where a shelf's song `n` is to be got from.
    pub fn from(&self, shelf: u8, n: usize) -> Service {
        match shelf {
            super::browse::FOUND => self.found.from.get(n).copied().unwrap_or(Service::Deezer),
            super::browse::LOCAL | super::browse::NEW => Service::AppleMusic,
            super::browse::PAGE => self.page().and_then(|p| p.service).unwrap_or(Service::Deezer),
            super::browse::ALIKE => crate::hub::suggester(),
            _ => Service::Deezer,
        }
    }

    pub fn artists(&self, shelf: u8) -> &[Artist] {
        match shelf {
            super::browse::CHART => &self.chart.1,
            super::browse::FOUND => &self.found.artists,
            super::browse::PAGE => self.page().map_or(&[], |p| &p.near),
            _ => &self.follows,
        }
    }

    pub fn follows(&self, id: &str) -> bool {
        self.follows.iter().any(|a| a.id == id)
    }

    /// Follows the artist whose page is open, or stops following them.
    pub fn follow(&mut self) {
        let Some(who) = self.page().map(|p| p.who.clone()) else { return };
        match self.follows.iter().position(|a| a.id == who.id) {
            Some(n) => drop(self.follows.remove(n)),
            None => self.follows.insert(0, who),
        }
        if let Some(f) = &self.file {
            let _ = std::fs::write(f, written(&self.follows));
        }
    }

    /// The picture at `url`, once it has come; the first asking sends for it.
    pub fn art(&mut self, url: &str) -> Option<Art> {
        if url.is_empty() {
            return None;
        }
        if let Some(had) = self.art.get_mut(url) {
            had.1 = self.frame;
            return had.0.clone();
        }
        // More than a few screens of pictures are not kept: those out of sight go, to be fetched again if seen.
        const KEPT: usize = 128;
        if self.art.len() >= KEPT {
            let frame = self.frame;
            self.art.retain(|_, (a, seen)| a.is_none() || frame - *seen < 2);
        }
        self.art.insert(url.to_owned(), (None, self.frame));
        self.queued.push_back(url.to_owned());
        self.send_queued();
        None
    }
}

/// The address of a picture standing for an artist Deezer has none of, said in the log either way.
fn face(id: &str) -> Option<String> {
    let at = std::time::Instant::now();
    let found = catalog::face(id);
    let ms = at.elapsed().as_millis();
    match &found {
        Ok(Some(_)) => {
            crate::log::note(&format!("Artist {id} has no picture: their record's cover stands in ({ms} ms)."))
        }
        Ok(None) => crate::log::note(&format!("Artist {id} has no picture and no record cover either ({ms} ms).")),
        Err(e) => crate::log::note(&format!("Artist {id} has no picture, and looking for a cover failed: {e}.")),
    }
    found.ok().flatten()
}

/// A row's picture: as kept in `file` while that still makes one, else fetched, and kept only if it makes one,
/// so a write cut short or a page of error is never taken for the picture for good.
fn kept_or_fetched(
    file: Option<&Path>,
    side: u32,
    fetch: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<djsugar_engine::cover::Cover> {
    let decode = |b: &[u8]| djsugar_engine::cover::decode(b, side);
    if let Some(c) = file.and_then(|f| std::fs::read(f).ok()).and_then(|b| decode(&b)) {
        return Some(c);
    }
    let got = fetch()?;
    let cover = decode(&got)?;
    if let Some(f) = file {
        // Written beside it and renamed: a write cut short never stands in its place.
        let part = f.with_extension("part");
        if f.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&part, &got).is_ok() {
            let _ = std::fs::rename(&part, f);
        }
    }
    Some(cover)
}

/// How many bytes of online rows' pictures are kept on disk: some thousands of rows.
const KEPT_BYTES: u64 = 64 << 20;

/// Deletes the pictures in `dir` fetched longest ago until the rest take at most `limit` bytes; how many.
fn trim_kept(dir: &Path, limit: u64) -> usize {
    let Ok(read) = std::fs::read_dir(dir) else { return 0 };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    let mut gone = 0;
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
            gone += 1;
        }
    }
    gone
}

/// Where a row's picture is kept once fetched, named by its address, so it is fetched once for good.
fn kept_as(url: &str) -> Option<PathBuf> {
    // A test keeps nothing: the engine's cache folder is the real one when the app's tests run.
    if cfg!(test) {
        return None;
    }
    // FNV-1a: stable from one build to the next, as the kept names must be.
    let key = url.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    djsugar_engine::cache::cache_dir().map(|d| d.join("online-art").join(format!("{key:016x}")))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_page_knows_its_key_without_building_it() {
        let mut p = super::Page { who: super::Artist { id: "x1".into(), ..Default::default() }, ..Default::default() };
        assert!(p.is(&p.key()) && !p.is("rx1") && !p.is("ax") && !p.is(""));
        p.album = Some(sugar_net::catalog::Album { id: "y2".into(), ..Default::default() });
        assert!(p.is(&p.key()) && !p.is("ax1") && !p.is("ry"));
    }

    use super::*;

    #[test]
    fn a_kept_list_looked_at_again_shows_its_newest_rows_on_its_first_page() {
        let mut o = Online::default();
        let row = |id: &str| Hit { id: id.into(), title: id.into(), ..Default::default() };
        // The whole list never comes while the test looks: its first page alone is what is seen.
        let (_hold, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        let slow = || {
            let wait = wait.clone();
            move |_: &mut dyn FnMut(Vec<Hit>) -> bool| {
                let _ = wait.lock().map(|w| w.recv());
                None
            }
        };
        o.kept_read = true;
        o.open_list("Liked", (Service::YouTube, "liked"), false, slow(), 0.0);
        let key = o.page_key().unwrap();
        o.pages.clear();
        o.kept.push((key.clone(), vec![row("a"), row("b")]));
        o.open_list("Liked", (Service::YouTube, "liked"), false, slow(), 0.0);
        o.tx.send(Got::Rows(key.clone(), vec![row("new"), row("a")], true)).unwrap();
        o.poll();
        let ids: Vec<&str> = o.page().unwrap().top.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["new", "a", "b"], "the new like is on top before the whole list has come");
    }

    #[test]
    fn the_lists_kept_by_the_last_launch_come_in_by_poll_and_a_list_opened_before_just_fetches() {
        let mut o = Online { kept_read: false, ..Online::default() };
        let row = |id: &str| Hit { id: id.into(), title: id.into(), ..Default::default() };
        let ask = |_: &mut dyn FnMut(Vec<Hit>) -> bool| None;
        o.open_list("Liked", (Service::YouTube, "liked"), false, ask, 0.0);
        let key = o.page_key().unwrap();
        assert!(o.page().unwrap().top.is_empty(), "opened before the kept lists are read, it only fetches");
        o.signed_out(Service::Spotify);
        let spotify = format!("r{}:Mine", Service::Spotify.name());
        o.tx.send(Got::Kept(vec![(key.clone(), vec![row("a"), row("b")]), (spotify.clone(), vec![row("c")])], 3))
            .unwrap();
        o.poll();
        assert_eq!(o.list_rows(&key).map(|r| r.0.len()), Some(0), "the open page's rows stand");
        o.pages.clear();
        assert_eq!(o.list_rows(&key).map(|r| r.0.len()), Some(2), "the kept rows came in by poll");
        assert!(o.list_rows(&spotify).is_none(), "a list of an account signed out before is let go");
    }

    #[test]
    fn a_kept_picture_that_makes_none_is_fetched_again_and_a_bad_answer_is_not_kept() {
        let dir = std::env::temp_dir().join(format!("djsugar-online-art-{}", std::process::id()));
        let f = dir.join("kept");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&f, b"cut sh").unwrap();
        let asked = std::cell::Cell::new(0);
        let fetch = || {
            asked.set(asked.get() + 1);
            Some(b"<html>error</html>".to_vec())
        };
        assert!(kept_or_fetched(Some(&f), 64, fetch).is_none());
        assert_eq!(asked.get(), 1, "a kept file that makes no picture is asked for again");
        let kept = std::fs::read(&f).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(kept, b"cut sh", "an answer that makes no picture is not kept");
    }

    #[test]
    fn the_kept_pictures_are_held_to_a_bound_the_oldest_going_first() {
        let dir = std::env::temp_dir().join(format!("djsugar-online-trim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        for (n, name) in ["a", "b", "c"].into_iter().enumerate() {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_len(100).unwrap();
            f.set_modified(old + std::time::Duration::from_secs(n as u64)).unwrap();
        }
        let gone = trim_kept(&dir, 250);
        let mut left: Vec<String> =
            std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into()).collect();
        left.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((gone, left), (1, vec!["b".to_owned(), "c".to_owned()]));
    }

    #[test]
    fn a_picture_fetched_in_a_test_is_kept_nowhere() {
        assert_eq!(kept_as("https://e-cdns-images.dzcdn.net/images/artist/x/250x250.jpg"), None);
    }

    #[test]
    fn the_charts_are_not_asked_of_the_net_in_tests() {
        let mut o = Online::default();
        o.chart();
        assert_eq!(o.waiting, 0);
    }

    #[test]
    fn two_pictures_are_fetched_at_once_and_those_scrolled_away_are_never_sent() {
        let mut o = Online::default();
        for u in ["x:a", "x:b", "x:c", "x:d"] {
            assert!(o.art(u).is_none());
        }
        assert_eq!((o.fetching, o.queued.len()), (2, 2), "two at a time, the rest wait");
        assert!(o.art("x:a").is_none() && o.queued.len() == 2, "a picture asked again is not asked twice");
        // Three frames where only c is still on screen: d is dropped unsent and forgotten.
        for _ in 0..3 {
            o.frame += 1;
            o.art("x:c");
            o.send_queued();
        }
        assert!(!o.queued.contains(&"x:d".to_owned()) && !o.art.contains_key("x:d"));
        assert!(o.fetching <= HANDS);
    }

    #[test]
    fn follows_are_kept_as_written() {
        let a = Artist { id: "27".into(), name: "Daft\tPunk".into(), art: "https://x/a.jpg".into(), fans: 9 };
        let b = Artist { id: "3".into(), name: "Air".into(), art: String::new(), fans: 0 };
        let back = read(&written(&[a.clone(), b.clone()]));
        assert_eq!(back, [Artist { fans: 0, ..a }, b]);
        assert!(read("no tabs here\n").is_empty());
    }

    fn hit(title: &str, artist: &str) -> Hit {
        Hit {
            id: format!("{artist}/{title}"),
            title: title.into(),
            artist: artist.into(),
            seconds: 200,
            art: String::new(),
            isrc: None,
        }
    }

    fn page(hits: Vec<Hit>) -> Option<crate::hub::Page> {
        Some(crate::hub::Page { hits, more: None })
    }

    fn found(words: &str) -> Found {
        Found {
            words: words.into(),
            next: vec![Some(None); SOURCES.len()],
            asking: vec![true; SOURCES.len()],
            ..Found::default()
        }
    }

    fn at(sv: Service) -> usize {
        SOURCES.iter().position(|&s| s == sv).unwrap()
    }

    #[test]
    fn every_kind_of_source_is_asked() {
        for sv in [Service::YouTube, Service::SoundCloud, Service::Deezer, Service::AppleMusic, Service::Bandcamp] {
            assert!(SOURCES.contains(&sv), "{sv:?}");
        }
    }

    #[test]
    fn the_best_match_leads_whichever_source_answered_first() {
        let mut f = found("windowlicker aphex");
        f.merge(
            at(Service::Deezer),
            Service::Deezer,
            page(vec![hit("Xtal", "Aphex Twin"), hit("Avril 14th", "Aphex Twin")]),
        );
        f.merge(at(Service::Bandcamp), Service::Bandcamp, page(vec![hit("Windowlicker", "Aphex Twin")]));
        assert_eq!(f.songs[0].title, "Windowlicker");
        assert_eq!(f.from[0], Service::Bandcamp);
        assert_eq!(f.answered, [Service::Deezer, Service::Bandcamp]);
    }

    #[test]
    fn a_song_in_two_sources_is_shown_once_from_the_one_that_plays_it() {
        let mut f = found("one more time");
        f.merge(at(Service::Deezer), Service::Deezer, page(vec![hit("One More Time", "Daft Punk")]));
        let video = hit("Daft Punk - One More Time (Official Video)", "Daft Punk");
        f.merge(at(Service::YouTube), Service::YouTube, page(vec![video]));
        f.merge(at(Service::AppleMusic), Service::AppleMusic, page(vec![hit("One More Time", "Daft Punk")]));
        assert_eq!(f.songs.len(), 1);
        assert_eq!(f.from, [Service::YouTube]);
        assert_eq!(f.also[0], [Service::Deezer, Service::AppleMusic]);
    }

    #[test]
    fn rows_under_a_finger_stay_as_later_sources_answer() {
        let mut f = found("strobe");
        f.merge(at(Service::Audius), Service::Audius, page(vec![hit("Ghosts", "deadmau5"), hit("Lights", "x")]));
        f.hold(true);
        f.merge(at(Service::SoundCloud), Service::SoundCloud, page(vec![hit("Strobe", "deadmau5")]));
        let titles: Vec<&str> = f.songs.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(&titles[..2], ["Ghosts", "Lights"], "the rows shown keep their places");
        f.hold(false);
        assert_eq!(f.held, 2, "letting go keeps what was held");
    }

    #[test]
    fn rows_drawn_keep_their_places_as_sources_answer_late_and_out_of_order() {
        let mut f = found("strobe deadmau5");
        f.merge(at(Service::Audius), Service::Audius, page(vec![hit("Ghosts", "deadmau5"), hit("Lights", "x")]));
        f.drawn(2);
        let first: Vec<String> = f.songs.iter().map(|h| h.title.clone()).collect();
        for sv in [Service::Bandcamp, Service::YouTube, Service::SoundCloud, Service::Deezer] {
            f.merge(at(sv), sv, page(vec![hit("Strobe", "deadmau5"), hit("Lights", "x"), hit("Faxing Berlin", "y")]));
            let now: Vec<String> = f.songs.iter().take(2).map(|h| h.title.clone()).collect();
            assert_eq!(now, first, "the rows in sight stay as {sv:?} answers");
        }
        assert_eq!(f.songs[2].title, "Strobe", "the better song comes first below them");
    }

    #[test]
    fn a_row_that_shows_a_picture_keeps_it_when_a_better_source_has_the_song() {
        let mut f = found("one more time");
        let mut a = hit("One More Time", "Daft Punk");
        a.art = "https://deezer/a.jpg".into();
        f.merge(at(Service::Deezer), Service::Deezer, page(vec![a]));
        let mut b = hit("One More Time", "Daft Punk");
        b.art = "https://yt/b.jpg".into();
        f.merge(at(Service::YouTube), Service::YouTube, page(vec![b]));
        assert_eq!(f.from[0], Service::YouTube);
        assert_eq!(f.songs[0].art, "https://deezer/a.jpg");
    }

    #[test]
    fn songs_scrolled_past_keep_their_places() {
        let mut f = found("strobe");
        f.merge(at(Service::Audius), Service::Audius, page(vec![hit("Ghosts", "deadmau5")]));
        f.held = f.songs.len();
        f.merge(
            at(Service::SoundCloud),
            Service::SoundCloud,
            page(vec![hit("Lights", "x"), hit("Strobe", "deadmau5")]),
        );
        let titles: Vec<&str> = f.songs.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, ["Ghosts", "Strobe", "Lights"]);
        assert_eq!(f.from, [Service::Audius, Service::SoundCloud, Service::SoundCloud]);
    }

    #[test]
    fn a_version_not_asked_for_ranks_below_the_song() {
        let asked = words("strobe");
        assert!(score(&asked, &hit("Strobe", "deadmau5"), 3) > score(&asked, &hit("Strobe (Remix)", "deadmau5"), 0));
        assert!(score(&words("strobe remix"), &hit("Strobe Remix", "x"), 0) > score(&asked, &hit("Lights", "x"), 0));
    }

    #[test]
    fn a_long_list_shows_its_first_page_at_once_and_grows_without_moving_a_row() {
        use std::sync::mpsc;
        let (go, wait) = mpsc::channel::<()>();
        let mut online = Online::default();
        let ask = move |sink: &mut dyn FnMut(Vec<Hit>) -> bool| {
            let mut all = Vec::new();
            for n in 0..7 {
                wait.recv().ok()?;
                let rows: Vec<Hit> = (0..100).map(|i| Hit { id: format!("{n}-{i}"), ..Hit::default() }).collect();
                all.extend(rows.iter().cloned());
                if !sink(rows) {
                    break;
                }
            }
            Some(all)
        };
        online.open_list("Liked", (Service::YouTube, "liked"), false, ask, 0.0);
        let shows = |online: &mut Online, want: usize| {
            for _ in 0..2000 {
                online.poll();
                let page = online.page().unwrap();
                if page.top.len() >= want && (want < 700 || !page.loading) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("{want} rows never showed");
        };
        go.send(()).unwrap();
        shows(&mut online, 100);
        let page = online.page().unwrap();
        assert!(page.loading, "more are coming");
        let finger = page.top[37].id.clone();
        for n in 2..=7 {
            go.send(()).unwrap();
            shows(&mut online, n * 100);
            assert_eq!(online.page().unwrap().top[37].id, finger, "the row under the finger keeps its place");
        }
        let page = online.page().unwrap();
        assert_eq!((page.top.len(), page.loading), (700, false));
        assert_eq!(page.top[699].id, "6-99");
    }

    #[test]
    fn a_list_still_coming_is_not_asked_again_by_a_second_look() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        let asker = |asked: std::sync::Arc<AtomicUsize>,
                     wait: std::sync::Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>| {
            move |sink: &mut dyn FnMut(Vec<Hit>) -> bool| {
                asked.fetch_add(1, Ordering::SeqCst);
                let rows: Vec<Hit> = (0..100).map(|i| Hit { id: format!("{i}"), ..Hit::default() }).collect();
                sink(rows.clone());
                wait.lock().ok()?.recv().ok()?;
                Some(rows)
            }
        };
        let mut online = Online::default();
        online.open_list("Liked", (Service::YouTube, "liked"), false, asker(asked.clone(), wait.clone()), 0.0);
        for _ in 0..2000 {
            online.poll();
            if online.page().unwrap().top.len() == 100 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        online.page_again(asker(asked.clone(), wait.clone()));
        std::thread::sleep(std::time::Duration::from_millis(50));
        online.poll();
        assert_eq!(asked.load(Ordering::SeqCst), 1, "the list being fetched is not asked again");
        assert_eq!(online.page().unwrap().top.len(), 100, "a second look does not empty what is shown");
        go.send(()).unwrap();
    }

    #[test]
    fn rows_put_above_the_one_in_sight_move_the_scroll_by_as_many() {
        let rows = |ids: std::ops::Range<usize>| -> Vec<Hit> {
            ids.map(|i| Hit { id: format!("{i}"), ..Hit::default() }).collect()
        };
        let mut online = Online::default();
        let first = rows(0..300);
        online.open_list(
            "Liked",
            (Service::YouTube, "liked"),
            false,
            move |_: &mut dyn FnMut(Vec<Hit>) -> bool| Some(first),
            0.0,
        );
        for _ in 0..2000 {
            online.poll();
            if !online.page().unwrap().loading {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        online.sight = 40;
        let fresh: Vec<Hit> = rows(1000..1003).into_iter().chain(rows(0..300)).collect();
        online.page_again(move |_: &mut dyn FnMut(Vec<Hit>) -> bool| Some(fresh));
        for _ in 0..2000 {
            online.poll();
            if online.page().unwrap().top.len() == 303 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(online.above, 3, "three rows came above the one in sight");
    }

    #[test]
    fn a_list_opened_again_shows_its_last_look_at_once_and_is_put_in_place_whole() {
        let page_of = |ids: std::ops::Range<usize>| {
            move |sink: &mut dyn FnMut(Vec<Hit>) -> bool| {
                let rows: Vec<Hit> = ids.map(|i| Hit { id: format!("{i}"), ..Hit::default() }).collect();
                sink(rows[..rows.len().min(100)].to_vec());
                Some(rows)
            }
        };
        let settle = |online: &mut Online| {
            for _ in 0..2000 {
                online.poll();
                if !online.page().unwrap().loading {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("the list never came");
        };
        let mut online = Online::default();
        online.open_list("Liked", (Service::YouTube, "liked"), false, page_of(0..4534), 0.0);
        settle(&mut online);
        online.back();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let slow = move |sink: &mut dyn FnMut(Vec<Hit>) -> bool| {
            let rows: Vec<Hit> = (1..4535).map(|i| Hit { id: format!("{i}"), ..Hit::default() }).collect();
            sink(rows[..100].to_vec());
            wait.recv().ok()?;
            Some(rows)
        };
        online.open_list("Liked", (Service::YouTube, "liked"), false, slow, 0.0);
        assert_eq!(online.page().unwrap().top.len(), 4534, "the last look shows at once");
        std::thread::sleep(std::time::Duration::from_millis(30));
        online.poll();
        assert_eq!(online.page().unwrap().top.len(), 4534, "a fresh first page does not cut the rows shown");
        go.send(()).unwrap();
        settle(&mut online);
        let page = online.page().unwrap();
        assert_eq!((page.top.len(), page.top[0].id.as_str()), (4534, "1"), "the fresh rows are put in whole");
    }

    #[test]
    fn a_list_kept_under_one_account_is_not_shown_after_signing_out() {
        let mut online = Online::default();
        let row = Hit { id: "v1".into(), title: "Mine".into(), ..Hit::default() };
        online.kept.push((format!("r{}:Liked", Service::YouTube.name()), vec![row]));
        online.signed_out(Service::YouTube);
        let ask = |_: &mut dyn FnMut(Vec<Hit>) -> bool| None;
        online.open_list("Liked", (Service::YouTube, "LM"), false, ask, 0.0);
        assert!(online.page().unwrap().top.is_empty(), "the next account sees none of the last one's rows");
    }

    #[test]
    fn the_kept_lists_are_put_in_place_whole() {
        let dir = std::env::temp_dir().join(format!("djsugar-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("lists-kept.txt");
        keep_text(&f, "#\tryoutube:LM\n").unwrap();
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        let back = std::fs::read_to_string(&f).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((left.len(), back.as_str()), (1, "#\tryoutube:LM\n"), "no part file is left beside the lists");
    }

    #[test]
    fn the_kept_lists_read_back_as_written_and_stay_bounded() {
        let row = |i: usize| Hit {
            id: format!("v{i}"),
            title: format!("A\tsong {i}"),
            artist: "Its singer".into(),
            seconds: 200,
            art: "http://a/b".into(),
            isrc: None,
        };
        let kept: Vec<(String, Vec<Hit>)> =
            (0..KEPT_LISTS + 2).map(|n| (format!("ryoutube:L{n}"), (0..50).map(row).collect())).collect();
        let back = kept_lists(&kept_text(&kept));
        assert_eq!(back.len(), KEPT_LISTS, "no more lists than the bound");
        assert_eq!(back[0].0, "ryoutube:L2", "the oldest go first");
        assert_eq!((back[0].1.len(), back[0].1[7].title.as_str(), back[0].1[7].seconds), (50, "A song 7", 200));
    }

    #[test]
    fn a_search_goes_on_past_an_empty_or_failed_page() {
        let mut f = found("x");
        let n = at(Service::SoundCloud);
        let more = |hits, t: &str| Some(crate::hub::Page { hits, more: Some(t.into()) });
        f.merge(n, Service::SoundCloud, more(Vec::new(), "2"));
        assert_eq!(f.next[n], Some(Some("2".into())), "an empty page that names a next one goes on");
        f.merge(n, Service::SoundCloud, None);
        assert_eq!(f.next[n], Some(Some("2".into())), "a failed page is asked once more");
        f.merge(n, Service::SoundCloud, more(vec![hit("a", "b")], "3"));
        assert_eq!(f.next[n], Some(Some("3".into())));
        for _ in 0..EMPTIES {
            f.merge(n, Service::SoundCloud, more(Vec::new(), "4"));
        }
        assert_eq!(f.next[n], None, "five empty pages in a row end it");
        let mut f = found("x");
        f.merge(n, Service::SoundCloud, more(vec![hit("a", "b")], "2"));
        f.merge(n, Service::SoundCloud, None);
        f.merge(n, Service::SoundCloud, None);
        assert_eq!(f.next[n], None, "twice failed ends it");
    }

    #[test]
    fn the_search_stops_looking_when_all_answered_or_time_is_up() {
        let mut f = found("x");
        f.getting = true;
        for (n, sv) in SOURCES.into_iter().enumerate().skip(1) {
            f.merge(n, sv, None);
        }
        assert!(f.getting);
        f.since = Some(std::time::Instant::now() - BUDGET);
        f.waited(std::time::Instant::now());
        assert!(!f.getting);
        f.merge(0, SOURCES[0], page(vec![hit("x", "y")]));
        assert_eq!(f.songs.len(), 1);
        assert_eq!(f.silent().count(), SOURCES.len() - 2, "Panik's silence is not shown");
    }

    /// What the site answered for "Konstantinos Argiros", cut to two songs, as the Panik client reads it.
    const PANIK_ANSWER: &str = r#"[
        {"id": 5101, "title": {"rendered": "Konstantinos Argiros - Pame Mia Volta"},
         "source_url": "https://panikmusic.gr/wp-content/uploads/2024/05/pame.mp3",
         "media_details": {"length": 201, "artist": "Konstantinos Argiros", "title": "Pame Mia Volta"},
         "_embedded": {"wp:featuredmedia": [{"source_url": "https://panikmusic.gr/wp-content/uploads/2024/05/pame.jpg"}]}},
        {"id": 5102, "title": {"rendered": "Konstantinos Argiros - Ksimeromata"},
         "source_url": "https://panikmusic.gr/wp-content/uploads/2024/05/ksi.mp3",
         "media_details": {"length": 188, "artist": "Konstantinos Argiros", "title": "Ksimeromata"}}
    ]"#;

    #[test]
    fn a_panik_find_joins_the_one_list_and_plays_from_the_label_when_others_have_it_too() {
        let v: serde_json::Value = serde_json::from_str(PANIK_ANSWER).unwrap();
        let hits: Vec<Hit> = v.as_array().unwrap().iter().filter_map(sugar_net::panik::read_song).collect();
        assert_eq!(hits.len(), 2);
        assert!(hits[0].art.ends_with("pame.jpg"), "the site's own cover");
        let at = |sv| SOURCES.iter().position(|&s| s == sv).unwrap();
        let page = |hits| Some(crate::hub::Page { hits, more: None });
        let mut f = Found {
            words: "konstantinos argiros".into(),
            next: vec![Some(None); SOURCES.len()],
            asking: vec![true; SOURCES.len()],
            ..Found::default()
        };
        let mut video = hits[0].clone();
        (video.id, video.title) = ("yt1".into(), "Konstantinos Argiros - Pame Mia Volta (Official Video)".into());
        f.merge(at(Service::YouTube), Service::YouTube, page(vec![video]));
        f.merge(at(Service::Panik), Service::Panik, page(hits));
        assert_eq!(f.songs.len(), 2, "the same song shows once");
        let pame = f.songs.iter().position(|h| h.title.contains("Pame")).unwrap();
        assert_eq!((f.from[pame], &f.also[pame][..]), (Service::Panik, &[Service::YouTube][..]));
        // A search the label has nothing for: no row, and nothing said of it.
        let mut g = Found { words: "aphex twin".into(), asking: vec![true; SOURCES.len()], ..Found::default() };
        g.merge(at(Service::Panik), Service::Panik, page(Vec::new()));
        assert!(g.songs.is_empty() && g.silent().all(|s| s != Service::Panik));
    }

    /// Every source of one search is asked at once: each fake source answers only once all ten are being asked.
    #[test]
    fn every_source_of_a_search_is_asked_at_once() {
        use std::sync::{Condvar, Mutex};
        let met = Arc::new((Mutex::new(0usize), Condvar::new()));
        let them = met.clone();
        let search: Search = Arc::new(move |_, _, _| {
            let (count, cv) = &*them;
            let mut c = count.lock().unwrap();
            *c += 1;
            cv.notify_all();
            let (c, waited) =
                cv.wait_timeout_while(c, std::time::Duration::from_secs(3), |c| *c < SOURCES.len()).unwrap();
            drop(c);
            if waited.timed_out() {
                return Err(sugar_net::Error::Parse("asked in turns"));
            }
            Ok(crate::hub::Page {
                hits: vec![Hit { id: "x".into(), title: "x".into(), ..Default::default() }],
                more: None,
            })
        });
        let found = Found {
            words: "x".into(),
            next: vec![Some(None); SOURCES.len()],
            asking: vec![false; SOURCES.len()],
            ..Found::default()
        };
        let mut o = Online { found, search: Some(search), ..Online::default() };
        o.more();
        let mut pages = 0;
        while pages < SOURCES.len() {
            if let Got::Songs(_, n, page) = o.rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap() {
                assert!(page.is_some(), "{:?} waited its turn behind the others", SOURCES[n]);
                pages += 1;
            }
        }
    }

    #[test]
    fn an_ask_of_words_typed_on_from_is_let_go_unasked() {
        let calls = Arc::new(AtomicU64::new(0));
        let c = calls.clone();
        let search: Search = Arc::new(move |_, _, _| {
            c.fetch_add(1, Ordering::Relaxed);
            Ok(crate::hub::Page::default())
        });
        let asked = Arc::new(AtomicU64::new(1));
        let old = page_ask(search.clone(), "maro".into(), 0, None, asked.clone(), 1);
        let new = page_ask(search, "marouli".into(), 0, None, asked.clone(), 2);
        asked.store(2, Ordering::Relaxed);
        assert!(matches!(old(), Got::Stale));
        assert_eq!(calls.load(Ordering::Relaxed), 0, "nobody waits for it: the net is not asked");
        assert!(matches!(new(), Got::Songs(w, 0, Some(_)) if w == "marouli"));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }
}
