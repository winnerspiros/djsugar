//! YouTube as DJ Sugar does it: InnerTube search and player clients in its order,
//! then Piped. The fullest stream first; paced 200 ms apart; bot flags rest 30 s to 10 min.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::http::{agent, download_any, fresh_agent, net, read};
use crate::{Error, Hit, Result};

/// One InnerTube client identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Client {
    pub name: &'static str,
    pub version: &'static str,
    pub id: &'static str,
    pub agent: &'static str,
    pub make: &'static str,
    pub model: &'static str,
    pub sdk: u32,
    pub os: &'static str,
    pub os_version: &'static str,
    /// Its links come scrambled and need the player script to unlock.
    pub js: bool,
    /// YouTube answers it with no advert ahead when its ask says it plays them elsewhere (`adPlaybackContext`),
    /// so its links open at once. Never asked so for a paid account: that would lose its fuller streams.
    pub ad_free: bool,
}

const fn client(name: &'static str, version: &'static str, id: &'static str, agent: &'static str) -> Client {
    Client { name, version, id, agent, make: "", model: "", sdk: 0, os: "", os_version: "", js: false, ad_free: false }
}

/// A Pico 4 headset at 1.64.34, the last version still handed plain files; from 1.73 it is given SABR only.
const VR: Client = Client {
    make: "Pico",
    model: "A8110",
    sdk: 29,
    os: "Android",
    os_version: "10",
    ..client(
        "ANDROID_VR",
        "1.64.34",
        "28",
        "com.google.android.apps.youtube.vr.pico/1.64.34 (Linux; U; Android 10; en_US; A8110 Build/5.13.7)",
    )
};
/// Asked with the `tcl` player's eight digit stamp, its links unlocked by that player.
const PLAYSTATION: Client = Client {
    js: true,
    ..client(
        "TVHTML5_SIMPLY",
        "1.1",
        "75",
        "Mozilla/5.0 (PlayStation; PlayStation 4/12.00) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/16.0 Safari/605.1.15",
    )
};

/// The client whose links last gave a video's picture, as a place in [`order`]'s count. Songs learn apart.
static WON: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What the session learnt of the clients asked for songs, kept between runs beside the songs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Learned {
    /// The client whose links last gave a song, once one has.
    won: Option<usize>,
    /// How often each answered with an advert ahead since it last gave a song: it is asked after the others.
    adverts: [u8; SLOTS],
    /// The best full sound each offered when last asked, in kbit/s; 0 where never asked.
    best: [u32; SLOTS],
    /// When each last had a file refused part way, in seconds since 1970; 0 where never.
    refused: [u64; SLOTS],
    /// When each last answered with nothing to play (no plain audio stream, the page to be reloaded), in seconds
    /// since 1970; 0 where never or since it gave a song. Such a client is asked late for [`USELESS_FOR`].
    useless: [u64; SLOTS],
}

impl Learned {
    fn read(text: &str) -> Self {
        let mut out = Self::default();
        // Kept for another list of clients, its places name other clients: it is learnt anew.
        if !text.lines().any(|l| l.trim() == format!("slots {SLOTS}")) {
            return out;
        }
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let key = words.next().unwrap_or("");
            let nums: Vec<u32> = words.filter_map(|w| w.parse().ok()).collect();
            match key {
                "won" => out.won = nums.first().map(|&n| n as usize).filter(|&n| n < SLOTS),
                "adverts" => nums.iter().take(SLOTS).enumerate().for_each(|(i, &n)| out.adverts[i] = n.min(9) as u8),
                "best" => nums.iter().take(SLOTS).enumerate().for_each(|(i, &n)| out.best[i] = n),
                "refused" => {
                    let longs = line.split_whitespace().skip(1).filter_map(|w| w.parse::<u64>().ok());
                    longs.take(SLOTS).enumerate().for_each(|(i, n)| out.refused[i] = n);
                }
                "useless" => {
                    let longs = line.split_whitespace().skip(1).filter_map(|w| w.parse::<u64>().ok());
                    longs.take(SLOTS).enumerate().for_each(|(i, n)| out.useless[i] = n);
                }
                _ => {}
            }
        }
        out
    }

    /// Takes `old`'s where nothing is known here.
    fn fill_from(&mut self, old: &Self) {
        self.won = self.won.or(old.won);
        self.adverts.iter_mut().zip(old.adverts).for_each(|(a, b)| *a = (*a).max(b));
        self.best.iter_mut().zip(old.best).filter(|(a, _)| **a == 0).for_each(|(a, b)| *a = b);
        self.refused.iter_mut().zip(old.refused).for_each(|(a, b)| *a = (*a).max(b));
        self.useless.iter_mut().zip(old.useless).for_each(|(a, b)| *a = (*a).max(b));
    }

    fn text(&self) -> String {
        let join = |v: &mut dyn Iterator<Item = u32>| v.map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
        let refused: Vec<String> = self.refused.iter().map(u64::to_string).collect();
        let useless: Vec<String> = self.useless.iter().map(u64::to_string).collect();
        format!(
            "slots {SLOTS}\nwon {}\nadverts {}\nbest {}\nrefused {}\nuseless {}\n",
            self.won.map_or_else(|| "-".to_owned(), |w| w.to_string()),
            join(&mut self.adverts.iter().map(|&n| u32::from(n))),
            join(&mut self.best.iter().copied()),
            refused.join(" "),
            useless.join(" ")
        )
    }
}

static LEARNED: Mutex<Option<Learned>> = Mutex::new(None);
/// Where [`LEARNED`] is kept, set by the first song fetched.
static LEARNED_AT: OnceLock<PathBuf> = OnceLock::new();
/// The signed in clients whose best offer the log has told of this session.
static OFFER_TOLD: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// A full sound at this many kbit/s or more is above what YouTube gives everybody: an account's paid stream.
const HIGH_KBIT: u32 = 200;

fn learned() -> Learned {
    let mut l = LEARNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(now) = l.as_ref() {
        return now.clone();
    }
    // Not kept until the file is known: a link got ahead before any song was fetched kept nothing read, and
    // the refusals of the last run were forgotten and written over.
    let Some(p) = LEARNED_AT.get() else { return Learned::default() };
    let read = std::fs::read_to_string(p).map_or_else(|_| Learned::default(), |t| Learned::read(&t));
    *l = Some(read.clone());
    read
}

/// Where what the clients taught is kept, `dir` being the songs': said before a link is got ahead too.
pub fn keep_learned_in(dir: &Path) {
    crate::cipher::keep_in(dir);
    crate::instagram::keep_in(dir);
    let _ = VISITORS_AT.set(dir.join("youtube-visitors.txt"));
    if LEARNED_AT.set(dir.join("youtube-clients.txt")).is_err() {
        return;
    }
    // Learnt before the place was known: what the file holds is taken where nothing was learnt this run.
    let mut l = LEARNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(now) = l.as_mut()
        && let Some(t) = LEARNED_AT.get().and_then(|p| std::fs::read_to_string(p).ok())
    {
        now.fill_from(&Learned::read(&t));
    }
}

fn learn(change: impl FnOnce(&mut Learned)) {
    let mut now = learned();
    change(&mut now);
    let mut l = LEARNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.as_ref() != Some(&now) {
        if let Some(p) = LEARNED_AT.get() {
            let _ = std::fs::write(p, now.text());
        }
        *l = Some(now);
    }
}

/// Who to ask for a song: an account's paid stream, then the one that last gave a song, then those asked with no
/// advert ahead, then the rest; those refused part way within [`REFUSED_FOR`] and those that lately answered with
/// nothing to play late. The headset is not asked for songs: its files are refused, as yt-dlp has it since August.
fn song_order(l: &Learned, fails: &[u8; SLOTS], signed: bool, resting: bool, now: u64) -> Vec<usize> {
    let mut slots = order(l.won.unwrap_or(0), fails, signed, resting);
    let n = PLAYER_CLIENTS.len();
    let paid = (n..SLOTS).any(|s| l.best[s] >= HIGH_KBIT);
    slots.sort_by_key(|&s| {
        let ok = fails[s] < GIVE_UP;
        let (c, signed) = at(s);
        let refused = l.refused[s] > 0 && now.saturating_sub(l.refused[s]) < REFUSED_FOR.as_secs();
        let useless = l.useless[s] > 0 && now.saturating_sub(l.useless[s]) < USELESS_FOR.as_secs();
        (
            !(ok && s >= n && l.best[s] >= HIGH_KBIT),
            fails[s] >= GIVE_UP,
            refused || useless,
            // WEB_REMIX's links are refused part way on the owner's phone: it gives the names, not the first link.
            !(ok && l.won == Some(s) && c.name != "WEB_REMIX"),
            !(c.ad_free && !(signed && (paid || l.best[s] == 0))),
            l.adverts[s] > 0,
            // Of the rest, VISIONOS first: its links need no player script and are not refused part way.
            *c != VISION,
        )
    });
    slots
}

/// The videos lately got by a link kept from before, nobody asked: for the time to sound.
static KEPT_TAKEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether `video` was last got by its kept link.
pub fn kept_link_taken(video: &str) -> bool {
    KEPT_TAKEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|v| v == video)
}

/// The videos lately asked for by a catalogue's track whose match was remembered: for the time to sound.
static MATCH_KNOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Says `video` was asked for by a match remembered from before, not looked for.
pub fn note_match_known(video: &str) {
    let mut known = MATCH_KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    known.retain(|v| v != video);
    known.push(video.to_owned());
    let over = known.len().saturating_sub(16);
    known.drain(..over);
}

/// Whether `video` was last asked for by a remembered match.
pub fn match_known(video: &str) -> bool {
    MATCH_KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|v| v == video)
}

/// Bytes of a file's front got ahead of a tap: some 12 s of opus at 160 kbit/s.
const FRONT_AHEAD: u64 = 256 * 1024;
const FRONT_KEPT: Duration = Duration::from_secs(6 * 3600);

/// How long a client whose files were refused part way is asked after the others.
const REFUSED_FOR: Duration = Duration::from_secs(3 * 24 * 3600);
/// How long a client that answered with nothing to play is asked after the others: YouTube answers it so for
/// every song a while, and each such ask cost a song the pacing's gap and more.
const USELESS_FOR: Duration = Duration::from_secs(24 * 3600);

/// Whether an answer's error says the client has nothing to play for any song, not just this one.
fn says_useless(why: &str) -> bool {
    why.contains("no plain audio stream") || why.contains("needs to be reloaded")
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// How many are asked at once for a song: two where a client has given songs before, so that a second link is
/// in hand should the first be refused; three where nothing is known. A signed in client never asked yet joins the first ones,
/// once a session, to learn what the account is offered.
fn first_asks(l: &Learned, slots: &mut Vec<usize>, fresh: usize, now: u64) -> usize {
    let n = PLAYER_CLIENTS.len();
    let first = slots.first().copied();
    let known = first.is_some_and(|s| l.won == Some(s) || l.best[s] >= HIGH_KBIT);
    let base = if known { 2 } else { 3 }.min(slots.len()).min(fresh.max(1));
    let music = n + SIGNED_CLIENTS.iter().position(|c| *c == MUSIC).unwrap_or(0);
    // Its links refused lately it is not: never offered a stream it gave, it was pulled in for every song.
    let refused = |s: usize| l.refused[s] > 0 && now.saturating_sub(l.refused[s]) < REFUSED_FOR.as_secs();
    match slots.iter().take(fresh).position(|&s| s == music && l.best[s] == 0 && !refused(s)) {
        Some(at) if at >= base => {
            let s = slots.remove(at);
            slots.insert(base, s);
            base + 1
        }
        _ => base,
    }
}
/// The player clients and then the signed in ones, counted as one.
const SLOTS: usize = PLAYER_CLIENTS.len() + SIGNED_CLIENTS.len();
/// How long the first client asked for a song is given before the next is asked too.
const HEDGE: Duration = Duration::from_millis(700);
/// How long a song's answer holding only a lesser stream waits for another client's better one.
const LESSER_WAIT: Duration = Duration::from_millis(800);
/// How long a lesser answer waits on an opus link held for an advert: such links opened 2.5 to 5.2 s after their
/// answer in the owner's logs, while a stream of pieces took a median 8.2 s to come whole.
const HELD_BUDGET: Duration = Duration::from_millis(3000);
/// How often a link held for an advert is tried meanwhile: YouTube often opens it seconds before the advert ends.
const HELD_POLL: Duration = Duration::from_millis(250);
/// A held link is not tried while more of its advert than this is left: in the owner's log the earliest opened
/// with 3294 ms to go, polled once a second then, so up to a second sooner; each try is a request counted.
const HELD_PROBE_LEFT: Duration = Duration::from_millis(4300);

/// Whether a held link with `left` of its advert to go is worth a try now.
fn worth_probing(left: Duration) -> bool {
    left <= HELD_PROBE_LEFT
}

/// Whether a lesser answer kept `since` stops waiting on a held opus link. A song got ahead of its turn
/// (`patient`) waits out the whole advert: nothing plays it yet, and opus is what it is got for.
fn gives_up_on_held(since: Duration, patient: bool) -> bool {
    !patient && since >= HELD_BUDGET
}

/// Told when a kept song's file is replaced by a better one: the file it was, where that was moved, and the new.
static REPLACED: std::sync::OnceLock<fn(&Path, &Path, &Path)> = std::sync::OnceLock::new();

/// Where the news of a kept song's file replaced goes: the app carries over what was worked out for it.
pub fn on_replaced(sink: fn(&Path, &Path, &Path)) {
    let _ = REPLACED.set(sink);
}

/// Drops `moved`, the earlier file of a song kept at `was`, now that `to` replaced it.
fn replaced(was: &Path, moved: &Path, to: &Path) {
    if let Some(sink) = REPLACED.get() {
        sink(was, moved, to);
    }
    let _ = std::fs::remove_file(moved);
}

/// Held by the one song got ahead of its turn at a time.
static AHEAD_ONE: Mutex<()> = Mutex::new(());

/// The client each recent song's sound came from, for the app's line about a song got ahead.
static CAME_FROM: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Notes that `video`'s sound came from `c`.
fn came_from(video: &str, c: &Client, signed: bool) {
    let mut from = CAME_FROM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    from.retain(|(v, _)| v != video);
    if from.len() >= 32 {
        from.remove(0);
    }
    from.push((video.to_owned(), who(c, signed)));
}

/// Which client `video`'s sound last came from this session, if it is still known.
pub fn source_of(video: &str) -> Option<String> {
    let from = CAME_FROM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    from.iter().rev().find(|(v, _)| v == video).map(|(_, c)| c.clone())
}
/// How often each client failed this session since it last gave a file.
static FAILS: [std::sync::atomic::AtomicU8; SLOTS] = [const { std::sync::atomic::AtomicU8::new(0) }; SLOTS];
/// Failures after which a client is asked only once the others failed too.
const GIVE_UP: u8 = 2;

/// Who to ask, as places in the count: the one that last gave a file, then those that have not failed lately in
/// their own order, the account's after the others unless most of those keep failing, those given up on last.
fn order(won: usize, fails: &[u8; SLOTS], signed: bool, resting: bool) -> Vec<usize> {
    let n = PLAYER_CLIENTS.len();
    let tired = resting || (0..n).filter(|&i| fails[i] >= GIVE_UP).count() * 2 > n;
    let mut slots: Vec<usize> = (0..if signed { SLOTS } else { n }).filter(|&s| s >= n || !resting).collect();
    slots.sort_by_key(|&s| (!(s == won && fails[s] < GIVE_UP), fails[s] >= GIVE_UP, s >= n && !tired, s));
    slots
}

/// Who to ask for a video's picture: as [`order`], without the clients YouTube tells to reload the page, which
/// answer so for every video and would only take a place in the race the picture's first frame waits on.
fn picture_order(won: usize, fails: &[u8; SLOTS], signed: bool, resting: bool) -> Vec<usize> {
    let mut slots: Vec<usize> = order(won, fails, signed, resting).into_iter().filter(|&s| !reloads(at(s).0)).collect();
    // VISIONOS first, its plain links needing no script nor token; signed in, those with no advert ahead next.
    slots.sort_by_cached_key(|&s| {
        let (c, signed) = at(s);
        (fails[s] >= GIVE_UP, !(*c == VISION && !signed), signed && !asks_ad_free(c, signed))
    });
    slots
}

/// Whether YouTube answers this client that the page needs to be reloaded, as it does the Cobalt television.
fn reloads(c: &Client) -> bool {
    c.name == "TVHTML5" && c.version.starts_with("7.")
}

/// Who is asked next once an answer was no use, as places in the order: three more of the `all`, `sent` being
/// asked already. With a link `held` for an advert only the first `fresh`, those not given up on, are asked.
fn asked_on(sent: usize, fresh: usize, all: usize, held: bool) -> std::ops::Range<usize> {
    let last = if held { fresh.max(sent) } else { all };
    sent..last.min(sent + 3)
}

/// The client at a place in the count, and whether it asks as the account.
fn at(slot: usize) -> (&'static Client, bool) {
    match slot.checked_sub(PLAYER_CLIENTS.len()) {
        Some(j) => (&SIGNED_CLIENTS[j], true),
        None => (&PLAYER_CLIENTS[slot], false),
    }
}

fn slot(c: &Client, signed: bool) -> Option<usize> {
    if signed {
        SIGNED_CLIENTS.iter().position(|p| p == c).map(|j| j + PLAYER_CLIENTS.len())
    } else {
        PLAYER_CLIENTS.iter().position(|p| p == c)
    }
}

/// A link refused with 403: counted against the client named in it, `c=`, for the file it was to (`id=`). One
/// refusal sends that song to another client's answer only; refusals for [`REFUSALS_TO_DEMOTE`] files within
/// [`REFUSALS_FOR`] put the client after the others for the session, as WEB_REMIX's were for every song.
fn link_refused(url: &str, status: u16) {
    let Some(name) = refused_client(url, status) else { return };
    refused_for(name, param(url, "id").unwrap_or(url), status);
}

/// Refusals, as (client, file, when), within [`REFUSALS_FOR`].
static REFUSALS: Mutex<Vec<(&'static str, String, Instant)>> = Mutex::new(Vec::new());
/// The clients put after the others this session by their refusals.
static DEMOTED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
/// Files a client's links were refused for before it is asked after the others.
const REFUSALS_TO_DEMOTE: usize = 3;
/// How long a refusal counts: one an hour ago says nothing of the links asked now.
const REFUSALS_FOR: Duration = Duration::from_secs(30 * 60);

/// How many files `name`'s links were refused for, of `seen` (client, file, how long ago).
fn files_refused_of(seen: &[(&str, &str, Duration)], name: &str) -> usize {
    let mut files: Vec<&str> =
        seen.iter().filter(|(n, _, ago)| *n == name && *ago < REFUSALS_FOR).map(|(_, f, _)| *f).collect();
    files.sort_unstable();
    files.dedup();
    files.len()
}

/// Whether `name`, refused for `files` files, is put after the others: never where that leaves no client of
/// `free`, those asked with no advert ahead, not put there already (`down`). The Samsung, with its advert, was
/// all that was left, and every song waited 5 s for it.
fn demotes(name: &str, files: usize, free: &[&str], down: &[&str]) -> bool {
    files >= REFUSALS_TO_DEMOTE && free.iter().any(|f| *f != name && !down.contains(f))
}

/// The names of the clients asked with no advert ahead, none of them lately with nothing to play.
fn advert_free(l: &Learned, now: u64) -> Vec<&'static str> {
    let names: Vec<&'static str> = (0..SLOTS).map(|s| at(s).0.name).collect();
    let bad =
        |s: usize| l.adverts[s] > 0 || (l.useless[s] > 0 && now.saturating_sub(l.useless[s]) < USELESS_FOR.as_secs());
    let mut free: Vec<&'static str> =
        names.iter().copied().filter(|n| !(0..SLOTS).any(|s| at(s).0.name == *n && bad(s))).collect();
    free.sort_unstable();
    free.dedup();
    free
}

/// Counts a refusal of `name`'s link to `file`, putting the client after the others once [`demotes`] says so.
fn refused_for(name: &str, file: &str, status: u16) {
    let Some(name) = PLAYER_CLIENTS.iter().chain(SIGNED_CLIENTS.iter()).map(|c| c.name).find(|n| *n == name) else {
        return;
    };
    let files = {
        let mut all = REFUSALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        all.retain(|(_, _, when)| when.elapsed() < REFUSALS_FOR);
        // Every thread of a download is refused at once: counted and said once.
        if all.iter().any(|(n, f, _)| *n == name && f == file) {
            return;
        }
        all.push((name, file.to_owned(), Instant::now()));
        let seen: Vec<(&str, &str, Duration)> =
            all.iter().map(|(n, f, when)| (*n, f.as_str(), when.elapsed())).collect();
        files_refused_of(&seen, name)
    };
    let free = advert_free(&learned(), unix_now());
    let mut down = DEMOTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if down.contains(&name) {
        return;
    }
    if !demotes(name, files, &free, &down) {
        crate::note(&format!(
            "youtube: {name}'s link was refused with {status}, {files} of {REFUSALS_TO_DEMOTE} files: this song goes to \
             another answer, {name} is still asked for the next"
        ));
        return;
    }
    down.push(name);
    drop(down);
    for s in (0..SLOTS).filter(|&s| at(s).0.name == name) {
        FAILS[s].fetch_max(GIVE_UP, std::sync::atomic::Ordering::Relaxed);
    }
    {
        let mut agents = FILES_REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for c in PLAYER_CLIENTS.iter().chain(SIGNED_CLIENTS.iter()).filter(|c| c.name == name && !c.agent.is_empty()) {
            if !agents.iter().any(|a| a == c.agent) {
                agents.push(c.agent.to_owned());
            }
        }
    }
    crate::note(&format!(
        "youtube: {name}'s links were refused with {status} for {files} files in {} minutes: asked last for the session",
        REFUSALS_FOR.as_secs() / 60
    ));
    // Remembered between runs too, by name: WEB_REMIX has no agent of its own, so the next session asked it first
    // again, as the one that last gave a song, and its link was refused 98 kB in.
    let now = unix_now();
    learn(|l| {
        for s in (0..SLOTS).filter(|&s| at(s).0.name == name) {
            l.refused[s] = now;
            if l.won == Some(s) {
                l.won = None;
            }
        }
    });
}

/// The client a refused link came from, when the refusal is one that holds for its every link.
fn refused_client(url: &str, status: u16) -> Option<&str> {
    (status == 403).then(|| param(url, "c")).flatten().filter(|c| !c.is_empty())
}

fn failing(c: &Client, signed: bool) {
    if let Some(s) = slot(c, signed)
        && FAILS[s].load(std::sync::atomic::Ordering::Relaxed) < u8::MAX
    {
        FAILS[s].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Every client's answer for the songs lately asked for, the video and the agent it is asked with: a link
/// refused is carried on at once from another client's of the same file, nobody asked again.
static SPARES: Mutex<Vec<Spare>> = Mutex::new(Vec::new());
/// One spare: the video, the agent asked with, the formats answered and when.
type Spare = (String, &'static str, Vec<Format>, Instant);
/// How many answers are kept as spares, and for how long: a link runs out in hours, a song is heard in minutes.
const SPARES_KEPT: usize = 24;
const SPARE_FOR: Duration = Duration::from_secs(30 * 60);

fn keep_spare(video: &str, agent: &'static str, formats: &[Format]) {
    let mut all = SPARES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|(v, a, _, at)| !(v == video && *a == agent) && at.elapsed() < SPARE_FOR);
    all.push((video.to_owned(), agent, formats.to_vec(), Instant::now()));
    let over = all.len().saturating_sub(SPARES_KEPT);
    all.drain(..over);
}

/// How long an answer is taken again for the same video rather than asked anew.
const ANSWER_AGAIN: Duration = Duration::from_secs(120);

/// The answer `agent`'s client gave for `video` within [`ANSWER_AGAIN`], its links still open.
fn recent_answer(video: &str, agent: &str) -> Option<Vec<Format>> {
    let all = SPARES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (_, _, formats, _) =
        all.iter().rev().find(|(v, a, _, at)| v == video && *a == agent && at.elapsed() < ANSWER_AGAIN)?;
    formats.iter().all(|f| expires(&f.url).is_none_or(|t| t > Instant::now())).then(|| formats.clone())
}

fn drop_spare(video: &str, agent: &str) {
    SPARES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(v, a, ..)| !(v == video && *a == agent));
}

/// For a tap, the first asks moved so that two clients asked with no advert ahead are among them, given up on
/// or not; the count of first asks.
fn tap_asks(l: &Learned, slots: &mut Vec<usize>, first: usize, now: u64) -> usize {
    let free = advert_free(l, now);
    let no_advert = |s: usize| free.contains(&at(s).0.name) && !reloads(at(s).0);
    let mut first = first.min(slots.len());
    while slots[..first].iter().filter(|&&s| no_advert(s)).count() < 2 {
        let Some(found) = slots[first..].iter().position(|&s| no_advert(s)) else { break };
        let s = slots.remove(first + found);
        slots.insert(first, s);
        first += 1;
    }
    first
}

/// Another link to the file of `total` bytes `url` is for: on another server the link names, else another
/// client's of the same length that needs nothing unlocked.
fn front_elsewhere(video: &str, url: &str, ua: &'static str, total: u64) -> Option<(String, &'static str)> {
    if let Some(other) = elsewhere(url).into_iter().find(|u| !crate::http::unreached(u)) {
        return Some((other, ua));
    }
    let all = SPARES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let itag = param(url, "itag");
    all.iter().filter(|(v, a, _, at)| v == video && *a != ua && at.elapsed() < SPARE_FOR).find_map(|(_, a, f, _)| {
        let g = f.iter().find(|g| {
            !g.pieces
                && g.sig.is_none()
                && g.size == Some(total)
                && param(&g.url, "itag") == itag
                && !crate::http::unreached(&g.url)
        })?;
        Some((g.url.clone(), *a))
    })
}

/// Whether another client than `ua` has answered for `video` with a file of any kind: refused part way, its file
/// is taken from the start rather than a link to the same file waited for. The front is a few hundred kB; the wait
/// for a same file link was 3.4 s in the owner's log, the other client's answer in hand all along.
fn other_answer_in(all: &[Spare], video: &str, ua: &str) -> bool {
    all.iter().any(|(v, a, formats, at)| {
        v == video && *a != ua && at.elapsed() < SPARE_FOR && formats.iter().any(|g| !g.pieces)
    })
}

fn other_answer(video: &str, ua: &str) -> bool {
    other_answer_in(&SPARES.lock().unwrap_or_else(std::sync::PoisonError::into_inner), video, ua)
}

/// Another client's link to the same file of `video` as `f`, asked with an agent not `ua`: same format, same
/// length, open now.
fn spare_for(video: &str, ua: &str, f: &Format) -> Vec<(&'static str, Format)> {
    let all = SPARES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let itag = param(&f.url, "itag");
    all.iter()
        .rev()
        .filter(|(v, a, _, at)| v == video && *a != ua && at.elapsed() < SPARE_FOR)
        .filter_map(|(_, a, formats, _)| {
            let same = formats
                .iter()
                .find(|g| !g.pieces && g.ready.is_none() && g.size == f.size && param(&g.url, "itag") == itag);
            same.map(|g| (*a, g.clone()))
        })
        .collect()
}

/// The agents of the clients whose files were refused midway this session, their first bytes handed out and
/// the rest not: their stream of pieces is taken before their files from then on, and no picture from a file.
static FILES_REFUSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn files_refused(agent: &str) -> bool {
    FILES_REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|a| a == agent)
}

/// Notes that the client of `agent` had its file at `url` refused midway: counted as a link refused is.
pub fn note_files_refused(agent: &str, url: &str) {
    let Some(c) = PLAYER_CLIENTS.iter().chain(SIGNED_CLIENTS.iter()).find(|c| !agent.is_empty() && c.agent == agent)
    else {
        return;
    };
    refused_for(c.name, param(url, "id").unwrap_or(url), 403);
}

/// Clients asked as a visitor of their own: one visitor shared by every client raised its bot score. Those
/// sent a token keep the session's, the visitor their tokens are bound to.
fn own_visitor(c: &Client) -> bool {
    matches!(c.name, "VISIONOS" | "IOS_PRODUCER" | "ANDROID_VR")
}

/// How long a client's own visitor ID is kept before a new one is asked for.
const VISITOR_LIFE: u64 = 30 * 24 * 3600;
static VISITORS_AT: OnceLock<PathBuf> = OnceLock::new();
/// Each client's own visitor ID and when it was had, in seconds, by name and version; kept on disk.
static VISITORS: Mutex<Option<std::collections::HashMap<String, (String, u64)>>> = Mutex::new(None);

fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn visitor_key(c: &Client) -> String {
    format!("{} {}", c.name, c.version)
}

/// Runs `f` on the clients' visitor IDs, read from disk the first time; with `save`, written back after.
fn with_visitors<T>(save: bool, f: impl FnOnce(&mut std::collections::HashMap<String, (String, u64)>) -> T) -> T {
    let mut g = VISITORS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let m = g.get_or_insert_with(|| {
        let text = VISITORS_AT.get().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        text.lines()
            .filter_map(|l| {
                let mut it = l.split('\t');
                Some((it.next()?.to_owned(), (it.next()?.to_owned(), it.next()?.parse().ok()?)))
            })
            .collect()
    });
    let out = f(m);
    if save && let Some(p) = VISITORS_AT.get() {
        let text: String = m.iter().map(|(k, (v, at))| format!("{k}\t{v}\t{at}\n")).collect();
        let _ = std::fs::write(p, text);
    }
    out
}

/// The client's own visitor ID while it is under [`VISITOR_LIFE`] old.
fn kept_visitor(c: &Client) -> Option<String> {
    let now = now_s();
    with_visitors(false, |m| {
        m.get(&visitor_key(c)).filter(|(_, at)| now.saturating_sub(*at) < VISITOR_LIFE).map(|v| v.0.clone())
    })
}

fn keep_visitor(c: &Client, v: &str) {
    with_visitors(true, |m| m.insert(visitor_key(c), (v.to_owned(), now_s())));
}

/// Forgets a client's own visitor ID once it was called a bot, so its next ask gets a new one. A visitor under
/// [`VISITOR_MIN_AGE`] old is kept: a new one called a bot means the network is suspected, not the visitor, and
/// a new visitor per song only raises the score.
fn forget_visitor(c: &Client) {
    let now = now_s();
    with_visitors(true, |m| {
        if m.get(&visitor_key(c)).is_some_and(|(_, at)| now.saturating_sub(*at) >= VISITOR_MIN_AGE) {
            m.remove(&visitor_key(c));
        }
    });
}

/// The least age of a visitor ID before a bot check replaces it.
const VISITOR_MIN_AGE: u64 = 60;

/// Who to ask for audio, in order.
pub const PLAYER_CLIENTS: [Client; 13] = [
    // A Samsung TV: the first choice while signed out; its links need the player script.
    Client {
        make: "Samsung",
        model: "UKS9800",
        os: "Tizen",
        os_version: "2.4.0",
        js: true,
        ..client(
            "TVHTML5",
            "5.20260707",
            "7",
            "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1",
        )
    },
    VISION,
    // The television asks with the player script's stamp, as the Samsung does: without it YouTube answers that
    // the page needs to be reloaded.
    Client {
        js: true,
        ..client(
            "TVHTML5",
            "7.20261007.13.00",
            "7",
            "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/25.lts.30.1034943-gold (unlike Gecko), Unknown_TV_Unknown_0/Unknown (Unknown, Unknown)",
        )
    },
    Client { js: true, ..client("TVHTML5", "5.20260707", "7", "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version") },
    // The Samsung at the 2015 version, after Morphe: still handed plain DASH files where the newer ones get SABR.
    Client {
        make: "Samsung",
        model: "SmartTV",
        os: "Tizen",
        os_version: "2.4.0",
        js: true,
        ..client(
            "TVHTML5",
            "5.20150304",
            "7",
            "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1",
        )
    },
    Client {
        make: "Apple",
        model: "iPhone16,2",
        os: "iPhone",
        os_version: "18.3.2.22D82",
        ..client("IOS", "21.26.4", "5", "com.google.ios.youtube/21.26.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)")
    },
    Client {
        sdk: 30,
        os: "Android",
        os_version: "11",
        ..client("ANDROID", "21.26.364", "3", "com.google.android.youtube/21.26.364 (Linux; U; Android 11) gzip")
    },
    PLAYSTATION,
    MOBILE,
    MUSIC,
    // A Wii U at the current television version: SABR, but no token. "WiiU" has no space, or YouTube reads it as a
    // Wii and asks for one.
    Client {
        make: "Nintendo",
        model: "Wii U",
        os: "Nintendo WiiU",
        js: true,
        ..client(
            "TVHTML5",
            "7.20261007.13.00",
            "7",
            "Mozilla/5.0 (Nintendo WiiU) AppleWebKit/534.52 (KHTML, like Gecko) NX/2.1.0.8.23 NintendoBrowser/1.1.0.7579.EU",
        )
    },
    // YouTube's producer app, after yt-dlp: no token nor player script, H.264 and AAC only, last of all.
    Client {
        make: "Apple",
        model: "iPhone16,2",
        os: "iPhone",
        os_version: "18.3.2.22D82",
        ..client(
            "IOS_PRODUCER",
            "0.147.945",
            "92",
            "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        )
    },
    // The headset as yt-dlp asks by default, a newer model with a Mac browser's agent: after every other.
    Client {
        make: "Apple",
        model: "RealityDevice17,1",
        os: "visionOS",
        os_version: "26.5.23O471",
        ..client(
            "VISIONOS",
            "1.02",
            "101",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        )
    },
];

/// Needs no player script: its links carry no signature to solve. Model, version and agent are those of one app
/// build, as the app sends them: a headset's model with a Mac browser's agent looked made up.
const VISION: Client = Client {
    make: "Apple",
    model: "RealityDevice14,1",
    os: "visionOS",
    os_version: "26.6.1",
    ..client(
        "VISIONOS",
        "1.02",
        "101",
        "com.google.visionosyoutube/1.02 (RealityDevice14,1; U; CPU visionOS 26_6_1 like Mac OS X; en_US) gzip",
    )
};

/// YouTube's site on a tablet: with the music page, the client asked without an advert ahead.
const MOBILE: Client = Client {
    js: true,
    ad_free: true,
    ..client(
        "MWEB",
        "2.20261110.07.00",
        "2",
        "Mozilla/5.0 (iPad; CPU OS 16_7_10 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/16.6 Mobile/15E148 Safari/604.1,gzip(gfe)",
    )
};

/// Who to ask as a signed in account, in order: the television, whose files need no token, the browser that is
/// given a stream of pieces, and YouTube Music's own page, the one that lists a paid account's 256 kbit/s streams.
pub const SIGNED_CLIENTS: [Client; 3] = [
    PLAYER_CLIENTS[0],
    Client {
        js: true,
        ..client(
            "WEB_EMBEDDED_PLAYER",
            "2.20260708.00.00",
            "56",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/15.5 Safari/605.1.15,gzip(gfe)",
        )
    },
    MUSIC,
];

/// YouTube Music's page: the client a paid account is handed its fullest streams by.
const MUSIC: Client = Client {
    js: true,
    ad_free: true,
    ..client(
        "WEB_REMIX",
        "1.20260708.01.00",
        "67",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
    )
};

/// Who to ask for searches, in order.
pub const SEARCH_CLIENTS: [Client; 3] = [
    VR,
    PLAYSTATION,
    client(
        "WEB",
        "2.20260708.00.00",
        "1",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
    ),
];

pub const PIPED: [&str; 2] = ["https://api.piped.private.coffee", "https://pipedapi.ducks.party"];

/// How long after a song came as AAC its opus is fetched for the next play: once the deck has opened the file,
/// not a minute later, when the song may be played again already.
const UPGRADE_AFTER: Duration = Duration::from_secs(3);
/// How long the servers holding a file are given to send its first byte before the next answer is taken.
const FIRST_BYTE: Duration = Duration::from_millis(1500);
/// Loads under way: a kept file is fetched again at the best quality only once there are none.
static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Held by the one kept file fetched again at a time.
static UPGRADING: Mutex<()> = Mutex::new(());
/// When a kept song was last fetched again at the best quality.
static LAST_UPGRADE: Mutex<Option<Instant>> = Mutex::new(None);
/// The least time between two such fetches, and how long one waits for its turn before it is dropped for the run.
const UPGRADE_GAP: Duration = Duration::from_secs(4 * 60);
const UPGRADE_GIVES_UP: Duration = Duration::from_secs(45 * 60);
/// Whether the app is idle and cool enough for work nobody waits on, set by the app.
static IDLE: OnceLock<fn() -> bool> = OnceLock::new();

/// Where a kept song's fetch at the best quality asks whether the phone is idle and cool.
pub fn on_idle(idle: fn() -> bool) {
    let _ = IDLE.set(idle);
}

/// Whether a fetch at the best quality may go now: idle, and the last one at least [`UPGRADE_GAP`] ago.
fn upgrade_due(last: Option<Instant>, now: Instant, idle: bool) -> bool {
    idle && last.is_none_or(|t| now.saturating_duration_since(t) >= UPGRADE_GAP)
}

/// A load counted in [`LOADS`] while it lasts.
struct Loading;

impl Loading {
    fn new() -> Self {
        LOADS.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self
    }
}

impl Drop for Loading {
    fn drop(&mut self) {
        LOADS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// A file's link that worked, kept for the video until it runs out.
#[derive(Clone, Debug)]
struct Link {
    url: String,
    ua: &'static str,
    ext: &'static str,
    size: Option<u64>,
    until: Instant,
    /// When the link starts to be answered, for one kept while its advert ahead still runs.
    ready: Option<Instant>,
}

/// The value of `key` in a link's query.
fn param<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    url.split_once('?')?.1.split('&').find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
}

/// When a link runs out, by its `expire` parameter, a minute early; None where it does not say.
fn expires(url: &str) -> Option<Instant> {
    let query = url.split_once('?')?.1;
    let at: u64 = query.split('&').find_map(|p| p.strip_prefix("expire="))?.parse().ok()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(Instant::now() + Duration::from_secs(at.checked_sub(now)?.checked_sub(60)?))
}
/// Whose ask it is, in the order asks are served: the song a deck waits for, a song got ahead of its turn, a
/// video's picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Ask {
    #[default]
    Wanted,
    Ahead,
    Picture,
}

thread_local! {
    /// Set while a song is got ahead of its turn on this thread: see [`ahead`].
    static AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f` as the getting of a song ahead of its turn: its asks wait behind those of a song a deck waits for.
pub fn ahead<T>(f: impl FnOnce() -> T) -> T {
    let before = AHEAD.with(|a| a.replace(true));
    let out = f();
    AHEAD.with(|a| a.set(before));
    out
}

/// How long an ask waits after `sent` from `now`: a song's waits on no later kind's ask; a picture's clients race at
/// once, spaced only behind a song's ask still to go out. None goes past the burst in a [`WINDOW`].
fn wait_for(sent: &VecDeque<(Instant, Ask)>, mine: Ask, now: Instant, jitter: Duration) -> Duration {
    // A picture's ask, the video of the song playing or next, waits for no song got ahead: only for the one a
    // deck waits for, and for the window's burst less the asks of songs got ahead.
    let counts = |ask: Ask| if mine == Ask::Picture { ask != Ask::Ahead } else { ask <= mine };
    let mut counted: Vec<Instant> = sent.iter().filter(|(_, ask)| counts(*ask)).map(|(t, _)| *t).collect();
    counted.sort();
    let after_last = if mine == Ask::Picture {
        let pending = sent.iter().filter(|(t, ask)| *ask == Ask::Wanted && *t > now).map(|(t, _)| *t).max();
        pending.map_or(Duration::ZERO, |t| (t + jitter).saturating_duration_since(now))
    } else if mine == Ask::Wanted {
        // A song a deck waits for is never spaced: queued behind its own race, a tap waited seconds on the pacing
        // alone. Only the burst holds it back.
        Duration::ZERO
    } else {
        counted.last().map_or(Duration::ZERO, |t| (*t + jitter).saturating_duration_since(now))
    };
    let after_burst = match counted.len().checked_sub(BURST) {
        Some(i) => (counted[i] + WINDOW).saturating_duration_since(now),
        None => Duration::ZERO,
    };
    after_last.max(after_burst)
}

/// When a playlist's link runs out, by the `expire` it carries in its path, a minute early.
fn list_expires(url: &str) -> Option<Instant> {
    let at: u64 = url.split_once("/expire/")?.1.split('/').next()?.parse().ok()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(Instant::now() + Duration::from_secs(at.checked_sub(now)?.checked_sub(60)?))
}
/// How long a playlist whose link does not say when it runs out is read again without asking.
const LIST_KEPT: Duration = Duration::from_secs(20 * 60);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest a search goes on asking one client after another: one whole ask and its ask again on a new
/// connection. Each ask is given what a player ask is ([`SEARCH_TIMEOUT`]): on a slow network the phone's player
/// asks answered in 5 to 6 s while every search, cut off at 4 s, stalled for good.
const SEARCH_BUDGET: Duration = Duration::from_secs(2 * SEARCH_TIMEOUT.as_secs());
const PIPED_TIMEOUT: Duration = Duration::from_secs(6);
const MIN_GAP: Duration = Duration::from_millis(200);
const MAX_GAP: Duration = Duration::from_millis(500);
const WINDOW: Duration = Duration::from_secs(10);
/// Asks in a [`WINDOW`]: a song and the one fetched ahead each race three clients for sound and for picture,
/// with a search and captions besides, and none of that is to wait seconds for a slot.
const BURST: usize = 24;
/// The longest an ask for a song got ahead may be held by the pacing: held longer, it is let go, not queued.
/// Queued, each held ask had its race ask another client, held too, and the backlog grew to 35 s.
const AHEAD_HOLD: Duration = Duration::from_millis(300);
/// Clients asked at most for a song got ahead: one answering well is enough, and a tap asks afresh anyway.
const AHEAD_ASKS: usize = 3;
/// Why an ask for a song got ahead was let go by the pacing.
const LET_GO: &str = "let go: the pacing would hold it";

/// Whether `e` says the pacing let a song got ahead go: no failure, only "not now".
pub fn let_go(e: &Error) -> bool {
    matches!(e, Error::Refused(why) if why.starts_with(LET_GO))
}

/// Whether an ask of `ask`'s kind held `wait` by the pacing is let go instead: those of songs got ahead.
/// None is asked ahead while a deck's song is still coming (`loads`).
fn lets_go(ask: Ask, wait: Duration, loads: bool) -> bool {
    ask == Ask::Ahead && (loads || wait > AHEAD_HOLD)
}

/// The asks of one song's race: how many have gone past the pacing, and when the last did. A client's hedge
/// counts from then, not from when its ask was queued.
#[derive(Debug, Default)]
struct Race {
    out: std::sync::atomic::AtomicUsize,
    last: Mutex<Option<Instant>>,
}

impl Race {
    fn went(&self) {
        *self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
        self.out.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }

    fn out(&self) -> usize {
        self.out.load(std::sync::atomic::Ordering::Acquire)
    }

    /// How long since the last ask went out; none before any has.
    fn since(&self) -> Option<Duration> {
        self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).map(|t| t.elapsed())
    }
}

/// Whether the next client of a race is asked too: none of the `sent` asks is still held by the pacing, the
/// last went out a [`HEDGE`] ago, and fewer than two are still to answer.
fn hedges(sent: usize, back: usize, out: usize, since: Option<Duration>) -> bool {
    out >= sent && sent.saturating_sub(back) < 2 && since.is_some_and(|s| s >= HEDGE)
}

/// How long until a race's hedge is due, counted from when its last ask went out; a moment while one is held.
fn hedge_left(race: &Race) -> Duration {
    race.since().map_or(HEDGE, |s| HEDGE.saturating_sub(s)).max(Duration::from_millis(50))
}

/// How many more clients a song asks on after an answer of no use: two at a time, at most three still to answer.
fn asks_on(sent: usize, back: usize) -> usize {
    2.min(3usize.saturating_sub(sent.saturating_sub(back)))
}

thread_local! {
    /// The race the ask on this thread belongs to: told when the ask goes past the pacing.
    static RACE: std::cell::RefCell<Option<Arc<Race>>> = const { std::cell::RefCell::new(None) };
}

/// Loads under way: songs got ahead wait while any is.
pub fn loading() -> bool {
    LOADS.load(std::sync::atomic::Ordering::Acquire) > 0
}

/// Whether this thread gets a song ahead of its turn: see [`ahead`].
pub fn is_ahead() -> bool {
    AHEAD.with(std::cell::Cell::get)
}
const REST_FIRST: Duration = Duration::from_secs(30);
const REST_MAX: Duration = Duration::from_secs(600);
/// Files this big or bigger are downloaded as parallel ranges.
pub const CHUNKS: u64 = 16;
const RESULTS: usize = 60;

/// One page of search results and the token for the next page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub more: Option<String>,
}

/// A video's picture to read as it plays.
#[derive(Clone, Debug)]
pub enum Picture {
    /// One file, read by ranges.
    File(crate::http::Remote),
    /// A playlist of short pieces.
    Pieces(crate::hls::Pieces),
}

/// An audio file a client offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Format {
    pub url: String,
    /// A scrambled signature and the parameter it goes in, still to unlock.
    pub sig: Option<(String, String)>,
    pub m4a: bool,
    pub bitrate: u64,
    /// Samples a second of the sound, 0 when the listing does not say.
    pub hz: u32,
    /// The codec the listing names, as `opus` or `mp4a.40.2`.
    pub codec: String,
    /// A thin stream: HE-AAC, the ultralow ones, below 44.1 kHz or with its loudness squashed.
    pub low: bool,
    /// Bytes, when the listing says.
    pub size: Option<u64>,
    /// The link is of a playlist of short pieces, not of one file.
    pub pieces: bool,
    /// When the link starts to be answered: not before the advert ahead of the video would have played.
    pub ready: Option<Instant>,
    /// Lines of picture for a stream of the video alone, none for sound.
    pub height: u32,
    /// Its picture runs at more than 30 frames a second.
    pub fast: bool,
}

impl Format {
    pub fn ext(&self) -> &'static str {
        match (self.height > 0, self.m4a) {
            (true, true) => "mp4",
            (_, true) => "m4a",
            _ => "webm",
        }
    }
}

#[derive(Debug, Default)]
struct Pacing {
    /// When each ask of the last [`WINDOW`] went or will go, and whose it was.
    sent: VecDeque<(Instant, Ask)>,
    rest_until: Option<Instant>,
    rest: Duration,
    visitor: String,
    /// Searches answered only as a new visitor: the session's visitor ID was refused them.
    search_bare: bool,
}

/// A YouTube session: pacing, bot backoff and the visitor ID, shared by all calls.
/// A copy shares all of it, for a thread that asks on after the call that started it has what it came for.
#[derive(Clone, Debug, Default)]
pub struct YouTube {
    state: Arc<Mutex<Pacing>>,
    /// The cookies of the account that asks for what nobody is given, when one is signed in.
    account: Arc<Mutex<String>>,
    /// The file links that worked, by video, until they run out: a video got again asks nobody.
    links: Arc<Mutex<std::collections::HashMap<String, Link>>>,
    /// The playlists of pieces a video's picture came from, by video, until they run out: a sharper picture of
    /// the same video is read from the same playlist, and no client is asked again.
    masters: Arc<Mutex<std::collections::HashMap<String, Link>>>,
    /// Asks for a video's picture: they wait behind every song's ask, and a song's ask never waits for them.
    behind: bool,
    /// Asks for a song got ahead of its turn: they wait behind those of a song a deck waits for.
    early: bool,
    /// Asks sent as a new visitor: no visitor ID, so one the session's ID was refused for is asked afresh.
    bare: bool,
    /// Asks sent on a new connection, none kept: one that stalled on a kept connection is asked so once more.
    fresh: bool,
    /// Region for searches, two letters ("US", "GR").
    pub region: String,
}

/// The clients called a bot this launch even with a fresh token; `mark` adds `name`. Whether it is one of them.
fn botted(name: &'static str, mark: bool) -> bool {
    static BOTTED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut b = BOTTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if mark && !b.contains(&name) {
        b.push(name);
    }
    b.contains(&name)
}

/// Whether a client answered `video` with a stream in the last minute; `mark` says one just did.
fn answered(video: &str, mark: bool) -> bool {
    static ANSWERED: std::sync::Mutex<Vec<(String, Instant)>> = std::sync::Mutex::new(Vec::new());
    let mut a = ANSWERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    a.retain(|(_, at)| at.elapsed() < Duration::from_secs(60));
    if mark && !a.iter().any(|(v, _)| v == video) {
        a.push((video.to_owned(), Instant::now()));
    }
    a.iter().any(|(v, _)| v == video)
}

/// A token minted for `video` in the last minute, else one minted now by `mint`: one a video, not one a client.
fn fresh_token(
    video: &str,
    mint: impl FnOnce() -> std::result::Result<PoTokens, String>,
) -> std::result::Result<PoTokens, String> {
    static MINTED: std::sync::Mutex<Option<(String, Instant, PoTokens)>> = std::sync::Mutex::new(None);
    let mut m = MINTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((v, at, t)) = m.as_ref()
        && v == video
        && at.elapsed() < Duration::from_secs(60)
    {
        return Ok(t.clone());
    }
    let t = mint()?;
    *m = Some((video.to_owned(), Instant::now(), t.clone()));
    Ok(t)
}

/// Tokens minted on the device that let token-gated clients play a video.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoTokens {
    pub player: String,
    pub streaming: String,
    pub visitor: String,
}

/// Mints tokens for (video, visitor ID); the platform layer installs it. With `anew`, none kept is handed back:
/// the attestation is run again, as one the server refused would only be refused again.
pub type PoTokenSource = fn(&str, &str, bool) -> std::result::Result<PoTokens, String>;

static PO_TOKEN_SOURCE: OnceLock<PoTokenSource> = OnceLock::new();

pub fn set_po_token_source(f: PoTokenSource) {
    let _ = PO_TOKEN_SOURCE.set(f);
}

/// Gives an access token of the account signed in as the Android app does, or none; the app layer installs it.
pub type BearerSource = fn() -> Option<String>;

static BEARER_SOURCE: OnceLock<BearerSource> = OnceLock::new();

/// The Android client then asks signed in with the token, the others with the cookies as before.
pub fn set_bearer_source(f: BearerSource) {
    let _ = BEARER_SOURCE.set(f);
}

/// A codec a video's picture comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    Av1,
    Vp9,
    H264,
}

impl VideoCodec {
    /// The codec of a stream's MIME type or codec string, if it is one of ours.
    pub fn of(mime: &str) -> Option<Self> {
        let m = mime.to_ascii_lowercase();
        if m.contains("av01") {
            Some(Self::Av1)
        } else if m.contains("vp9") || m.contains("vp09") {
            Some(Self::Vp9)
        } else if m.contains("avc") {
            Some(Self::H264)
        } else {
            None
        }
    }
}

/// The picture codecs this device decodes, best first; the platform layer installs it, asked at the first video.
pub type VideoCodecSource = fn() -> Vec<VideoCodec>;

static VIDEO_CODEC_SOURCE: OnceLock<VideoCodecSource> = OnceLock::new();
/// Codecs whose decoder failed this run: never asked again till the app starts anew.
static VIDEO_CODECS_DROPPED: Mutex<Vec<VideoCodec>> = Mutex::new(Vec::new());

pub fn set_video_codec_source(f: VideoCodecSource) {
    let _ = VIDEO_CODEC_SOURCE.set(f);
}

/// Stops asking for `codec` this run, its decoder having failed.
pub fn drop_video_codec(codec: VideoCodec) {
    let mut d = VIDEO_CODECS_DROPPED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !d.contains(&codec) {
        d.push(codec);
    }
}

/// The codecs pictures are asked in, best first: the device's, less those failed this run.
pub fn video_codecs() -> Vec<VideoCodec> {
    let all =
        VIDEO_CODEC_SOURCE.get().map_or_else(|| vec![VideoCodec::Vp9, VideoCodec::H264, VideoCodec::Av1], |f| f());
    let d = VIDEO_CODECS_DROPPED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    all.into_iter().filter(|c| !d.contains(c)).collect()
}

/// The longest a front got ahead waits for its link's advert.
const FRONT_WAIT_MAX: Duration = Duration::from_secs(20);

/// How long a front got ahead waits for a link `ready` at that time: nothing for one ready now, none at all for
/// one further off than [`FRONT_WAIT_MAX`].
fn front_wait(ready: Option<Instant>, now: Instant) -> Option<Duration> {
    let left = ready.map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
    (left <= FRONT_WAIT_MAX).then_some(left)
}

/// The songs whose link or file is being got, so the same song is never asked for twice at once.
static FLIGHTS: crate::flight::Flights = crate::flight::Flights::new();
/// The longest a fetch waits for the same song's under way.
const JOIN_MOST: Duration = Duration::from_secs(20);

/// Gets what a download needs ready while the DJ is still choosing: the player script and the tokens' page.
pub fn warm(visitor: &str) {
    static ONCE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    {
        let mut at = ONCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if at.is_some_and(|t| t.elapsed() < Duration::from_secs(15 * 60)) {
            return;
        }
        *at = Some(Instant::now());
    }
    let visitor = visitor.to_owned();
    std::thread::spawn(|| {
        let _ = crate::cipher::load();
    });
    if let Some(source) = PO_TOKEN_SOURCE.get() {
        std::thread::spawn(move || {
            let _ = source("", &visitor, false);
        });
    }
}

impl YouTube {
    pub fn new(region: &str, visitor: &str) -> Self {
        let s = Self { region: region.to_string(), ..Self::default() };
        let _ = crate::http::LINK_REFUSED.set(link_refused);
        s.lock().visitor = visitor.to_string();
        s
    }

    /// The account to ask for a download as where asking as nobody is refused; none leaves it at that.
    pub fn sign(&self, cookies: &str) {
        let mut account = self.account.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *account != cookies {
            *account = cookies.to_string();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pacing> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The visitor ID to keep for the next start.
    pub fn visitor(&self) -> String {
        self.lock().visitor.clone()
    }

    /// Whether InnerTube is resting after a bot flag.
    pub fn resting(&self) -> bool {
        self.lock().rest_until.is_some_and(|t| t > Instant::now())
    }

    /// The same session, its asks for a video's picture: those wait behind the songs' asks, never before them.
    pub fn behind(&self) -> Self {
        Self { behind: true, ..self.clone() }
    }

    /// Waits for a slot: `MIN_GAP` to `MAX_GAP` after the last request, at most `BURST` in a `WINDOW`.
    fn pace(&self) -> Result<()> {
        let ask = match (self.behind, self.early || is_ahead()) {
            (true, _) => Ask::Picture,
            (_, true) => Ask::Ahead,
            _ => Ask::Wanted,
        };
        let wait = {
            let mut p = self.lock();
            let now = Instant::now();
            p.sent.retain(|(t, _)| t.checked_add(WINDOW).is_some_and(|end| end >= now));
            let jitter = MIN_GAP + (MAX_GAP - MIN_GAP).mul_f64(jitter());
            let wait = wait_for(&p.sent, ask, now, jitter);
            if lets_go(ask, wait, loading()) {
                return Err(Error::Refused(LET_GO.into()));
            }
            p.sent.push_back((now + wait, ask));
            wait
        };
        if wait >= Duration::from_secs(1) {
            let whose = match ask {
                Ask::Picture => " (a video's ask, behind the songs')",
                Ask::Ahead => " (a song got ahead, behind the one a deck waits for)",
                Ask::Wanted => "",
            };
            crate::note(&format!("youtube: {} ms held back by the pacing of asks{whose}", wait.as_millis()));
        }
        std::thread::sleep(wait);
        RACE.with(|r| {
            if let Some(r) = r.borrow().as_ref() {
                r.went();
            }
        });
        Ok(())
    }

    fn flag(&self) {
        let mut p = self.lock();
        p.rest = if p.rest.is_zero() { REST_FIRST } else { (p.rest * 2).min(REST_MAX) };
        p.rest_until = Some(Instant::now() + p.rest);
    }

    #[cfg(test)]
    fn context(&self, c: &Client) -> Value {
        let visitor = if self.bare { String::new() } else { self.visitor() };
        self.context_with(c, &visitor)
    }

    fn context_with(&self, c: &Client, visitor: &str) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("clientName".into(), c.name.into());
        m.insert("clientVersion".into(), c.version.into());
        m.insert("hl".into(), "en".into());
        m.insert("gl".into(), if self.region.is_empty() { "US" } else { &self.region }.into());
        for (k, v) in [
            ("userAgent", c.agent),
            ("deviceMake", c.make),
            ("deviceModel", c.model),
            ("osName", c.os),
            ("osVersion", c.os_version),
        ] {
            if !v.is_empty() {
                m.insert(k.into(), v.into());
            }
        }
        if c.sdk > 0 {
            m.insert("androidSdkVersion".into(), c.sdk.into());
        }
        if !visitor.is_empty() {
            m.insert("visitorData".into(), visitor.into());
        }
        if c.name == "WEB_EMBEDDED_PLAYER" {
            // The player set in another site's page: it is told which, and any will do.
            return json!({ "client": m, "thirdParty": { "embedUrl": "https://www.reddit.com/" } });
        }
        json!({ "client": m })
    }

    fn post(&self, endpoint: &str, c: &Client, body: Value, timeout: Duration) -> Result<(u16, Value, String)> {
        self.post_as(endpoint, c, body, timeout, "")
    }

    /// Asks as `c`; with `cookies`, as the account they are of.
    /// One client's links for `video`, unlocked; Err with whether a bot check refused it.
    fn answer(
        &self,
        video: &str,
        c: &'static Client,
        signed: bool,
        tokens: Option<&PoTokens>,
        cookies: &str,
    ) -> std::result::Result<Vec<Format>, (Error, bool)> {
        // A client called a bot even with a fresh token is not asked again this launch: it would only be again.
        if !signed && botted(c.name, false) {
            return Err((Error::Refused(format!("{} was called a bot this launch; not asked again", c.name)), true));
        }
        let out = self.answer_with(video, c, signed, tokens, cookies);
        if out.as_ref().is_ok_and(|f| !f.is_empty()) {
            answered(video, true);
        }
        // Called a bot unsigned: a token minted afresh for the session's visitor, and the same client asked once
        // more, rather than falling through to a signed in client with an advert ahead. Not where another
        // client has answered the video already, and the token is minted once a video, not once a client.
        if !signed && matches!(out, Err((_, true))) && !answered(video, false) {
            let at = Instant::now();
            if let Ok(t) = fresh_token(video, || self.mint(video, true)) {
                let ms = at.elapsed().as_millis();
                crate::note(&format!("youtube {video} as {}: token minted afresh in {ms} ms, asked again", c.name));
                let again = self.answer_with(video, c, signed, Some(&t), cookies);
                if again.as_ref().is_ok_and(|f| !f.is_empty()) {
                    answered(video, true);
                } else if matches!(again, Err((_, true))) {
                    botted(c.name, true);
                }
                return again;
            }
        }
        out
    }

    fn answer_with(
        &self,
        video: &str,
        c: &'static Client,
        signed: bool,
        tokens: Option<&PoTokens>,
        cookies: &str,
    ) -> std::result::Result<Vec<Format>, (Error, bool)> {
        // The TV clients but the Samsung refuse a five digit stamp: the page needs to be reloaded, they say.
        let tcl = sts_v8(c);
        let sts = if c.js {
            let at = Instant::now();
            let p = crate::cipher::load_as(tcl).map_err(|e| (Error::Refused(format!("player script: {e}")), false))?;
            // Noted when it was fetched, not each time it is taken from memory.
            if at.elapsed() >= Duration::from_millis(20) {
                crate::note(&format!("youtube: player script in {} ms", at.elapsed().as_millis()));
            }
            Some(p.sts)
        } else {
            None
        };
        let mut body = player_body(video, sts, asks_ad_free(c, signed));
        if c.name == "WEB_EMBEDDED_PLAYER" {
            // The page a site sets the player in carries a mark the player sends back.
            let page = agent()
                .get(format!("https://www.youtube.com/embed/{video}"))
                .config()
                .timeout_global(Some(SEARCH_TIMEOUT))
                .build()
                .header("User-Agent", c.agent)
                .header("Referer", "https://www.reddit.com/")
                .header("Cookie", cookies);
            let text = read(page.call()).map(|r| r.1).unwrap_or_default();
            let mark = text.split_once("\"encryptedHostFlags\":\"").and_then(|(_, rest)| rest.split('"').next());
            if let Some(mark) = mark {
                body["playbackContext"]["contentPlaybackContext"]["encryptedHostFlags"] = mark.into();
            }
        }
        // A client asked as its own visitor is sent no token: the tokens are bound to the session's visitor.
        let tokens = tokens.filter(|_| !own_visitor(c));
        // YouTube Music binds its player's token to the visitor, as its files' token, not to the video.
        let player = tokens.map(|t| if c.name == "WEB_REMIX" { &t.streaming } else { &t.player });
        if let Some(t) = player.filter(|t| !t.is_empty()) {
            body["playbackContext"]["serviceIntegrityDimensions"] = json!({ "poToken": t });
        }
        let whose = if signed { cookies } else { "" };
        let (status, v, raw) = self.post_as("player", c, body, SEARCH_TIMEOUT, whose).map_err(|e| (e, false))?;
        // A bot check gates that client only; the next may still answer.
        if let Some(why) = bot_check(status, &v, &raw) {
            crate::note(&format!("youtube {video} as {}: {why}", who(c, signed)));
            if own_visitor(c) {
                forget_visitor(c);
            }
            return Err((Error::Refused(why), true));
        }
        let formats = player_formats(&v).and_then(|f| {
            if c.js {
                // One link that will not unlock leaves the others.
                let open: Vec<Format> = f.into_iter().filter_map(|f| unlocked(f, tcl).ok()).collect();
                if open.is_empty() {
                    Err(Error::Refused("The player script unlocked no link".into()))
                } else {
                    Ok(open)
                }
            } else {
                Ok(f.into_iter().filter(|f| f.sig.is_none()).collect())
            }
        });
        // An account's files take a streaming token bound to its session, the answer's datasync ID, as yt-dlp
        // mints it: the visitor's token on them was refused part way by every signed in client.
        let formats = match v["responseContext"]["mainAppWebResponseContext"]["datasyncId"].as_str() {
            Some(sync) if signed && !sync.is_empty() => formats.map(|f| account_token(f, sync, c.agent)),
            _ => formats,
        };
        if let Some(link) = caption_link(&v) {
            let link = caption_link_with(&link, tokens, c.name);
            CAPTION_LINKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(video.to_owned(), link);
        }
        formats.map_err(|e| (e, false))
    }

    fn post_as(
        &self,
        endpoint: &str,
        c: &Client,
        body: Value,
        timeout: Duration,
        cookies: &str,
    ) -> Result<(u16, Value, String)> {
        let visitor = self.visitor_for(c);
        self.post_raw(endpoint, c, body, timeout, cookies, &visitor)
    }

    /// The visitor ID `c` is asked as: its own for [`own_visitor`] clients, asked for once, else the session's.
    fn visitor_for(&self, c: &Client) -> String {
        if self.bare {
            return String::new();
        }
        if !own_visitor(c) {
            return self.visitor();
        }
        if let Some(v) = kept_visitor(c) {
            return v;
        }
        let at = Instant::now();
        let asked = self.post_raw("visitor_id", c, json!({}), Duration::from_secs(5), "", "");
        let got = kept_visitor(c);
        let why = asked.err().map_or_else(String::new, |e| format!(": {e}"));
        let had = if got.is_some() { "had" } else { "not had" };
        crate::note(&format!("youtube: {}'s own visitor ID {had} in {} ms{why}", c.name, at.elapsed().as_millis()));
        got.unwrap_or_default()
    }

    fn post_raw(
        &self,
        endpoint: &str,
        c: &Client,
        mut body: Value,
        timeout: Duration,
        cookies: &str,
        visitor: &str,
    ) -> Result<(u16, Value, String)> {
        self.pace()?;
        body["context"] = self.context_with(c, visitor);
        // YouTube Music's page asks of its own site, and an account's cookies are signed for it.
        let site = match c.name {
            "WEB_REMIX" => "https://music.youtube.com",
            "MWEB" => "https://m.youtube.com",
            _ => "https://www.youtube.com",
        };
        let mut req = (if self.fresh { fresh_agent() } else { agent() })
            .post(format!("{site}/youtubei/v1/{endpoint}"))
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Content-Type", "application/json")
            .header("User-Agent", c.agent)
            .header("X-YouTube-Client-Name", c.id)
            .header("X-YouTube-Client-Version", c.version)
            .header("Origin", site);
        let bearer = BEARER_SOURCE.get().filter(|_| !cookies.is_empty() && c.name == "ANDROID").and_then(|f| f());
        if let Some(token) = bearer {
            // The Android app's own sign-in: an access token from the lasting master token, not the cookies.
            req = req.header("Authorization", format!("Bearer {token}")).header("X-Goog-AuthUser", "0");
        } else if !cookies.is_empty() {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            req = req
                .header("Cookie", cookies)
                .header("Authorization", crate::ytmusic::signed(cookies, now, site))
                .header("X-Origin", site)
                .header("X-Goog-AuthUser", "0");
        } else if !visitor.is_empty() {
            req = req.header("X-Goog-Visitor-Id", visitor);
        }
        let (status, text) = read(req.send(body.to_string()))?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        // The visitor the tokens were minted for is kept: one taken from each answer changed it while other
        // clients were still being asked, and their files no longer matched the streaming token.
        let vd = v["responseContext"]["visitorData"].as_str().filter(|s| !s.is_empty());
        if let Some(vd) = vd.filter(|_| own_visitor(c) && !self.bare) {
            if visitor.is_empty() {
                keep_visitor(c, vd);
            }
        } else if let Some(vd) = vd {
            let mut state = self.lock();
            if state.visitor.is_empty() {
                state.visitor = vd.to_string();
            }
        }
        Ok((status, v, text))
    }

    /// Searches music videos; `more` continues a previous page.
    pub fn search(&self, query: &str, more: Option<&str>) -> Result<Page> {
        if !self.bare && self.lock().search_bare {
            return Self { bare: true, ..self.clone() }.search_once(query, more);
        }
        match self.search_once(query, more) {
            // Every client refused with 403: the session's visitor ID is refused searches from then on (the
            // phone's every search 403'd from 150 s on, for good). Asked once more as a new visitor, at once.
            Err(Error::Status(403)) if !self.bare => {
                crate::note("youtube: search refused with 403 by every client: asked again as a new visitor");
                let got = Self { bare: true, ..self.clone() }.search_once(query, more);
                if got.is_ok() {
                    self.lock().search_bare = true;
                }
                got
            }
            other => other,
        }
    }

    fn search_once(&self, query: &str, more: Option<&str>) -> Result<Page> {
        let mut last = Error::Refused("YouTube search failed".into());
        let mut answered = false;
        let began = Instant::now();
        // A client that refused the search outright (HTTP 403) refuses its second pass as well: not asked again.
        let mut refused: Vec<&str> = Vec::new();
        // A stall is asked again once on a new connection; a second stall means the network is not answering,
        // and every other client would stall the same way (the phone logged one stall line every 8 s for 140 s).
        let mut stalled = false;
        // Music videos first; when none, anything by those words (a song only up as a lyric video or a short).
        let tries = SEARCH_CLIENTS.iter().map(|c| (c, true)).chain(SEARCH_CLIENTS.iter().map(|c| (c, false)));
        for (c, videos) in tries.take(if more.is_some() { SEARCH_CLIENTS.len() } else { usize::MAX }) {
            if refused.contains(&c.name) {
                continue;
            }
            // Every client refusing, one after another, held a video's hunt 38 s: past this the search gives up.
            if began.elapsed() >= SEARCH_BUDGET {
                // Refusals stay refusals, so the search is asked again as a new visitor.
                if matches!(last, Error::Status(403)) {
                    break;
                }
                last = Error::Refused(format!("{last}, and no answer in {} ms", began.elapsed().as_millis()));
                break;
            }
            let body = match more {
                Some(token) => json!({ "continuation": token }),
                None if videos => json!({ "query": query, "params": "EgIQAQ==", "videoCategoryId": 10 }),
                None => json!({ "query": query }),
            };
            // One ask never runs past the search's budget.
            let left = SEARCH_BUDGET.saturating_sub(began.elapsed()).min(SEARCH_TIMEOUT);
            // An ask that stalls is mostly a kept connection gone dead: asked once more at once on a new one,
            // once per search. Another stall ends the search, logged once.
            let timed_out = |e: &Error| e.to_string().contains("timeout");
            let got = match self.post("search", c, body.clone(), left) {
                Err(e) if timed_out(&e) && !stalled => {
                    stalled = true;
                    let left = SEARCH_BUDGET.saturating_sub(began.elapsed()).min(SEARCH_TIMEOUT);
                    match (Self { fresh: true, ..self.clone() }).post("search", c, body, left) {
                        Err(again) if timed_out(&again) => {
                            crate::note(&format!(
                                "youtube: search by {} stalled ({e}), and again on a new connection: given up",
                                c.name
                            ));
                            last = again;
                            break;
                        }
                        got => got,
                    }
                }
                Err(e) if timed_out(&e) => {
                    last = e;
                    break;
                }
                got => got,
            };
            match got {
                Ok((200, v, _)) => {
                    let hits = parse_search(&v, RESULTS);
                    if !hits.is_empty() {
                        return Ok(Page { hits, more: continuation(&v) });
                    }
                    // Answered with a page of results holding nothing by those words: an empty page, not a
                    // fault. A reply with no results part at all is a refusal in disguise: the next client is asked.
                    if searched(&v) {
                        answered = true;
                    } else {
                        last = Error::Refused(format!("{} answered a search with no results part", c.name));
                    }
                }
                Ok((status, ..)) => {
                    if (400..500).contains(&status) {
                        refused.push(c.name);
                    }
                    last = Error::Status(status);
                }
                Err(e) => last = e,
            }
        }
        if answered {
            return Ok(Page { hits: Vec::new(), more: None });
        }
        Err(last)
    }

    /// A mix's tracklist from the video's watch page reply (chapters, else its description). None where the
    /// video has none; `length_s` 0 when not known. Logged once with where it came from.
    pub fn tracklist(&self, video: &str, length_s: u32) -> Result<Option<(Tracklist, Vec<Segment>)>> {
        if !valid_id(video) || self.resting() {
            return Ok(None);
        }
        let started = Instant::now();
        let body = json!({ "videoId": video, "contentCheckOk": true, "racyCheckOk": true });
        let c = &SEARCH_CLIENTS[0];
        let (status, v, raw) = self.post("next", c, body, SEARCH_TIMEOUT)?;
        if let Some(why) = bot_check(status, &v, &raw) {
            return Err(Error::Refused(why));
        }
        if status != 200 {
            return Err(Error::Status(status));
        }
        let mut found = mix_segments(&[&v], &[], length_s);
        if found.is_none() {
            found = self.commented(video, &v, length_s);
        }
        let ms = started.elapsed().as_millis();
        match &found {
            Some((from, s)) => {
                crate::note(&format!("mix {video}: {} segments from {} in {ms} ms", s.len(), from.word()))
            }
            None => {
                crate::note(&format!("mix {video}: no tracklist in its chapters, description or comments ({ms} ms)"))
            }
        }
        Ok(found)
    }

    /// The tracklist from the pinned comment or one of the most liked, asked only when the video names none.
    fn commented(&self, video: &str, next: &Value, length_s: u32) -> Option<(Tracklist, Vec<Segment>)> {
        let Some(token) = comments_token(next) else {
            // The apps' answer leaves the panel out when comments are turned off; the web page says so.
            let why = if comments_off(next) {
                "its comments are turned off"
            } else {
                "its page offers no comments (turned off, or none yet)"
            };
            crate::note(&format!("mix {video}: {why}"));
            return None;
        };
        let started = Instant::now();
        let body = json!({ "continuation": token });
        match self.post("next", &SEARCH_CLIENTS[0], body, SEARCH_TIMEOUT) {
            Ok((200, v, _)) => {
                let texts = top_comments(&v);
                crate::note(&format!(
                    "mix {video}: {} top comments read in {} ms",
                    texts.len(),
                    started.elapsed().as_millis()
                ));
                let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
                mix_segments(&[], &texts, length_s)
            }
            Ok((status, ..)) => {
                crate::note(&format!("mix {video}: the comments were refused with status {status}"));
                None
            }
            Err(e) => {
                crate::note(&format!("mix {video}: the comments could not be asked: {e}"));
                None
            }
        }
    }

    /// The captions of a video as timed lyrics: a person's where there are any, else those a machine made by ear,
    /// which start with [`BY_EAR`]. None where there are none. Taken from the player answer a download got (with
    /// its token, which the captions file may ask for), else each client is asked in turn, with no account.
    pub fn captions(&self, video: &str) -> Result<Option<String>> {
        if !valid_id(video) {
            return Ok(None);
        }
        let kept = CAPTION_LINKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(video).cloned();
        let link = match kept {
            Some(link) => link,
            None if self.resting() => return Ok(None),
            // Asked as each client in turn: the one that isn't turned away for a bot answers.
            None => {
                let mut last = Error::Refused("no client asked".into());
                let mut found = None;
                for c in std::iter::once(&VR).chain(&PLAYER_CLIENTS) {
                    let body = json!({ "videoId": video, "contentCheckOk": true, "racyCheckOk": true });
                    match self.post("player", c, body, SEARCH_TIMEOUT) {
                        Ok((status, v, raw)) => match (bot_check(status, &v, &raw), caption_link(&v)) {
                            (Some(why), _) => last = Error::Refused(why),
                            (None, Some(link)) => {
                                found = Some(Some(link));
                                break;
                            }
                            // Only a client the video plays for says it has no captions; another, as unplayable
                            // to it, is passed over for the next.
                            (None, None) if playable(&v) => {
                                found = Some(None);
                                break;
                            }
                            (None, None) => last = Error::Refused(format!("not playable as {}", c.name)),
                        },
                        Err(e) => last = e,
                    }
                }
                match found {
                    Some(Some(link)) => link,
                    Some(None) => return Ok(None),
                    None => return Err(last),
                }
            }
        };
        let call = agent().get(&link).config().timeout_global(Some(SEARCH_TIMEOUT));
        match read(call.build().call())? {
            (200..=299, text) => {
                let lines = caption_lines(&serde_json::from_str(&text).unwrap_or_default());
                Ok(lines.map(|l| if caption_link_by_ear(&link) { format!("{BY_EAR}\n{l}") } else { l }))
            }
            (s, _) => Err(Error::Status(s)),
        }
    }

    /// The audio formats YouTube offers for a video, best first.
    /// Offers each client's formats to `take` in turn, moving on when it fails:
    /// a stream 403 gates only that client, so the next one may still serve it.
    fn each_source<T>(
        &self,
        video: &str,
        tokens: Option<&PoTokens>,
        mut take: impl FnMut(Vec<Format>, &'static str) -> Result<T>,
    ) -> Result<T> {
        if !valid_id(video) {
            return Err(Error::Refused("Not a YouTube video".into()));
        }
        let mut last = Error::Refused("All InnerTube clients failed".into());
        let mut refused = 0;
        let cookies = self.account.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        // Nobody asks first. Where that is refused a signed in account asks, whatever the pacing: it is not
        // what gets flagged.
        // The client that last got a file goes first: the ones before it are mostly refused alike again.
        let fails = std::array::from_fn(|i| FAILS[i].load(std::sync::atomic::Ordering::Relaxed));
        // A song's clients are ordered by what the songs taught, a video's by which last gave a picture.
        let song = !self.behind;
        let early = self.early || is_ahead();
        let patient = song && early;
        let known = if song { learned() } else { Learned::default() };
        let mut slots = if song {
            song_order(&known, &fails, !cookies.is_empty(), self.resting(), unix_now())
        } else {
            picture_order(WON.load(std::sync::atomic::Ordering::Relaxed), &fails, !cookies.is_empty(), self.resting())
        };
        // Those given up on come last in the order: with a link held for an advert they are not asked at all.
        // A tap is waited on: every client may be asked for it, and those with no advert ahead are asked at once,
        // given up on or not. Only the Samsung signed in was asked for one, and it waited out its advert.
        let tap = song && !early;
        let fresh = if tap { slots.len() } else { slots.iter().filter(|&&s| fails[s] < GIVE_UP).count() };
        let first = if song { first_asks(&known, &mut slots, fresh, unix_now()) } else { slots.len() };
        let first = if tap { tap_asks(&known, &mut slots, first, unix_now()) } else { first };
        let asked: Vec<(&'static Client, bool)> = slots.iter().map(|&s| at(s)).collect();
        // Links held back for an advert ahead of the video: the next clients are asked meanwhile, as one
        // without the advert answers at once; still held when none does, they are taken once it would end.
        let mut held: Option<(Vec<Format>, &'static Client, bool)> = None;
        // A client offering only thin sound is kept back while the others are asked for a full one.
        let mut thin: Option<(Vec<Format>, &'static Client, bool)> = None;
        // A song's answer of a lesser stream than another client may give waits a moment for that one.
        let mut lesser: Option<(Vec<Format>, &'static Client, bool, Instant)> = None;
        // The held link opened before its advert ended: it is taken before any lesser answer.
        let mut opened = false;
        let cookies = cookies.as_str();
        // Each client is asked on a thread of its own that nobody waits for: once one's file has come, the
        // answers still on their way are let fall.
        let got = (|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let race = Arc::new(Race::default());
            // A song got ahead asks a few clients at most, one at a time past the first.
            let cap = if early { AHEAD_ASKS.min(asked.len()) } else { asked.len() };
            let ask = |i: usize| {
                let (tx, (c, signed)) = (tx.clone(), asked[i]);
                let (me, video, tokens, cookies, race) = (
                    Self { early, ..self.clone() },
                    video.to_owned(),
                    tokens.cloned(),
                    cookies.to_owned(),
                    race.clone(),
                );
                // Asked a moment ago for the same video, a song fetched again on another path takes that answer:
                // its advert's wait went on meanwhile.
                if !me.behind
                    && let Some(f) = recent_answer(&video, c.agent)
                {
                    crate::note(&format!(
                        "youtube {video} as {}: its answer of a moment ago taken again",
                        who(c, signed)
                    ));
                    let _ = tx.send((i, Ok(f)));
                    return;
                }
                std::thread::spawn(move || {
                    RACE.with(|r| *r.borrow_mut() = Some(race));
                    let at = Instant::now();
                    let answer = me.answer(&video, c, signed, tokens.as_ref(), &cookies);
                    let unlocked = answer.is_ok();
                    if let Ok(f) = &answer
                        && !me.behind
                    {
                        keep_spare(&video, c.agent, f);
                    }
                    // Once the file has come nobody listens: an answer after that is let fall unnoted.
                    if tx.send((i, answer)).is_ok() && unlocked {
                        crate::note(&format!(
                            "youtube {video} as {}: answered and unlocked in {} ms",
                            who(c, signed),
                            at.elapsed().as_millis()
                        ));
                    }
                });
            };
            // Three clients not given up on are asked at once, and three more each time an answer is no use: they
            // are heard in the order they answer, so a slow one holds nobody up.
            let (mut sent, mut back) = (if early { first.min(2) } else { first }, 0);
            (0..sent).for_each(&ask);
            // With every answer in, an opus link held for an advert is still waited for, polled meanwhile.
            while back < sent || (song && has_opus_held(&held) && !opened) {
                let ready = held.as_ref().map(|(f, ..)| f.first().and_then(|f| f.ready));
                let answer = match ready {
                    // A song's first client is given a moment alone before the next is asked: most often it
                    // answers well, and every ask counts towards YouTube's bot detection.
                    None if song => {
                        let left = lesser.as_ref().map(|l| LESSER_WAIT.saturating_sub(l.3.elapsed()));
                        let wait = match (left, sent < cap) {
                            (Some(l), more) => Some(if more { l.min(hedge_left(&race)) } else { l }),
                            (None, true) => Some(hedge_left(&race)),
                            (None, false) => None,
                        };
                        match wait.map(|w| rx.recv_timeout(w)) {
                            None => rx.recv().ok(),
                            Some(Ok(answer)) => Some(answer),
                            Some(Err(std::sync::mpsc::RecvTimeoutError::Timeout)) => {
                                if let Some((f, c, signed, at)) = &lesser {
                                    if at.elapsed() >= LESSER_WAIT || sent >= cap {
                                        crate::note(&format!(
                                            "youtube {video} as {}: no better stream than {} came in {} ms; taking it",
                                            who(c, *signed),
                                            f.first().map(told).unwrap_or_default(),
                                            at.elapsed().as_millis()
                                        ));
                                        break;
                                    }
                                } else if sent < cap && hedges(sent, back, race.out(), race.since()) {
                                    crate::note(&format!(
                                        "youtube {video}: asking {} too, none answered in {} ms of its asks going out",
                                        who(asked[sent].0, asked[sent].1),
                                        HEDGE.as_millis()
                                    ));
                                    ask(sent);
                                    sent += 1;
                                }
                                continue;
                            }
                            Some(Err(_)) => None,
                        }
                    }
                    None => rx.recv().ok(),
                    Some(at) => {
                        let left = at.map(|at| at.saturating_duration_since(Instant::now())).unwrap_or_default();
                        // A lesser answer waits for the held opus only so long: then it is taken after all.
                        if let Some((f, c, signed, since)) = &lesser
                            && gives_up_on_held(since.elapsed(), patient)
                        {
                            crate::note(&format!(
                                "youtube {video}: the link held for its advert did not open in {} ms; taking {} from {}",
                                since.elapsed().as_millis(),
                                f.first().map(told).unwrap_or_else(|| "its stream of pieces".into()),
                                who(c, *signed)
                            ));
                            break;
                        }
                        match rx.recv_timeout(left.min(HELD_POLL)) {
                            Ok(answer) => Some(answer),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !left.is_zero() => {
                                // Waiting on the others, the held link is tried: answered, it is held no more.
                                if let Some((f, c, _)) = &mut held
                                    && worth_probing(left)
                                    && f.first().is_some_and(|f| !f.pieces)
                                    && crate::http::opens(
                                        &with_token(&f[0], tokens, c.agent),
                                        &[("User-Agent", c.agent)],
                                    )
                                {
                                    crate::note(&format!(
                                        "youtube {video}: the held link opened with {} ms to go",
                                        left.as_millis()
                                    ));
                                    f.iter_mut().for_each(|f| f.ready = None);
                                    opened = true;
                                    break;
                                }
                                continue;
                            }
                            Err(_) => None,
                        }
                    }
                };
                let Some((i, answer)) = answer else { break };
                back += 1;
                let (c, signed) = asked[i];
                let on = |sent: usize, held: bool| {
                    let more = asked_on(sent, fresh, asked.len(), held);
                    // A song asks on two at a time: the first good answer of either is taken.
                    let more =
                        if song { more.start..more.end.min(more.start + asks_on(sent, back)).min(cap) } else { more };
                    more.clone().for_each(&ask);
                    more.len()
                };
                let formats = match answer {
                    Ok(f) => f,
                    Err((e, _)) if e.to_string().contains(LET_GO) => {
                        // Let go by the pacing: no fault of the client's, and the song got ahead asks no more.
                        last = e;
                        if back >= sent {
                            break;
                        }
                        continue;
                    }
                    Err((e, bot)) => {
                        failing(c, signed);
                        // A client with nothing to play answers so for every song: it is asked last for the session,
                        // and late for a day in the runs after.
                        if says_useless(&e.to_string()) && (song || e.to_string().contains("reloaded")) {
                            (1..GIVE_UP).for_each(|_| failing(c, signed));
                            if song && let Some(s) = slot(c, signed) {
                                let now = unix_now();
                                learn(|l| l.useless[s] = now);
                            }
                        }
                        refused += usize::from(bot && !signed);
                        if !bot {
                            crate::note(&format!("youtube {video} as {}: {e}", who(c, signed)));
                        }
                        last = e;
                        sent += on(sent, held.is_some());
                        continue;
                    }
                };
                let place = slot(c, signed);
                if song && let Some(s) = place {
                    offered(&formats, s, c, signed);
                }
                if formats.first().is_some_and(|f| f.ready.is_some()) {
                    if song && let Some(s) = place {
                        learn(|l| l.adverts[s] = l.adverts[s].saturating_add(1));
                        // It answers so for every song: for the session it is asked only once the others failed.
                        (0..GIVE_UP).for_each(|_| failing(c, signed));
                    }
                    // A picture plays no advert: its links are tried at once, and held only if they refuse.
                    if !song {
                        match take(formats.clone(), c.agent) {
                            Ok(t) => {
                                came_from(video, c, signed);
                                return Some(Ok(won(c, signed, song, t)));
                            }
                            Err(Error::Stopped) => return Some(Err(Error::Stopped)),
                            Err(_) => {}
                        }
                    }
                    if held.is_none() {
                        let wait =
                            formats[0].ready.map_or(0, |at| at.saturating_duration_since(Instant::now()).as_millis());
                        crate::note(&format!(
                            "youtube {video} as {}: an advert ahead, {wait} ms; asking on",
                            who(c, signed)
                        ));
                        held = Some((formats, c, signed));
                    }
                    sent += on(sent, true);
                    continue;
                }
                // Thin sound matters to a song only: a video's picture is taken from the first that answers.
                if song && !full(&formats) {
                    crate::note(&format!("youtube {video} as {}: only thin sound; asking on", who(c, signed)));
                    thin.get_or_insert((formats, c, signed));
                    sent += on(sent, held.is_some());
                    continue;
                }
                // Pieces are the last resort, as are the files of a client whose files were refused part way.
                let lesser_here = !good(&formats) || files_refused(c.agent);
                if song && lesser.is_none() && lesser_here && (sent < fresh || back < sent || held.is_some()) {
                    let what = leading(&formats).map_or_else(|| "a stream of pieces (AAC)".to_owned(), told);
                    let wait = if held.is_some() { HELD_BUDGET } else { LESSER_WAIT };
                    crate::note(&format!(
                        "youtube {video} as {}: only {what} here; another client is given {} ms to offer opus",
                        who(c, signed),
                        wait.as_millis()
                    ));
                    lesser = Some((formats, c, signed, Instant::now()));
                    if back == sent {
                        sent += on(sent, held.is_some());
                    }
                    continue;
                }
                if song {
                    crate::note(&format!(
                        "youtube {video}: {} from {}{}",
                        leading(&formats).map_or_else(|| "a stream of pieces (AAC)".to_owned(), told),
                        who(c, signed),
                        if asks_ad_free(c, signed) { ", asked with no advert ahead" } else { ", with no advert ahead" }
                    ));
                }
                match take(formats, c.agent) {
                    Ok(t) => {
                        came_from(video, c, signed);
                        return Some(Ok(won(c, signed, song, t)));
                    }
                    Err(Error::Stopped) => return Some(Err(Error::Stopped)),
                    Err(e) => {
                        failing(c, signed);
                        // Its links failed: a fetch again of this video asks it afresh, not by this answer.
                        drop_spare(video, c.agent);
                        crate::note(&format!("youtube {video} as {}: {e}", who(c, signed)));
                        last = e;
                        sent += on(sent, held.is_some());
                    }
                }
            }
            None
        })();
        if let Some(r) = got {
            return r;
        }
        let lesser = lesser.map(|(f, c, signed, _)| (f, c, signed));
        // A held opus link that opened, or whose advert is over, is taken before any lesser answer.
        let open = opened || held.as_ref().is_some_and(|(f, ..)| has_opus(f)) && !has_opus_held(&held);
        let ordered = if open { [held, lesser, thin] } else { [lesser, held, thin] };
        for (f, c, signed) in ordered.into_iter().flatten() {
            match take(f, c.agent) {
                Ok(t) => {
                    came_from(video, c, signed);
                    return Ok(won(c, signed, song, t));
                }
                Err(Error::Stopped) => return Err(Error::Stopped),
                Err(e) => {
                    crate::note(&format!("youtube {video} as {}: {e}", who(c, signed)));
                    last = e;
                }
            }
        }
        // Let go by the pacing alone: a quiet "not now", asked again later, never handed to Piped.
        if let_go(&last) {
            return Err(last);
        }
        // Every client refused: back off before asking again.
        if refused >= PLAYER_CLIENTS.len() {
            self.flag();
        }
        for host in PIPED {
            let resp = agent()
                .get(format!("{host}/streams/{video}"))
                .config()
                .timeout_global(Some(PIPED_TIMEOUT))
                .build()
                .call();
            // Whatever else Piped's servers answer is no news of the video: YouTube's own word stays the one told.
            if let Ok((200, text)) = read(resp) {
                let v: Value = serde_json::from_str(&text).map_err(|_| Error::Parse("Piped"))?;
                let f = piped_formats(&v);
                if !f.is_empty() {
                    match take(f, "") {
                        Ok(t) => return Ok(t),
                        Err(Error::Stopped) => return Err(Error::Stopped),
                        Err(e) => last = e,
                    }
                }
            }
        }
        Err(match last {
            Error::Refused(why) => Error::Refused(format!("{why}; the Piped servers refused too")),
            e => e,
        })
    }

    /// Downloads a video's audio into `dir` as `<id>.m4a` or `<id>.webm`,
    /// trying each offered format until one arrives. Returns the file.
    pub fn fetch(&self, video: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        keep_learned_in(dir);
        if AHEAD.with(std::cell::Cell::get) {
            // One song ahead at a time, and none while a deck's song is still coming: that one is heard first.
            let waited = Instant::now();
            let _one = AHEAD_ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            while LOADS.load(std::sync::atomic::Ordering::Acquire) > 0 {
                if !progress(0, 1) {
                    return Err(Error::Stopped);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let ms = waited.elapsed().as_millis();
            if ms >= 100 {
                crate::note(&format!("youtube {video}: got ahead after waiting {ms} ms for a song still coming"));
            }
            return Self { early: true, ..self.clone() }.fetch_as(video, dir, progress, false);
        }
        self.fetch_as(video, dir, progress, false)
    }

    /// As [`Self::fetch`]; `upgrade` fetches a kept file of lesser quality again instead of handing it back.
    fn fetch_as(&self, video: &str, dir: &Path, progress: crate::Progress<'_>, upgrade: bool) -> Result<PathBuf> {
        // A file kept from before the best stream was always taken is fetched again; it stays should that fail.
        let kept = ["webm", "m4a", "aac"].iter().map(|ext| dir.join(format!("{video}.{ext}"))).find(|f| f.is_file());
        let mark = dir.join(format!("{video}.best"));
        if let Some(f) = &kept
            && settled(f, &mark)
        {
            return Ok(f.clone());
        }
        // No opus can be had this launch: the kept file plays at once rather than after half a minute of asking.
        if let Some(f) = &kept
            && upgrades_need_po(dir)
        {
            return Ok(f.clone());
        }
        // Kept opus from before: played at once, fetched again a while later for next time. Kept AAC is not
        // played while opus may be had: the fetch below asks for opus first, the AAC staying for when none comes.
        if let Some(f) = &kept
            && !upgrade
            && f.extension().is_some_and(|e| e == "webm")
        {
            crate::note(&format!(
                "youtube {video}: playing the kept file, {}, from before the best stream was taken; the best is \
                 fetched in {} ms for the next play",
                kept_kind(f),
                UPGRADE_AFTER.as_millis()
            ));
            let (me, video, dir) = (Self { early: true, ..self.clone() }, video.to_owned(), dir.to_path_buf());
            std::thread::spawn(move || {
                std::thread::sleep(UPGRADE_AFTER);
                me.better(&video, &dir);
            });
            return Ok(f.clone());
        }
        let moved =
            kept.as_ref().map(|f| f.with_extension(format!("{}.old", f.extension().unwrap_or_default().display())));
        if let Some(f) = &kept
            && upgrade
            && lossless_elsewhere(video)
        {
            return Ok(f.clone());
        }
        if let (Some(f), Some(m)) = (&kept, &moved) {
            crate::note(&format!("youtube {video}: fetching again at the best quality"));
            let _ = std::fs::rename(f, m);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        // The same song's link or file already being got, ahead or by the other deck: that one is waited for and
        // what it left taken, nothing asked twice.
        let (_flight, waited) = FLIGHTS.join(video, JOIN_MOST);
        if waited
            && let Some(f) =
                ["webm", "m4a", "aac"].iter().map(|ext| dir.join(format!("{video}.{ext}"))).find(|f| f.is_file())
            && settled(&f, &mark)
        {
            crate::note(&format!("youtube {video}: got by the fetch already under way"));
            return Ok(f);
        }
        let _loading = (!upgrade).then(Loading::new);
        let began = std::time::Instant::now();
        // A link kept ahead may be AAC: an upgrade takes opus alone, so it asks the players instead.
        if let Some(to) = self.by_kept_link(video, dir, progress, began, upgrade) {
            if let (Some(f), Some(m)) = (&kept, &moved) {
                replaced(f, m, &to);
            }
            let _ = std::fs::write(&mark, b"");
            return Ok(to);
        }
        let minted = self.mint(video, false);
        match &minted {
            Ok(_) => crate::note(&format!("youtube {video}: token in {} ms", began.elapsed().as_millis())),
            Err(why) => {
                crate::note(&format!("youtube {video}: no token after {} ms: {why}", began.elapsed().as_millis()))
            }
        }
        let tokens = minted.as_ref().ok().cloned();
        let po_refused = std::cell::Cell::new(false);
        let out = self.each_source(video, tokens.as_ref(), |mut formats, ua| {
            crate::note(&format!("youtube {video}: answer at {} ms", began.elapsed().as_millis()));
            let mut last = Error::Refused("No usable audio stream URL".into());
            let mut refused_files = false;
            // SABR without a PO token is refused at every bitrate alike: once said, no lower one is asked.
            let mut no_po = false;
            if files_refused(ua) && formats.iter().any(|f| f.pieces) {
                crate::note(&format!("youtube {video}: its pieces first, this client's files were refused before"));
                formats.sort_by_key(|f| !f.pieces);
            }
            for f in formats {
                // An upgrade is for opus at 48 kHz alone: YouTube's AAC, and its stream of pieces (AAC too), are
                // what the kept file already is, so they are passed over rather than kept as "the best".
                if upgrade && f.height == 0 && (f.pieces || f.m4a) {
                    continue;
                }
                if no_po && crate::sabr::is_sabr(&f.url) {
                    continue;
                }
                let headers: &[(&str, &str)] = if ua.is_empty() { &[] } else { &[("User-Agent", ua)] };
                let url = with_token(&f, tokens.as_ref(), ua);
                // Held for an advert, a file's link is tried every quarter second meanwhile: it often opens sooner.
                let mut tried = Instant::now();
                while let Some(left) = f.ready.map(|at| at.saturating_duration_since(Instant::now()))
                    && !left.is_zero()
                {
                    if !progress(0, 1) {
                        return Err(Error::Stopped);
                    }
                    if !f.pieces && !refused_files && tried <= Instant::now() && worth_probing(left) {
                        if crate::http::opens(&url, headers) {
                            crate::note(&format!(
                                "youtube: the link opened {} ms before its advert ends",
                                left.as_millis()
                            ));
                            break;
                        }
                        tried = Instant::now() + HELD_POLL;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                if f.height == 0 && crate::sabr::is_sabr(&f.url) {
                    match self.by_sabr(video, &f, ua, tokens.as_ref(), dir, progress) {
                        Ok(to) => return Ok(to),
                        Err(Error::Stopped) => return Err(Error::Stopped),
                        Err(e) => {
                            crate::note(&format!("youtube {video}: SABR as {} failed: {e}", agent_named(ua)));
                            no_po |= e.to_string().contains("PO token");
                            po_refused.set(po_refused.get() || no_po);
                            last = e;
                            continue;
                        }
                    }
                }
                if f.height > 0 || (refused_files && !f.pieces) {
                    continue;
                }
                if f.pieces {
                    crate::note(&format!(
                        "youtube {video}: taking its stream of pieces, AAC at 44.1 kHz, since {}",
                        if refused_files { "its files were refused" } else { "no opus file was had" }
                    ));
                    match crate::hls::fetch(&f.url, headers, &dir.join(video), progress) {
                        Ok(to) => {
                            crate::note("youtube: fetched as a stream of pieces");
                            // Its playlist offers the picture too: the song's video is read from it, nobody asked.
                            self.keep_list(video, &f.url, ua);
                            return Ok(to);
                        }
                        Err(Error::Stopped) => return Err(Error::Stopped),
                        // Its other formats sit on the same server: the next client is asked instead.
                        Err(Error::Unreachable) => return Err(Error::Unreachable),
                        Err(e) => last = e,
                    }
                    continue;
                }
                let to = dir.join(format!("{video}.{}", f.ext()));
                crate::note(&format!(
                    "youtube {video}: taking {} at {} kbit/s, {} Hz{}",
                    if f.codec.is_empty() { f.ext() } else { &f.codec },
                    f.bitrate / 1000,
                    f.hz,
                    if f.low { ", the best there is" } else { "" }
                ));
                // A client's formats all sit on one server: the others the link names hold the file too.
                let others = elsewhere(&url);
                let links: Vec<&str> = std::iter::once(url.as_str()).chain(others.iter().map(String::as_str)).collect();
                // Every server holding it is asked for a first byte at once: one gone dark costs a moment, and
                // none answering hands over to the next client's answer.
                let (order, answered) = crate::http::race(&links, headers, FIRST_BYTE);
                if !answered {
                    crate::note(&format!("youtube {video}: no server sent a first byte; the next answer is taken"));
                    // Another client's answer is in: its link, on another server, is tried now, not this one's
                    // stream of pieces from the server that just could not be reached.
                    if other_answer(video, ua) {
                        return Err(Error::Unreachable);
                    }
                    last = Error::Unreachable;
                    refused_files = true;
                    continue;
                }
                crate::note(&format!("youtube {video}: first bytes at {} ms", began.elapsed().as_millis()));
                let links: Vec<&str> = order.iter().map(|&i| links[i]).collect();
                let asked = Instant::now();
                // Refused part way, the same file is carried on from another link: this one with a fresh token,
                // then another client's of the same format and length; the bytes in are compared first.
                let relink = || -> Vec<(String, String)> {
                    // Carried on or not, this client's files were refused part way: it is asked later next time.
                    note_files_refused(ua, &url);
                    // The answers already in come first: asked with the song's, they cost no wait.
                    let mut out: Vec<(String, String)> = spare_for(video, ua, &f)
                        .into_iter()
                        .map(|(a, g)| (with_token(&g, tokens.as_ref(), a), a.to_owned()))
                        .collect();
                    if !out.is_empty() {
                        crate::note(&format!("youtube {video}: {} spare links already in", out.len()));
                        return out;
                    }
                    if other_answer(video, ua) {
                        crate::note(&format!(
                            "youtube {video}: another client's answer is in: its file from the start"
                        ));
                        return out;
                    }
                    if let Some(held) = tokens.as_ref()
                        && let Ok(t) = self.mint_bound(video, &held.visitor, true)
                        && let fresh = with_token(&f, Some(&t), ua)
                        && fresh != url
                    {
                        out.push((fresh, ua.to_owned()));
                    }
                    let itag = param(&url, "itag").map(str::to_owned);
                    // This client is asked afresh too: a new link of its own may be let through where this was not.
                    drop_spare(video, ua);
                    let other = self.each_source(video, tokens.as_ref(), |formats, theirs| {
                        let same = |g: &&Format| {
                            !g.pieces
                                && g.ready.is_none()
                                && g.size == f.size
                                && param(&g.url, "itag") == itag.as_deref()
                        };
                        match formats.iter().find(same) {
                            // The same client asked afresh gives a new link: tried too, before it is counted down.
                            Some(g) if theirs != ua || g.url != f.url => {
                                Ok((with_token(g, tokens.as_ref(), theirs), theirs.to_owned()))
                            }
                            _ => Err(Error::Refused("not the same file here".into())),
                        }
                    });
                    out.extend(other.ok());
                    out
                };
                match crate::http::download_carrying(&links, headers, &to, f.size, CHUNKS, progress, Some(&relink)) {
                    Ok(n) => {
                        let took = asked.elapsed().as_millis().max(1);
                        crate::note(&format!("youtube: {n} bytes in {took} ms, {} kB/s", u128::from(n) / took));
                        crate::note(&format!("youtube {video}: served by a plain file as {}", agent_named(ua)));
                        if let Some(until) = expires(links[0]) {
                            let link =
                                Link { url: links[0].to_owned(), ua, ext: f.ext(), size: f.size, until, ready: None };
                            self.links
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert(video.to_owned(), link);
                        }
                        return Ok(to);
                    }
                    Err(Error::Stopped) => return Err(Error::Stopped),
                    // A client's files are all refused alike; its stream of pieces is another matter.
                    Err(e @ (Error::Status(403) | Error::Unreachable)) => {
                        if matches!(e, Error::Status(403)) {
                            note_files_refused(ua, &url);
                            // This client's other files are refused alike: the answer already in is taken next.
                            if other_answer(video, ua) {
                                return Err(e);
                            }
                        }
                        last = e;
                        refused_files = true;
                    }
                    Err(e) => last = e,
                }
            }
            Err(last)
        });
        match (&out, &kept, &moved) {
            (Ok(to), Some(f), Some(m)) => replaced(f, m, to),
            (Err(e), Some(f), Some(m)) if std::fs::rename(m, f).is_ok() && !matches!(e, Error::Stopped) => {
                crate::note(&format!("youtube {video}: {e}; kept the earlier file"));
                if upgrade && po_refused.get() && !upgrades_need_po(dir) {
                    let _ = std::fs::write(dir.join(NEED_PO), b"");
                    crate::note(
                        "youtube: SABR wants a PO token this device cannot mint, so no kept song is fetched again for 6 h",
                    );
                }
                if upgrade {
                    // No opus offered now: asked again only once the mark has aged.
                    let _ = std::fs::write(&mark, b"");
                }
                return Ok(f.clone());
            }
            _ => {}
        }
        // AAC on a first play is left unmarked and opus is fetched for it at once, after this load, for the next.
        let aac = out.as_ref().is_ok_and(|f| f.extension().is_some_and(|e| e != "webm"));
        if out.is_ok() && !(aac && !upgrade) {
            let _ = std::fs::write(&mark, b"");
        }
        if aac && !upgrade {
            crate::note(&format!(
                "youtube {video}: came as AAC at 44.1 kHz; its opus is fetched in {} ms for the next play",
                UPGRADE_AFTER.as_millis()
            ));
            let (me, video, dir) = (Self { early: true, ..self.clone() }, video.to_owned(), dir.to_path_buf());
            // After the deck has opened the AAC file: the fetch moves it aside while it lasts.
            std::thread::spawn(move || {
                std::thread::sleep(UPGRADE_AFTER);
                me.better(&video, &dir);
            });
        }
        match &out {
            Ok(to) => crate::note(&format!(
                "youtube {video}: {} bytes after {} ms",
                std::fs::metadata(to).map_or(0, |m| m.len()),
                began.elapsed().as_millis()
            )),
            Err(e) => crate::note(&format!("youtube {video}: failed after {} ms: {e}", began.elapsed().as_millis())),
        }
        // Without a token the real cause is usually the mint, so the DJ sees it.
        match (out, minted) {
            (Err(e), Err(why)) if PO_TOKEN_SOURCE.get().is_some() => Err(Error::Refused(format!("{e} (token: {why})"))),
            (out, _) => out,
        }
    }

    /// Fetches a song kept from before the best stream was taken again at the best quality, as when it is lined up
    /// next: one at a time, never while a song is being got, and the kept file stays should it fail.
    pub fn better(&self, video: &str, dir: &Path) {
        if lossless_elsewhere(video) || upgrades_need_po(dir) {
            return;
        }
        let kept = ["webm", "m4a", "aac"].iter().any(|ext| dir.join(format!("{video}.{ext}")).is_file());
        if !kept || !valid_id(video) {
            return;
        }
        let waited = Instant::now();
        let _one = UPGRADING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // At most one every few minutes, with nothing loading and the phone idle and cool: each fetch warmed it.
        loop {
            let last = *LAST_UPGRADE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let idle = LOADS.load(std::sync::atomic::Ordering::Acquire) == 0 && IDLE.get().is_none_or(|idle| idle());
            if upgrade_due(last, Instant::now(), idle) {
                break;
            }
            if waited.elapsed() >= UPGRADE_GIVES_UP {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        *LAST_UPGRADE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
        let kept = ["webm", "m4a", "aac"].iter().map(|ext| dir.join(format!("{video}.{ext}"))).find(|f| f.is_file());
        if kept.is_some_and(|f| settled(&f, &dir.join(format!("{video}.best")))) {
            return;
        }
        let waited = waited.elapsed().as_millis();
        let began = Instant::now();
        let me = Self { early: true, ..self.clone() };
        match me.fetch_as(video, dir, &|_, _| true, true) {
            Ok(f) if dir.join(format!("{video}.best")).is_file() => crate::note(&format!(
                "youtube {video}: the best quality, {}, kept in {} ms after {waited} ms waiting for other loads; \
                 every play from now on has it",
                kept_kind(&f),
                began.elapsed().as_millis()
            )),
            _ => {}
        }
    }

    /// A video's picture alone, read as it plays: the least at least `lines` tall within `VIDEO_LINES` (else the
    /// tallest), at 60 frames a second when `smooth`, else 30; a playlist of pieces before files. With `kept`, the
    /// playlist an earlier call was handed is read again while it holds and nobody is asked.
    pub fn stream_video(&self, video: &str, lines: u32, smooth: bool, kept: bool) -> Result<Picture> {
        let lines = lines.min(VIDEO_LINES.1);
        if kept && let Some(p) = self.by_kept_list(video, lines, smooth) {
            return Ok(Picture::Pieces(p));
        }
        // A video's formats kept from an earlier ask, its links still open: nobody is asked, nor a token minted
        // for a playlist of pieces, whose links carry their own.
        let kept = kept_picture(video);
        let pieces = kept.as_ref().is_some_and(|(f, _)| f.iter().any(|f| f.pieces));
        let mut tokens = if pieces { None } else { self.mint(video, false).ok() };
        if let Some((formats, ua)) = kept {
            match self.picture_of(video, (lines, smooth), &formats, ua, tokens.as_ref(), false) {
                Ok(p) => {
                    crate::note(&format!("youtube {video}: its picture from links kept earlier, nobody asked"));
                    return Ok(p);
                }
                Err(e) => {
                    crate::note(&format!("youtube {video}: links kept earlier refused ({e}), asked anew"));
                    forget_picture(video);
                }
            }
        }
        if tokens.is_none() {
            tokens = self.mint(video, false).ok();
        }
        // The first sight of a client's answer held for an advert is tried once and let go: the picture plays
        // no advert, and another client may answer meanwhile. Handed back at the end, it is waited on.
        let mut tried: Vec<&'static str> = Vec::new();
        self.each_source(video, tokens.as_ref(), |formats, ua| {
            // Held for an advert, its links are tried each second meanwhile: they are often answered sooner.
            let ready = formats.first().and_then(|f| f.ready);
            let first = ready.is_some() && !tried.contains(&ua);
            tried.push(ua);
            loop {
                let left = ready.map_or(Duration::ZERO, |at| at.saturating_duration_since(Instant::now()));
                match self.picture_of(video, (lines, smooth), &formats, ua, tokens.as_ref(), !left.is_zero()) {
                    Err(e) if first => return Err(e),
                    Err(_) if !left.is_zero() => std::thread::sleep(left.min(Duration::from_secs(1))),
                    Ok(p) => {
                        if !left.is_zero() {
                            let ms = left.as_millis();
                            crate::note(&format!("youtube {video}: its picture opened {ms} ms before its advert ends"));
                        }
                        keep_picture(video, &formats, ua);
                        return Ok(p);
                    }
                    Err(e) => return Err(e),
                }
            }
        })
    }

    /// The picture among one client's `formats`: its playlist of pieces before its files. `early` is before an
    /// advert ahead of it would have ended, when a refusal is not worth a line in the log.
    fn picture_of(
        &self,
        video: &str,
        (lines, smooth): (u32, bool),
        formats: &[Format],
        ua: &'static str,
        tokens: Option<&PoTokens>,
        early: bool,
    ) -> Result<Picture> {
        let headers: Vec<(String, String)> =
            if ua.is_empty() { Vec::new() } else { vec![("User-Agent".into(), ua.into())] };
        let plain: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let mut last = Error::Refused("No picture stream for this video".into());
        if let Some(list) = formats.iter().find(|f| f.pieces) {
            // Its first piece is asked for a byte: pieces refused are passed over for the next client's.
            match crate::hls::picture_at(&list.url, &plain, lines, smooth).and_then(|p| p.opens().map(|()| p)) {
                Ok(p) => {
                    crate::note(&format!(
                        "youtube {video}: picture {} lines at {} frames a second, streamed in {} pieces; {lines} \
                         wanted{}, took {} H.264 offered",
                        p.height,
                        if p.fast { 60 } else { 30 },
                        p.links.len(),
                        if smooth { " smooth" } else { "" },
                        p.offered()
                    ));
                    self.keep_list(video, &list.url, ua);
                    return Ok(Picture::Pieces(p));
                }
                Err(e) => {
                    if !early {
                        crate::note(&format!("youtube {video}: no picture by pieces: {e}"));
                    }
                    last = e;
                }
            }
        }
        if files_refused(ua) {
            return Err(Error::Status(403));
        }
        let mut v: Vec<&Format> = formats.iter().filter(|f| f.height > 0 && !f.pieces).collect();
        v.sort_by_key(|f| (f.height < lines, f.height.abs_diff(lines), f.fast != smooth));
        for f in v {
            let url = with_token(f, tokens, ua);
            let links: Vec<String> = std::iter::once(url.clone()).chain(elsewhere(&url)).collect();
            let size = match f.size {
                Some(n) => Some(n),
                None => crate::http::length(&url, &plain).ok().flatten(),
            };
            let Some(size) = size.filter(|&n| n > 0) else { continue };
            let ranged_link = url.contains("googlevideo.com/");
            let remote = crate::http::Remote { links, headers: headers.clone(), size, kind: f.ext(), ranged_link };
            // Its first and last bytes are asked for at once: a server may hand out a file's start and then
            // refuse the rest, so a link that won't give both is passed over now.
            let ends = [(0, size.min(PROBE) - 1), (size.saturating_sub(PROBE), size - 1)];
            match ends.iter().try_for_each(|&(from, end)| remote.read(from, end).map(drop)) {
                Ok(()) => {
                    let rate = if f.fast { 60 } else { 30 };
                    crate::note(&format!(
                        "youtube {video}: picture {} lines at {rate} frames a second, streamed",
                        f.height
                    ));
                    return Ok(Picture::File(remote));
                }
                Err(e @ (Error::Status(403) | Error::Unreachable)) => return Err(e),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Keeps the playlist of pieces a client handed out for `video`, sound or picture, until it runs out.
    fn keep_list(&self, video: &str, url: &str, ua: &'static str) {
        let until = list_expires(url).unwrap_or_else(|| Instant::now() + LIST_KEPT);
        let link = Link { url: url.to_owned(), ua, ext: "m3u8", size: None, until, ready: None };
        self.masters.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(video.into(), link);
    }

    /// A video's sound from the playlist its picture was handed out by, while that is kept: nobody is asked,
    /// and no advert waited out again.
    pub fn sound_by_kept_list(&self, video: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        let link = {
            let mut lists = self.masters.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            lists.retain(|_, l| l.until > Instant::now());
            lists.get(video).cloned().ok_or(Error::Refused("no playlist kept for this video".into()))?
        };
        let headers: &[(&str, &str)] = if link.ua.is_empty() { &[] } else { &[("User-Agent", link.ua)] };
        std::fs::create_dir_all(dir).map_err(net)?;
        crate::hls::fetch(&link.url, headers, &dir.join(video), progress)
    }

    /// Whether a playlist of `video`'s pieces is kept, this launch or an earlier one, so no client need be asked.
    pub fn has_kept_list(&self, video: &str) -> bool {
        let now = Instant::now();
        let listed = self
            .masters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(video)
            .is_some_and(|l| l.until > now);
        listed || kept_picture(video).is_some_and(|(f, _)| f.iter().any(|f| f.pieces))
    }

    /// A video's picture `lines` tall, `smooth` or not, from the playlist kept from an earlier call, while it
    /// holds; None where there is none or it no longer answers, and then it is let go.
    fn by_kept_list(&self, video: &str, lines: u32, smooth: bool) -> Option<crate::hls::Pieces> {
        let link = {
            let mut lists = self.masters.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            lists.retain(|_, l| l.until > Instant::now());
            lists.get(video).cloned()?
        };
        let at = Instant::now();
        let headers: &[(&str, &str)] = if link.ua.is_empty() { &[] } else { &[("User-Agent", link.ua)] };
        match crate::hls::picture_at(&link.url, headers, lines, smooth).and_then(|p| p.opens().map(|()| p)) {
            Ok(p) => {
                crate::note(&format!(
                    "youtube {video}: picture {} lines at {} frames a second, streamed in {} pieces, from the \
                     playlist kept from before in {} ms, no client asked; {lines} wanted{}, took {} H.264 offered",
                    p.height,
                    if p.fast { 60 } else { 30 },
                    p.links.len(),
                    at.elapsed().as_millis(),
                    if smooth { " smooth" } else { "" },
                    p.offered()
                ));
                Some(p)
            }
            Err(e) => {
                crate::note(&format!("youtube {video}: the playlist kept from before failed ({e}); asking afresh"));
                self.masters.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(video);
                None
            }
        }
    }

    /// Mints tokens for one download; a fresh visitor ID from the mint is kept.
    /// Gets a video again by the link that worked for it before, while that holds: nobody is asked.
    fn by_kept_link(
        &self,
        video: &str,
        dir: &Path,
        progress: crate::Progress<'_>,
        began: Instant,
        opus_only: bool,
    ) -> Option<PathBuf> {
        let link = {
            let mut links = self.links.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            links.retain(|_, l| l.until > Instant::now());
            links.get(video).filter(|l| l.ready.is_none_or(|at| at <= Instant::now())).cloned()?
        };
        if opus_only && link.ext != "webm" {
            return None;
        }
        {
            let mut taken = KEPT_TAKEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            taken.retain(|v| v != video);
            taken.push(video.to_owned());
            let over = taken.len().saturating_sub(16);
            taken.drain(..over);
        }
        let headers: &[(&str, &str)] = if link.ua.is_empty() { &[] } else { &[("User-Agent", link.ua)] };
        let others = elsewhere(&link.url);
        let links: Vec<&str> = std::iter::once(link.url.as_str()).chain(others.iter().map(String::as_str)).collect();
        let (order, answered) = crate::http::race(&links, headers, FIRST_BYTE);
        if answered {
            let links: Vec<&str> = order.iter().map(|&i| links[i]).collect();
            let to = dir.join(format!("{video}.{}", link.ext));
            if download_any(&links, headers, &to, link.size, CHUNKS, progress).is_ok() {
                crate::note(&format!("youtube {video}: got by its kept link in {} ms", began.elapsed().as_millis()));
                return Some(to);
            }
        }
        self.links.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(video);
        None
    }

    /// Asks for a video's file link before it is wanted and keeps it while it lasts, so a later [`Self::fetch`]
    /// starts on the file at once: no token to mint, no player to ask, its advert already waited out. Nothing is
    /// downloaded. Done already, it asks nothing.
    pub fn resolve(&self, video: &str) -> Result<()> {
        self.resolve_lasting(video, Duration::ZERO)
    }

    /// [`Self::resolve`], asking afresh for a kept link that runs out within `margin`: a song lined up keeps one
    /// that lasts until its turn.
    pub fn resolve_lasting(&self, video: &str, margin: Duration) -> Result<()> {
        let lasts = {
            let links = self.links.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            links.get(video).is_some_and(|l| l.until > Instant::now() + margin)
        };
        if lasts {
            return Ok(());
        }
        // A deck's fetch of the same song waits for this one and starts on its link.
        let Some(_flight) = FLIGHTS.start(video) else {
            return Err(Error::Refused("its file is being got already".into()));
        };
        // Ahead of a tap, one link at a time and none while a deck's song is coming: a tap is heard first.
        static RESOLVING: Mutex<()> = Mutex::new(());
        let early = self.early || is_ahead();
        if early && loading() {
            return Err(Error::Refused("a deck's song is still coming".into()));
        }
        // One ahead waits its turn rather than being dropped: a row refused here was never got ready, and its
        // tap later loaded cold.
        let _one = match RESOLVING.try_lock() {
            Ok(g) => Some(g),
            Err(std::sync::TryLockError::Poisoned(g)) => Some(g.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) if early => {
                Some(RESOLVING.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
            }
            Err(std::sync::TryLockError::WouldBlock) => None,
        };
        if early && loading() {
            return Err(Error::Refused("a deck's song is still coming".into()));
        }
        let began = Instant::now();
        let tokens = self.mint(video, false).ok();
        let link =
            self.each_source(video, tokens.as_ref(), |formats, ua| Ok(link_ahead(&formats, tokens.as_ref(), ua)))?;
        let link = link.ok_or_else(|| Error::Refused("no file link to keep".into()))?;
        crate::note(&format!("youtube {video}: its link got ahead in {} ms", began.elapsed().as_millis()));
        self.links.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(video.to_owned(), link);
        Ok(())
    }

    /// Gets the front of a video's file by the link kept for it, ahead of a tap: the download that follows starts
    /// with it in, so the deck sounds at once. Its count of bytes; none without a kept link of known length.
    pub fn front_ahead(&self, video: &str, dir: &Path) -> Result<u64> {
        let link = {
            let links = self.links.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            links.get(video).filter(|l| l.until > Instant::now()).cloned()
        };
        let link = link.ok_or_else(|| Error::Refused("no link kept".into()))?;
        // A link kept behind an advert is waited out here, ahead of the tap, rather than given up on.
        match front_wait(link.ready, Instant::now()) {
            Some(wait) if !wait.is_zero() => std::thread::sleep(wait),
            Some(_) => {}
            None => return Err(Error::Refused("its link waits out an advert too long".into())),
        }
        if (self.early || is_ahead()) && loading() {
            return Err(Error::Refused("a deck's song is still coming".into()));
        }
        let total = link.size.ok_or(Error::Parse("no length"))?;
        let headers: &[(&str, &str)] = if link.ua.is_empty() { &[] } else { &[("User-Agent", link.ua)] };
        let to = dir.join(format!("{video}.{}", link.ext));
        // Fronts never tapped go once their links would have run out.
        let old = |p: &Path| {
            p.extension().is_some_and(|e| e == "front")
                && std::fs::metadata(p)
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > FRONT_KEPT))
        };
        for f in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| old(p)) {
            let _ = std::fs::remove_file(f);
        }
        // A dead host is tried once more elsewhere: another server the link names, else another client's link to
        // a file of the same length.
        match crate::http::get_front(&link.url, headers, &to, total, FRONT_AHEAD) {
            Err(Error::Unreachable) => {
                let (url, ua) = front_elsewhere(video, &link.url, link.ua, total)
                    .ok_or_else(|| Error::Refused(format!("{} can't be reached", crate::http::host(&link.url))))?;
                crate::note(&format!("youtube {video}: front from {} instead", crate::http::host(&url)));
                let headers: &[(&str, &str)] = if ua.is_empty() { &[] } else { &[("User-Agent", ua)] };
                crate::http::get_front(&url, headers, &to, total, FRONT_AHEAD)
            }
            r => r,
        }
    }

    /// Whether a link to the video's file is kept and still lasts.
    pub fn resolved(&self, video: &str) -> bool {
        let links = self.links.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        links.get(video).is_some_and(|l| l.until > Instant::now())
    }

    /// Gets the session a visitor ID of its own, once, before any token is minted for it.
    fn ensure_visitor(&self) {
        if self.bare || !self.visitor().is_empty() {
            return;
        }
        let at = Instant::now();
        let asked = self.post("visitor_id", &MOBILE, json!({}), Duration::from_secs(5));
        let got = if self.visitor().is_empty() { "not had" } else { "had" };
        let why = asked.err().map_or_else(String::new, |e| format!(": {e}"));
        crate::note(&format!("youtube: visitor ID {got} in {} ms{why}", at.elapsed().as_millis()));
    }

    /// At launch, off the screen's thread: a visitor ID and its token minted before the first song or video
    /// asks, so the first ask is not taken for a bot's.
    pub fn prewarm(&self) {
        let me = self.clone();
        std::thread::spawn(move || {
            let _ = crate::cipher::load();
            let _ = crate::cipher::load_as(true);
            if let Some(c) = PLAYER_CLIENTS.iter().find(|c| own_visitor(c)) {
                let _ = me.visitor_for(c);
            }
            let _ = me.mint("", false);
        });
    }

    /// Gets a song's sound by SABR, as the client asking as `ua` offered format `f`; asked again on the same
    /// client for a new streaming link when SABR wants one.
    fn by_sabr(
        &self,
        video: &str,
        f: &Format,
        ua: &'static str,
        tokens: Option<&PoTokens>,
        dir: &Path,
        progress: crate::Progress<'_>,
    ) -> Result<PathBuf> {
        let plan = crate::sabr::plan(&with_token(f, tokens, ua)).ok_or(Error::Parse("SABR link"))?;
        let client = PLAYER_CLIENTS.iter().chain(SIGNED_CLIENTS.iter()).find(|c| c.agent == ua);
        let client = client.map_or_else(crate::sabr::ClientInfo::default, |c| crate::sabr::ClientInfo {
            name: c.id.parse().unwrap_or(0),
            version: c.version.into(),
            os: c.os.into(),
            os_version: c.os_version.into(),
            make: c.make.into(),
            model: c.model.into(),
        });
        crate::note(&format!(
            "youtube {video}: taking {} at {} kbit/s by SABR as {}",
            if f.codec.is_empty() { f.ext() } else { &f.codec },
            f.bitrate / 1000,
            agent_named(ua)
        ));
        let name = agent_named(ua);
        let asked_as = fingerprint(&self.visitor());
        let mint = |fresh: bool| -> Option<String> {
            let got = sabr_token(video, tokens, fresh, |v, anew| self.mint_bound(video, v, anew));
            let how = if fresh { "minted anew" } else { "held" };
            match &got {
                Some(t) => crate::note(&format!(
                    "youtube {video}: SABR as {name}: token {how}, bound to visitor {} and this video, player asked as {asked_as}",
                    fingerprint(&t.visitor)
                )),
                None => crate::note(&format!("youtube {video}: SABR as {name}: no token {how}")),
            }
            got.map(|t| t.streaming)
        };
        let itag = plan.format.itag;
        let reload = |_token: &str| -> Option<(String, Vec<u8>)> {
            drop_spare(video, ua);
            let again = self.each_source(video, tokens, |formats, theirs| {
                let p = formats.iter().filter_map(|g| crate::sabr::plan(&g.url)).find(|p| p.format.itag == itag);
                match p {
                    Some(p) if theirs == ua => Ok((p.url, p.ustreamer)),
                    _ => Err(Error::Refused("no SABR link for this client here".into())),
                }
            });
            again.ok()
        };
        let to = dir.join(format!("{video}.{}", f.ext()));
        let ask = crate::sabr::Ask { client, ua, to: &to, size: f.size, mint: &mint, reload: &reload, progress };
        let (_, first) = crate::sabr::fetch(&plan, &ask)?;
        crate::note(&format!("youtube {video}: served by SABR as {name}, first byte at {first} ms"));
        // A token taken is one bound right: the hold a refused one put on upgrades is lifted.
        if tokens.is_some_and(|t| !t.streaming.is_empty() && wants_pot(ua, t))
            && std::fs::remove_file(dir.join(NEED_PO)).is_ok()
        {
            crate::note("youtube: SABR took a minted token, so kept songs are fetched again at the best quality");
        }
        Ok(to)
    }

    /// Searches music videos; `more` continues a previous page.
    fn mint(&self, video: &str, anew: bool) -> std::result::Result<PoTokens, String> {
        // Minted with no visitor, the token was bound to the video and the player asked with no visitor ID:
        // the TV clients called that a bot.
        self.ensure_visitor();
        let t = self.mint_bound(video, &self.visitor(), anew)?;
        if !t.visitor.is_empty() && t.visitor != video {
            self.lock().visitor.clone_from(&t.visitor);
        }
        Ok(t)
    }

    /// Tokens for `video` bound to `visitor`, the one its player was asked as; refused if bound to another.
    fn mint_bound(&self, video: &str, visitor: &str, anew: bool) -> std::result::Result<PoTokens, String> {
        bound(*PO_TOKEN_SOURCE.get().ok_or("no token source")?, video, visitor, anew)
    }
}

/// The link [`YouTube::fetch`] would try first in a client's answer, to keep for later: the first sound file, with
/// the streaming token on. None where that is a stream of pieces, the client's files were refused, or the link
/// does not say when it runs out.
fn link_ahead(formats: &[Format], tokens: Option<&PoTokens>, ua: &'static str) -> Option<Link> {
    let f = formats.iter().find(|f| f.height == 0)?;
    if f.pieces || crate::sabr::is_sabr(&f.url) || ua.is_empty() || files_refused(ua) {
        return None;
    }
    let url = with_token(f, tokens, ua);
    Some(Link { until: expires(&url)?, ext: f.ext(), size: f.size, ready: f.ready, ua, url })
}

/// SABR's streaming token for `video`: the one held where not asked `fresh`, else one minted by `mint` for the
/// visitor the held tokens are bound to, so a new token never comes bound to another visitor than the player's.
/// A fresh one the same as the held one was refused already, so it is none.
fn sabr_token(
    video: &str,
    held: Option<&PoTokens>,
    fresh: bool,
    mint: impl FnOnce(&str, bool) -> std::result::Result<PoTokens, String>,
) -> Option<PoTokens> {
    if let Some(t) = held.filter(|t| !fresh && !t.streaming.is_empty()) {
        return Some(t.clone());
    }
    let visitor = held.map_or("", |t| t.visitor.as_str());
    match mint(visitor, fresh) {
        Ok(t) if !t.streaming.is_empty() && held.is_none_or(|h| !fresh || h.streaming != t.streaming) => Some(t),
        Ok(_) => None,
        Err(e) => {
            crate::note(&format!("youtube {video}: no SABR token: {e}"));
            None
        }
    }
}

/// What `source` mints for `video` and `visitor`, refused where it came bound to another visitor.
fn bound(source: PoTokenSource, video: &str, visitor: &str, anew: bool) -> std::result::Result<PoTokens, String> {
    let t = source(video, visitor, anew)?;
    if !visitor.is_empty() && t.visitor != visitor {
        return Err(format!("token bound to visitor {}, not {}", fingerprint(&t.visitor), fingerprint(visitor)));
    }
    Ok(t)
}

/// A short mark of a visitor ID for the log, the same for the same ID: not the ID itself.
fn fingerprint(visitor: &str) -> String {
    if visitor.is_empty() {
        return "none".into();
    }
    let h = visitor.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("#{:06x}", h & 0xff_ffff)
}

/// Marks that an upgrade failed as SABR wanted a PO token none could mint: each launch spent half a minute on
/// another song alike, so the mark holds over launches for [`AAC_RETRY`].
const NEED_PO: &str = "upgrades.need-po";

fn upgrades_need_po(dir: &Path) -> bool {
    std::fs::metadata(dir.join(NEED_PO))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < AAC_RETRY)
}

/// How long a kept AAC file marked best is left before opus is asked for again: YouTube often lists opus for a
/// video later, and once to a client it did not before.
const AAC_RETRY: Duration = Duration::from_secs(6 * 3600);

/// Whether the kept file `f` is done with: opus at 48 kHz marked best, or AAC marked best within [`AAC_RETRY`].
/// A mark alone once ended every upgrade, so AAC kept by a stream of pieces stayed AAC for good.
fn settled(f: &Path, mark: &Path) -> bool {
    let Ok(m) = std::fs::metadata(mark) else { return false };
    f.extension().is_some_and(|e| e == "webm")
        || m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < AAC_RETRY)
}

/// What a kept file holds, by how it is packed: YouTube's AAC is at 44.1 kHz, its opus at 48 kHz.
fn kept_kind(f: &Path) -> &'static str {
    match f.extension().and_then(|e| e.to_str()) {
        Some("webm") => "opus at 48 kHz",
        Some("m4a" | "aac") => "AAC at 44.1 kHz",
        _ => "of another kind",
    }
}

/// `formats` with the streaming token minted for the account session `sync` on their links, where `ua`'s files take one;
/// [`with_token`] then leaves them as they are.
fn account_token(mut formats: Vec<Format>, sync: &str, ua: &str) -> Vec<Format> {
    let Some(source) = PO_TOKEN_SOURCE.get() else { return formats };
    match source("", sync, false) {
        Ok(t) if !t.streaming.is_empty() && wants_pot(ua, &t) => {
            for f in formats.iter_mut().filter(|f| !f.url.contains("pot=")) {
                f.url = format!("{}{}pot={}", f.url, if f.url.contains('?') { '&' } else { '?' }, t.streaming);
            }
        }
        Ok(_) => {}
        Err(e) => crate::note(&format!("youtube: no streaming token for the account: {e}")),
    }
    formats
}

/// A file's link with the streaming token on it. Proxied mirror links (no `ua`) carry no signature, so they
/// take none.
fn with_token(f: &Format, tokens: Option<&PoTokens>, ua: &str) -> String {
    match tokens {
        Some(t) if !ua.is_empty() && !t.streaming.is_empty() && !f.url.contains("pot=") && wants_pot(ua, t) => {
            format!("{}{}pot={}", f.url, if f.url.contains('?') { '&' } else { '?' }, t.streaming)
        }
        _ => f.url.clone(),
    }
}

/// Whether the files of the client asking as `ua` take the streaming token, as yt-dlp's GVS_PO_TOKEN_POLICY has
/// it: the browsers and the PlayStation do, the phones and the headset not when the player was sent a token, the
/// visionOS headset and the televisions never: a token they want none of was refused 16 kB in on the owner's phone.
fn wants_pot(ua: &str, t: &PoTokens) -> bool {
    let Some(c) = PLAYER_CLIENTS.iter().chain(SIGNED_CLIENTS.iter()).find(|c| c.agent == ua) else { return true };
    match c.name {
        "VISIONOS" | "TVHTML5" | "IOS_PRODUCER" | "ANDROID_VR" => false,
        "ANDROID" | "IOS" => t.player.is_empty(),
        _ => true,
    }
}

fn jitter() -> f64 {
    let n = Instant::now().elapsed().subsec_nanos() ^ std::process::id().rotate_left(13);
    f64::from(n.wrapping_mul(2_654_435_761) >> 8) / f64::from(1u32 << 24)
}

/// `t`, noting `c` as the client to ask first next time.
/// How the log names a client: by its name, with its maker or version where another goes by the same name, and
/// whether an account asked.
fn who(c: &Client, signed: bool) -> String {
    let mut out = c.name.to_owned();
    if PLAYER_CLIENTS.iter().filter(|p| p.name == c.name).count() > 1 {
        let twin = PLAYER_CLIENTS.iter().take_while(|&p| p != c).any(|p| p.name == c.name && p.make == c.make);
        if c.make.is_empty() {
            out = format!("{out} {}", c.version);
        } else if twin && PLAYER_CLIENTS.iter().any(|p| p != c && p.name == c.name && p.version == c.version) {
            out = format!("{out} ({} {})", c.make, c.model);
        } else if twin {
            out = format!("{out} ({} {})", c.make, c.version);
        } else {
            out = format!("{out} ({})", c.make);
        }
    }
    if signed {
        out.push_str(", signed in");
    }
    out
}

fn won<T>(c: &Client, signed: bool, song: bool, t: T) -> T {
    // By the whole of it: three televisions go by one name.
    if let Some(i) = slot(c, signed) {
        if song {
            learn(|l| {
                l.won = Some(i);
                l.adverts[i] = 0;
                l.useless[i] = 0;
            });
        } else {
            WON.store(i, std::sync::atomic::Ordering::Relaxed);
        }
        FAILS[i].store(0, std::sync::atomic::Ordering::Relaxed);
    }
    t
}

/// Whether `c` is asked with no advert ahead: never as an account not yet known to be unpaid, which asks with
/// the adverts so that it keeps a paid account's fuller streams.
fn asks_ad_free(c: &Client, signed: bool) -> bool {
    let paid = signed && slot(c, signed).is_none_or(|s| !(1..HIGH_KBIT).contains(&learned().best[s]));
    c.ad_free && !paid
}

/// A player ask for `video`; `ad_free` says the adverts play elsewhere, so the answer comes with none ahead.
fn player_body(video: &str, sts: Option<u32>, ad_free: bool) -> Value {
    let mut body = json!({
        "videoId": video,
        "contentCheckOk": true,
        "racyCheckOk": true,
        "playbackContext": { "contentPlaybackContext": { "html5Preference": "HTML5_PREF_WANTS" } },
    });
    if let Some(sts) = sts {
        body["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"] = sts.into();
    }
    if ad_free {
        body["playbackContext"]["adPlaybackContext"] = json!({ "pyv": true });
    }
    body
}

/// Whether the link held for an advert is an opus file's, its advert not over yet.
fn has_opus_held(held: &Option<(Vec<Format>, &'static Client, bool)>) -> bool {
    held.as_ref().is_some_and(|(f, ..)| has_opus(f) && f.iter().any(|f| f.ready.is_some_and(|r| r > Instant::now())))
}

/// Whether a client's list holds an opus file, YouTube's 48 kHz sound.
fn has_opus(f: &[Format]) -> bool {
    f.iter().any(|f| f.height == 0 && !f.pieces && !f.low && f.codec == "opus")
}

/// How the log names a stream: `opus at 147 kbit/s, 48000 Hz`.
fn told(f: &Format) -> String {
    format!("{} at {} kbit/s, {} Hz", if f.codec.is_empty() { f.ext() } else { &f.codec }, f.bitrate / 1000, f.hz)
}

/// The sound taken first of a client's ranked `formats`, as the log names what a song comes as: the fullest
/// by bitrate is often the AAC listed above the opus that is taken.
fn leading(f: &[Format]) -> Option<&Format> {
    f.iter().find(|f| f.height == 0 && !f.pieces)
}

/// The fullest sound among a client's `formats`, none where it lists only pictures or pieces.
fn fullest(f: &[Format]) -> Option<&Format> {
    f.iter().filter(|f| f.height == 0 && !f.pieces && !f.low).max_by_key(|f| f.bitrate)
}

/// Whether a client's list holds sound as good as YouTube gives: opus, or a paid account's fuller stream. AAC at
/// 128 kbit/s and 44.1 kHz alone is not, nor a stream of pieces (AAC too), while another may list opus at 48 kHz.
fn good(f: &[Format]) -> bool {
    let mut sound = f.iter().filter(|f| f.height == 0 && !f.pieces && !f.low);
    sound.any(|f| f.codec == "opus" || f.bitrate >= u64::from(HIGH_KBIT) * 1000)
}

/// Notes what a client offered for a song, and once a session, what an account is offered at best.
fn offered(formats: &[Format], s: usize, c: &Client, signed: bool) {
    let Some(best) = fullest(formats) else { return };
    let kbit = u32::try_from(best.bitrate / 1000).unwrap_or(u32::MAX);
    learn(|l| l.best[s] = kbit);
    let mut told_of = OFFER_TOLD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if signed && !told_of.contains(&s) {
        told_of.push(s);
        let paid = if kbit >= HIGH_KBIT { "a paid account's stream" } else { "no more than anybody is given" };
        crate::note(&format!("youtube: the account is offered at best {} as {}, {paid}", told(best), who(c, signed)));
    }
}

/// The three small frames YouTube takes from a video at three places, as image files: a still picture with the
/// song under it shows the same in all three, a music video does not. Asked of the thumbnail server, in a few kB.
pub fn frames(video: &str) -> Result<[Vec<u8>; 3]> {
    if !valid_id(video) {
        return Err(Error::Parse("not a video ID"));
    }
    let one = |n: u8| crate::http::picture(&format!("https://i.ytimg.com/vi/{video}/{n}.jpg"));
    Ok([one(1)?, one(2)?, one(3)?])
}

/// Checks whether a video ID looks valid (11 chars, URL-safe base64 alphabet).
pub fn valid_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// What the other services put before a track's own name in the name of its kept file, and those of them that
/// are followed by its number alone.
const MARKED: [&str; 8] = ["am-", "bc-", "ht-", "ia-", "ig-", "mc-", "panik-", "vk-"];
const NUMBERED: [&str; 3] = ["au", "sc", "tidal"];

/// The video whose sound the kept file at `path` is, by its name. Another service's file is none, though its
/// name be as long as a video's: "am-20500182.m4a" is Audiomack's, and asked of YouTube finds nothing.
pub fn kept_id(path: &std::path::Path) -> Option<&str> {
    let stem = path.file_stem()?.to_str()?;
    let numbered = |mark: &&str| stem.strip_prefix(*mark).is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
    let other = MARKED.iter().any(|m| stem.starts_with(m)) || NUMBERED.iter().any(numbered);
    (valid_id(stem) && !other && matches!(path.extension()?.to_str()?, "m4a" | "webm" | "aac")).then_some(stem)
}

/// Why YouTube turned a player request down as a bot check, if it did.
pub fn bot_check(status: u16, v: &Value, raw: &str) -> Option<String> {
    if status == 429 {
        return Some("YouTube rate limit (HTTP 429)".into());
    }
    let play = &v["playabilityStatus"];
    let state = play["status"].as_str().unwrap_or("");
    let reason = play["reason"].as_str().unwrap_or("");
    if state == "LOGIN_REQUIRED" {
        return Some("YouTube requires login (bot detection)".into());
    }
    let r = reason.to_lowercase();
    if ["sign in", "bot", "unusual traffic", "automated", "verify", "confirm"].iter().any(|w| r.contains(w)) {
        return Some(format!("YouTube bot detection: {reason}"));
    }
    if v.is_null() && raw.len() > 100 {
        let mut end = raw.len().min(4096);
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        let head = raw[..end].to_lowercase();
        if ["consent.youtube", "captcha", "before you continue", "confirm your identity", "unusual traffic"]
            .iter()
            .any(|w| head.contains(w))
        {
            return Some("YouTube consent/captcha challenge".into());
        }
    }
    None
}

fn text(v: &Value) -> String {
    if let Some(s) = v["simpleText"].as_str() {
        return s.to_string();
    }
    v["runs"].as_array().map(|r| r.iter().filter_map(|x| x["text"].as_str()).collect()).unwrap_or_default()
}

/// "3:25" or "1:02:03" to seconds; None for live streams and junk.
fn clock(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    s.split(':').try_fold(0u32, |acc, p| Some(acc * 60 + p.trim().parse::<u32>().ok()?))
}

/// Whether a search reply carries a part for results, even an empty one.
fn searched(v: &Value) -> bool {
    !v["contents"].is_null() || !v["onResponseReceivedCommands"].is_null() || !v["estimatedResults"].is_null()
}

/// Videos in a search reply (`compactVideoRenderer` or `videoRenderer`),
/// in order, without live streams or repeats.
pub fn parse_search(v: &Value, cap: usize) -> Vec<Hit> {
    fn walk(v: &Value, out: &mut Vec<Hit>, seen: &mut HashSet<String>, cap: usize) {
        if out.len() >= cap {
            return;
        }
        match v {
            Value::Object(m) => {
                if let Some(r) =
                    m.get("compactVideoRenderer").or_else(|| m.get("videoRenderer")).filter(|r| r.is_object())
                {
                    let id = r["videoId"].as_str().unwrap_or("");
                    let title = text(&r["title"]);
                    let mut artist = text(&r["longBylineText"]);
                    if artist.is_empty() {
                        artist = text(&r["shortBylineText"]);
                    }
                    // Some clients give the length only on the picture, as its time overlay.
                    let overlay = r["thumbnailOverlays"].as_array().and_then(|o| {
                        o.iter().map(|x| text(&x["thumbnailOverlayTimeStatusRenderer"]["text"])).find(|t| !t.is_empty())
                    });
                    let length = Some(text(&r["lengthText"])).filter(|t| !t.is_empty()).or(overlay).unwrap_or_default();
                    if let Some(seconds) = clock(&length)
                        && valid_id(id)
                        && !title.is_empty()
                        && seen.insert(id.to_string())
                    {
                        out.push(Hit { id: id.to_string(), title, artist, seconds, art: named_art(r, id), isrc: None });
                    }
                    return;
                }
                m.values().for_each(|x| walk(x, out, seen, cap));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out, seen, cap)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(v, &mut out, &mut HashSet::new(), cap);
    out
}

/// The next page's token of the list a reply holds: that of its longest run of song rows (outside a shelf of
/// related things), from the last row or the shelf's own "continuations", so a chip bar's, a menu's or a
/// related shelf's token is never taken for it. A reply without song rows gives its first token.
pub fn continuation(v: &Value) -> Option<String> {
    let mut best: Option<(usize, Option<String>)> = None;
    lists(v, None, false, None, &mut best);
    match best {
        Some((_, token)) => token,
        None => first_token(v),
    }
}

/// What makes a row a song (or a playlist on the list of playlists).
const ROWS: [&str; 7] = [
    "musicResponsiveListItemRenderer",
    "playlistVideoRenderer",
    "videoRenderer",
    "compactVideoRenderer",
    "playlistPanelVideoRenderer",
    "musicTwoRowItemRenderer",
    "lockupViewModel",
];

/// Walks a reply for runs of rows; `owner` is the object holding an array, for its "continuations", and
/// `outer` the token closing the nearest array around it (a search's sections end with one).
fn lists<'a>(
    v: &'a Value,
    owner: Option<&'a Value>,
    aside: bool,
    outer: Option<&'a Value>,
    best: &mut Option<(usize, Option<String>)>,
) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                let aside = aside || k == "musicCarouselShelfRenderer" || k == "chipCloudRenderer";
                lists(x, Some(v), aside, outer, best);
            }
        }
        Value::Array(a) => {
            let tail = a.last().filter(|x| x.get("continuationItemRenderer").is_some());
            let rows = a.iter().filter(|x| ROWS.iter().any(|r| x.get(r).is_some())).count();
            if rows > 0 && !aside && best.as_ref().is_none_or(|b| rows > b.0) {
                let shelf = owner.and_then(|o| o.get("continuations"));
                let token = tail.or(shelf).or(outer).and_then(first_token);
                *best = Some((rows, token));
            }
            for x in a {
                lists(x, None, aside, tail.or(outer), best);
            }
        }
        _ => {}
    }
}

/// The first continuation token anywhere in a reply.
fn first_token(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => {
            if let Some(t) = m.get("nextContinuationData").and_then(|n| n["continuation"].as_str()) {
                return Some(t.to_string());
            }
            if let Some(t) = m.get("continuationCommand").and_then(|n| n["token"].as_str()) {
                return Some(t.to_string());
            }
            m.values().find_map(first_token)
        }
        Value::Array(a) => a.iter().find_map(first_token),
        _ => None,
    }
}

/// A form-encoded query split into decoded pairs.
pub fn form(q: &str) -> Vec<(String, String)> {
    q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect()
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A link with its signature and `n` value unlocked by the player script.
/// Whether `c` wants the eight digit stamp of the `tcl` player: the TV clients but the Samsung's, as yt-dlp has.
fn sts_v8(c: &Client) -> bool {
    c.name.starts_with("TVHTML5") && c.make != "Samsung"
}

fn unlocked(f: Format, tcl: bool) -> Result<Format> {
    if let Some(p) = crate::sabr::plan(&f.url) {
        // The streaming link SABR asks on carries its own `n` value.
        let inner = unlocked(Format { url: p.url, sig: None, ..f.clone() }, tcl)?;
        return Ok(Format { url: crate::sabr::with_url(&f.url, &inner.url), ..f });
    }
    if f.pieces {
        // A playlist link carries the value as a step of its path.
        let Some(n) = f.url.split_once("/n/").and_then(|(_, rest)| rest.split('/').next()) else { return Ok(f) };
        let (_, new) = crate::cipher::solve_as(tcl, None, &unescape(n))?;
        let url =
            if new.is_empty() { f.url.clone() } else { f.url.replacen(&format!("/n/{n}/"), &format!("/n/{new}/"), 1) };
        return Ok(Format { url, ..f });
    }
    let n = f.url.split(['?', '&']).find_map(|kv| kv.strip_prefix("n=")).map(unescape);
    if f.sig.is_none() && n.is_none() {
        return Ok(f);
    }
    let (sig, n_new) =
        crate::cipher::solve_as(tcl, f.sig.as_ref().map(|(s, _)| s.as_str()), n.as_deref().unwrap_or(""))?;
    let mut url = f.url.clone();
    if let (Some(old), false) = (&n, n_new.is_empty()) {
        url = url.replacen(&format!("n={}", crate::soundcloud::encode(old)), &format!("n={n_new}"), 1);
        url = url.replacen(&format!("n={old}"), &format!("n={n_new}"), 1);
    }
    if let Some((_, sp)) = &f.sig {
        if sig.is_empty() {
            return Err(Error::Refused("The player script gave no signature".into()));
        }
        url.push_str(&format!("&{sp}={}", crate::soundcloud::encode(&sig)));
    }
    Ok(Format { url, sig: None, ..f })
}

/// The bitrate from which an AAC stream is a paid account's fuller one, not the ordinary 128 kbit/s.
const PAID_AAC: u64 = 192_000;

fn rank(mut f: Vec<Format>) -> Vec<Format> {
    // Opus before the ordinary AAC at 44.1 kHz, whatever bitrate each is listed at: the AAC's is often listed the
    // higher, which took it over the opus beside it. A paid account's 256 kbit/s AAC is fuller and goes first.
    // Then the fullest, then the one at the output's 48 kHz. A thin stream only when nothing else is.
    let plain_aac = |f: &Format| f.m4a && f.bitrate < PAID_AAC;
    f.sort_by(|a, b| {
        a.low.cmp(&b.low).then(plain_aac(a).cmp(&plain_aac(b))).then(b.bitrate.cmp(&a.bitrate)).then(b.hz.cmp(&a.hz))
    });
    f
}

/// What a listed audio stream holds: its rate, its codec, and whether it is thin.
fn sound_of(f: &Value, mime: &str) -> (u32, String, bool) {
    let hz = f["audioSampleRate"].as_str().and_then(|n| n.parse().ok()).unwrap_or(0);
    let codec = mime.split_once("codecs=").map_or("", |c| c.1).trim_matches(|c| c == '"' || c == ' ').to_string();
    let quality = f["audioQuality"].as_str().unwrap_or("");
    let thin_itag = matches!(f["itag"].as_u64(), Some(139 | 599 | 600));
    let low = codec.contains("40.5")
        || codec.contains("40.29")
        || thin_itag
        || quality.contains("ULTRALOW")
        || quality == "AUDIO_QUALITY_LOW"
        || f["isDrc"].as_bool() == Some(true)
        || f["xtags"].as_str().is_some_and(|x| x.contains("drc"))
        || (hz > 0 && hz < 44_100);
    (hz, codec, low)
}

/// Whether a client's list holds a full sound: a full audio stream, or a stream of pieces that has one.
fn full(f: &[Format]) -> bool {
    let sound = || f.iter().filter(|f| f.height == 0 && !f.pieces);
    f.iter().any(|f| f.pieces) || sound().next().is_none() || sound().any(|f| !f.low)
}

/// A stream link on the other servers it says hold the file: a link names the nearest first, often one inside
/// the phone company's network, which not every connection reaches.
pub(crate) fn elsewhere(url: &str) -> Vec<String> {
    let Some((head, rest)) = url.split_once("://") else { return Vec::new() };
    let Some((host, tail)) = rest.split_once('/') else { return Vec::new() };
    let Some((front, domain)) = host.split_once("---").and_then(|(f, h)| Some((f, h.split_once('.')?.1))) else {
        return Vec::new();
    };
    // A file's link says these in its query, the link of a piece of a playlist in its path, as `/mn/a,b/`.
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let value = |key: &str| {
        let asked = query.split('&').find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='));
        let mut parts = path.split('/');
        let named = asked.or_else(|| parts.find(|p| *p == key).and_then(|_| parts.next()));
        named.unwrap_or_default().to_string()
    };
    let mark = if query.is_empty() { "" } else { "&fallback_count=1" };
    // The numbered front is the one that serves there; the link's own front is only sent back to the first.
    let fronts = [format!("rr{}", value("fvip")), format!("r{}", value("fvip")), front.to_string()];
    let mut out: Vec<String> = Vec::new();
    for node in value("mn").replace("%2C", ",").split(',').skip(1).filter(|n| !n.is_empty()) {
        for front in &fronts {
            let link = format!("{head}://{front}---{node}.{domain}/{tail}{mark}");
            if !out.contains(&link) {
                out.push(link);
            }
        }
    }
    out
}

/// Where a player reply keeps the captions a person wrote, in the form that carries times.
fn caption_link(v: &Value) -> Option<String> {
    let tracks = v["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"].as_array()?;
    // A person's captions first, Georgian ones first among those; a machine's by ear ("asr") only where there
    // are none: for a song in a tongue no site has, they are often the only words there are.
    let by_ear = |t: &&Value| t["kind"].as_str() == Some("asr");
    let ka = |t: &&Value| t["languageCode"].as_str().is_some_and(|l| l == "ka" || l.starts_with("ka-"));
    let pick = tracks
        .iter()
        .filter(|t| !by_ear(t))
        .find(ka)
        .or_else(|| tracks.iter().find(|t| !by_ear(t)))
        .or_else(|| tracks.iter().find(by_ear))?;
    let link = pick["baseUrl"].as_str()?;
    // The link names its kind: "kind=asr" for one made by ear, which is how [`captions`] tells them apart.
    let kind = if by_ear(&pick) && !link.contains("kind=asr") { "&kind=asr" } else { "" };
    // The link may name its own format ("fmt=srv3", XML), which YouTube takes over one put after it: dropped.
    let (path, query) = link.split_once('?').unwrap_or((link, ""));
    let kept: Vec<&str> = query.split('&').filter(|p| !p.is_empty() && !p.starts_with("fmt=")).collect();
    Some(format!("{path}?{}{kind}&fmt=json3", kept.join("&")))
}

/// Caption links from the player replies downloads were given, by video, for every session: the lyrics' own
/// session asking again was refused as a bot where the deck's download had the link, with its token, in hand.
static CAPTION_LINKS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, String>>> =
    std::sync::LazyLock::new(Mutex::default);

/// Whether a player reply says the video plays for the client asked.
fn playable(v: &Value) -> bool {
    v["playabilityStatus"]["status"].as_str() == Some("OK")
}

/// Whether captions' link (see [`caption_link`]) is of those a machine made by ear.
fn caption_link_by_ear(link: &str) -> bool {
    link.contains("kind=asr")
}

/// A captions link that asks for a token to be shown ("exp=xpe") answers with nothing without one: the
/// video's token, as the player was asked with, is put on it, and the client it is for.
fn caption_link_with(link: &str, tokens: Option<&PoTokens>, client: &str) -> String {
    let asks = link.split(['?', '&']).any(|p| p.strip_prefix("exp=").is_some_and(|e| e.split(',').any(|e| e == "xpe")));
    match tokens.map(|t| t.player.as_str()).filter(|t| asks && !t.is_empty() && !link.contains("&pot=")) {
        Some(t) => format!("{link}&pot={t}&c={client}"),
        None => link.to_owned(),
    }
}

/// The LRC tag on the first line of captions a machine made by ear: not a person's words, so kept only until
/// those are found.
pub const BY_EAR: &str = "[re:YouTube captions by ear]";

/// Whether captions' text ([`YouTube::captions`]) was made by ear rather than written by a person.
pub fn by_ear(text: &str) -> bool {
    text.lines().next().is_some_and(|l| l.trim() == BY_EAR)
}

/// Captions as timed lyrics, a line to each: None when they are too few to be a song's words.
fn caption_lines(v: &Value) -> Option<String> {
    let mut out = String::new();
    let mut lines = 0;
    for event in v["events"].as_array()? {
        let Some(at) = event["tStartMs"].as_u64() else { continue };
        let said: String = event["segs"].as_array().into_iter().flatten().filter_map(|s| s["utf8"].as_str()).collect();
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        let said = said.trim_matches(|c: char| c == '\u{266a}' || c == '\u{266b}' || c.is_whitespace());
        // What is told of the sound, "[Music]", is not sung.
        if said.is_empty() || (said.starts_with('[') && said.ends_with(']')) {
            continue;
        }
        out += &format!("[{:02}:{:02}.{:02}]{said}\n", at / 60_000, at / 1000 % 60, at / 10 % 100);
        lines += 1;
    }
    (lines >= 8).then_some(out)
}

/// Audio URLs of a player reply, best first; scrambled ones carry what unlocks them.
/// The longest a download waits for the adverts ahead of a video.
const ADVERTS: f64 = 45.0;

/// How long the adverts ahead of a video play, or until they can be skipped: its links are refused until then.
pub fn advert(v: &Value) -> Duration {
    fn each(v: &Value, secs: &mut f64) {
        match v {
            Value::Object(m) => {
                if let Some(ad) = m.get("instreamVideoAdRenderer") {
                    let length = ad["playerVars"].as_str().and_then(|q| {
                        form(q)
                            .into_iter()
                            .find(|(k, _)| k == "length_seconds")
                            .and_then(|(_, n)| n.parse::<f64>().ok())
                    });
                    *secs += ad["skipOffsetMilliseconds"].as_f64().map(|ms| ms / 1000.0).or(length).unwrap_or(0.0);
                } else {
                    m.values().for_each(|v| each(v, secs));
                }
            }
            Value::Array(a) => a.iter().for_each(|v| each(v, secs)),
            _ => {}
        }
    }
    let mut secs = 0.0;
    let first =
        |p: &&Value| p["adPlacementRenderer"]["config"]["adPlacementConfig"]["kind"] == "AD_PLACEMENT_KIND_START";
    let ahead =
        |s: &&Value| s["adSlotRenderer"]["adSlotMetadata"]["triggerEvent"] == "SLOT_TRIGGER_EVENT_BEFORE_CONTENT";
    v["adPlacements"].as_array().into_iter().flatten().filter(first).for_each(|p| each(p, &mut secs));
    v["adSlots"].as_array().into_iter().flatten().filter(ahead).for_each(|s| each(s, &mut secs));
    Duration::from_secs_f64(secs.clamp(0.0, ADVERTS).ceil())
}

pub fn player_formats(v: &Value) -> Result<Vec<Format>> {
    let state = v["playabilityStatus"]["status"].as_str().unwrap_or("");
    if state != "OK" {
        let why = v["playabilityStatus"]["reason"].as_str().filter(|s| !s.is_empty()).unwrap_or(state);
        return Err(Error::Refused(format!("YouTube: {why}")));
    }
    let pieces = v["streamingData"]["hlsManifestUrl"].as_str().filter(|u| !u.is_empty());
    let list = v["streamingData"]["adaptiveFormats"].as_array().map_or(&[][..], Vec::as_slice);
    if list.is_empty() && pieces.is_none() {
        return Err(Error::Parse("no formats"));
    }
    let wait = advert(v);
    let ready = (!wait.is_zero()).then(|| Instant::now() + wait);
    let mut f: Vec<Format> = list
        .iter()
        .filter_map(|f| {
            let mime = f["mimeType"].as_str()?;
            mime.starts_with("audio/").then_some(())?;
            let (url, sig) = match (f["url"].as_str(), f["signatureCipher"].as_str()) {
                (Some(u), _) => (u.to_string(), None),
                (None, Some(cipher)) => {
                    let q = form(cipher);
                    let get = |k: &str| q.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
                    (get("url")?, Some((get("s")?, get("sp").unwrap_or_else(|| "signature".into()))))
                }
                // No link of its own: the client is served by SABR, asked on the reply's one streaming link.
                (None, None) => (crate::sabr::link(v, f)?, None),
            };
            let (hz, codec, low) = sound_of(f, mime);
            Some(Format {
                url,
                sig,
                m4a: mime.contains("mp4"),
                bitrate: f["averageBitrate"].as_u64().or_else(|| f["bitrate"].as_u64()).unwrap_or(0),
                hz,
                codec,
                low,
                size: f["contentLength"].as_str().and_then(|n| n.parse().ok()),
                pieces: false,
                ready,
                height: 0,
                fast: false,
            })
        })
        .collect();
    f = rank(f);
    // A plain file is the quicker start: SABR's formats are taken only where the client offers no file.
    f.sort_by_key(|g| crate::sabr::is_sabr(&g.url));
    f.extend(videos(list, ready));
    // The stream of pieces comes last: it carries the picture too, so it is the larger download.
    if let Some(link) = pieces {
        f.push(Format {
            url: link.to_string(),
            sig: None,
            m4a: false,
            bitrate: 0,
            hz: 0,
            codec: String::new(),
            low: false,
            size: None,
            pieces: true,
            ready,
            height: 0,
            fast: false,
        });
    }
    if f.is_empty() {
        return Err(Error::Refused("YouTube: no plain audio stream for this client".into()));
    }
    Ok(f)
}

/// Bytes of a streamed picture read to try its link.
const PROBE: u64 = 64 << 10;

/// Lines of picture the videos fetched keep to: below is too soft even to start with, above too heavy for a phone.
pub const VIDEO_LINES: (u32, u32) = (360, 1080);

/// The picture-only streams of a player reply within `VIDEO_LINES`, tallest first and, at one height and frame
/// rate, in the codecs phones decode in hardware most widely; a few are kept, as each costs an unlock.
fn videos(list: &[Value], ready: Option<Instant>) -> Vec<Format> {
    videos_in(list, ready, &video_codecs())
}

/// [`videos`] in the codecs of `order`, best first; at one codec the lighter stream goes first.
fn videos_in(list: &[Value], ready: Option<Instant>, order: &[VideoCodec]) -> Vec<Format> {
    let mut v: Vec<(usize, Format)> = list
        .iter()
        .filter_map(|f| {
            let mime = f["mimeType"].as_str()?;
            mime.starts_with("video/").then_some(())?;
            let height = u32::try_from(f["height"].as_u64()?).ok()?;
            (VIDEO_LINES.0..=VIDEO_LINES.1).contains(&height).then_some(())?;
            let codec = order.iter().position(|&c| Some(c) == VideoCodec::of(mime))?;
            let (url, sig) = match f["url"].as_str() {
                Some(u) => (u.to_string(), None),
                None => {
                    let q = form(f["signatureCipher"].as_str()?);
                    let get = |k: &str| q.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
                    (get("url")?, Some((get("s")?, get("sp").unwrap_or_else(|| "signature".into()))))
                }
            };
            let format = Format {
                url,
                sig,
                m4a: mime.contains("mp4"),
                bitrate: f["bitrate"].as_u64().unwrap_or(0),
                hz: 0,
                codec: String::new(),
                low: false,
                size: f["contentLength"].as_str().and_then(|n| n.parse().ok()),
                pieces: false,
                ready,
                height,
                fast: f["fps"].as_u64().is_some_and(|r| r > 31),
            };
            Some((codec, format))
        })
        .collect();
    v.sort_by_key(|(codec, f)| (std::cmp::Reverse(f.height), f.fast, *codec, f.bitrate));
    v.dedup_by_key(|(_, f)| (f.height, f.fast));
    v.into_iter().map(|(_, f)| f).take(6).collect()
}

/// Audio of a Piped `/streams` reply, best first.
pub fn piped_formats(v: &Value) -> Vec<Format> {
    let f = v["audioStreams"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let mime = s["mimeType"].as_str().unwrap_or("").to_lowercase();
                    let codec = s["codec"].as_str().unwrap_or("").to_lowercase();
                    Some(Format {
                        sig: None,
                        url: s["url"].as_str().filter(|u| !u.is_empty())?.to_string(),
                        m4a: mime.contains("mp4") || codec.starts_with("mp4a"),
                        bitrate: s["bitrate"].as_u64().unwrap_or(0),
                        hz: 0,
                        low: codec.contains("40.5") || s["bitrate"].as_u64().is_some_and(|b| b > 0 && b < 64_000),
                        codec: codec.clone(),
                        size: s["contentLength"].as_u64().filter(|&n| n > 0),
                        pieces: false,
                        ready: None,
                        height: 0,
                        fast: false,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    rank(f)
}

/// The widest picture a search answer names for its video, which is there as it is named; `mqdefault` where it
/// names none. No request is made to learn which sizes a video has.
fn named_art(r: &Value, id: &str) -> String {
    let named = r["thumbnail"]["thumbnails"].as_array().into_iter().flatten();
    let widest = named
        .filter(|t| t["url"].as_str().is_some_and(|u| u.starts_with("https://")))
        .max_by_key(|t| t["width"].as_u64().unwrap_or(0));
    widest.and_then(|t| t["url"].as_str()).map_or_else(|| art(id, "mqdefault"), str::to_owned)
}

/// A video's picture in one of YouTube's sizes: `mqdefault` is small and there for every video,
/// `hq720` and `maxresdefault` are large and there for most; none of the three is boxed in black bars.
pub fn art(id: &str, size: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/{size}.jpg")
}

/// Each video's picture formats lately answered, with the agent asked: read again until the links run out.
type Kept = std::collections::HashMap<String, (u64, &'static str, Vec<Format>)>;
static PICTURES: Mutex<Option<Kept>> = Mutex::new(None);
/// How long a video's formats are kept where a link does not say when it runs out.
const PICTURE_KEPT: u64 = 5 * 3600;

fn pictures_file() -> Option<PathBuf> {
    LEARNED_AT.get().and_then(|p| p.parent()).map(|d| d.join("youtube-pictures.tsv"))
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The agent kept in the file, as one of the clients' own.
fn agent_named(a: &str) -> &'static str {
    PLAYER_CLIENTS.iter().map(|c| c.agent).find(|x| *x == a).unwrap_or("")
}

fn format_line(f: &Format) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        f.height,
        u8::from(f.fast),
        u8::from(f.pieces),
        u8::from(f.m4a),
        f.size.unwrap_or(0),
        f.url
    )
}

fn format_of(t: &str) -> Option<Format> {
    let mut p = t.splitn(6, '|');
    let (h, fast, pieces, m4a, size, url) = (p.next()?, p.next()?, p.next()?, p.next()?, p.next()?, p.next()?);
    let size: u64 = size.parse().ok()?;
    Some(Format {
        url: url.to_owned(),
        sig: None,
        m4a: m4a == "1",
        bitrate: 0,
        hz: 0,
        codec: String::new(),
        low: false,
        size: (size > 0).then_some(size),
        pieces: pieces == "1",
        ready: None,
        height: h.parse().ok()?,
        fast: fast == "1",
    })
}

fn with_pictures<T>(
    f: impl FnOnce(&mut std::collections::HashMap<String, (u64, &'static str, Vec<Format>)>) -> T,
) -> T {
    let mut all = PICTURES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let map = all.get_or_insert_with(|| {
        let text = pictures_file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let now = unix_secs();
        let mut m = std::collections::HashMap::new();
        for l in text.lines() {
            let mut p = l.split('\t');
            let (Some(v), Some(until), Some(ua)) = (p.next(), p.next(), p.next()) else { continue };
            let Ok(until) = until.parse::<u64>() else { continue };
            let formats: Vec<Format> = p.filter_map(format_of).collect();
            if until > now && !formats.is_empty() {
                m.insert(v.to_owned(), (until, agent_named(ua), formats));
            } else {
                m.remove(v);
            }
        }
        m
    });
    f(map)
}

fn save_pictures(all: &std::collections::HashMap<String, (u64, &'static str, Vec<Format>)>) {
    let Some(p) = pictures_file() else { return };
    let mut text = String::new();
    for (v, (until, ua, formats)) in all {
        let f: Vec<String> = formats.iter().map(format_line).collect();
        text.push_str(&format!("{v}\t{until}\t{ua}\t{}\n", f.join("\t")));
    }
    let _ = std::fs::write(p, text);
}

/// The picture formats kept for `video` while their links hold.
fn kept_picture(video: &str) -> Option<(Vec<Format>, &'static str)> {
    let now = unix_secs();
    with_pictures(|m| m.get(video).filter(|(until, ..)| *until > now).map(|(_, ua, f)| (f.clone(), *ua)))
}

/// Keeps `video`'s unlocked picture formats until the soonest of their links runs out, at most [`PICTURE_KEPT`].
fn keep_picture(video: &str, formats: &[Format], ua: &'static str) {
    let pictures: Vec<Format> = formats
        .iter()
        // The playlist of pieces has no height of its own, yet is what a picture is first streamed from.
        .filter(|f| (f.height > 0 || f.pieces) && f.sig.is_none())
        .cloned()
        .map(|f| Format { ready: None, ..f })
        .collect();
    if pictures.is_empty() {
        return;
    }
    let now = unix_secs();
    let ends = |u: &str| {
        let q = u.split_once('?').map_or("", |x| x.1);
        q.split('&')
            .find_map(|p| p.strip_prefix("expire="))
            .or_else(|| u.split_once("/expire/").and_then(|x| x.1.split('/').next()))?
            .parse::<u64>()
            .ok()
    };
    let until =
        pictures.iter().filter_map(|f| ends(&f.url)).min().unwrap_or(now + PICTURE_KEPT).min(now + PICTURE_KEPT);
    let until = until.saturating_sub(120);
    if until <= now {
        return;
    }
    with_pictures(|m| {
        m.retain(|_, (u, ..)| *u > now);
        m.insert(video.to_owned(), (until, ua, pictures));
        save_pictures(m);
    });
}

fn forget_picture(video: &str) {
    with_pictures(|m| {
        if m.remove(video).is_some() {
            save_pictures(m);
        }
    });
}

static LOSSLESS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Marks a video whose song plays from a lossless copy elsewhere (TIDAL): its YouTube file is not fetched again.
pub fn lossless_from_elsewhere(video: &str) {
    let mut all = LOSSLESS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !all.iter().any(|v| v == video) {
        all.push(video.to_owned());
    }
}

fn lossless_elsewhere(video: &str) -> bool {
    LOSSLESS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|v| v == video)
}

#[cfg(test)]
mod named_art_tests {
    use serde_json::json;

    #[test]
    fn a_row_takes_the_widest_picture_its_answer_names() {
        let r = json!({"thumbnail": {"thumbnails": [
            {"url": "https://i.ytimg.com/vi/abcdefghijk/hqdefault.jpg?a", "width": 480},
            {"url": "https://i.ytimg.com/vi/abcdefghijk/hq720.jpg?b", "width": 1280},
            {"url": "//no-scheme/x.jpg", "width": 4000}]}});
        assert_eq!(super::named_art(&r, "abcdefghijk"), "https://i.ytimg.com/vi/abcdefghijk/hq720.jpg?b");
        assert_eq!(super::named_art(&json!({}), "abcdefghijk"), super::art("abcdefghijk", "mqdefault"));
    }
}

#[cfg(test)]
mod refused_tests {
    use super::*;

    #[test]
    fn a_refused_file_moves_to_another_clients_answer_of_any_file() {
        let file = |pieces| Format {
            url: String::new(),
            sig: None,
            m4a: false,
            bitrate: 0,
            hz: 0,
            codec: String::new(),
            low: false,
            size: Some(1),
            pieces,
            ready: None,
            height: 0,
            fast: false,
        };
        let now = Instant::now();
        let all: Vec<Spare> =
            vec![("v".into(), "remix", vec![file(false)], now), ("v".into(), "vision", vec![file(false)], now)];
        assert!(other_answer_in(&all, "v", "remix"), "VISIONOS answered: its file is taken from 0");
        assert!(!other_answer_in(&all[..1], "v", "remix"), "only the refused client's own answer");
        assert!(!other_answer_in(&all, "w", "remix"), "another song's answers are no use");
        let pieces: Vec<Spare> = vec![("v".into(), "vision", vec![file(true)], now)];
        assert!(!other_answer_in(&pieces, "v", "remix"), "a stream of pieces is not a file");
    }

    #[test]
    fn a_403_names_the_client_whose_link_it_was() {
        let url = "https://r1.googlevideo.com/videoplayback?expire=1&c=WEB_REMIX&itag=251";
        assert_eq!(refused_client(url, 403), Some("WEB_REMIX"));
        assert_eq!(refused_client(url, 500), None, "a server's trouble is not the client's");
        assert_eq!(refused_client("https://r1.googlevideo.com/videoplayback?itag=251", 403), None);
    }
}

#[cfg(test)]
mod front_wait_tests {
    use super::*;

    #[test]
    fn a_ready_link_waits_nothing() {
        let now = Instant::now();
        assert_eq!(front_wait(None, now), Some(Duration::ZERO));
        assert_eq!(front_wait(Some(now), now + Duration::from_secs(1)), Some(Duration::ZERO));
    }

    #[test]
    fn an_advert_is_waited_out_up_to_the_most() {
        let now = Instant::now();
        assert_eq!(front_wait(Some(now + Duration::from_secs(6)), now), Some(Duration::from_secs(6)));
        assert_eq!(front_wait(Some(now + FRONT_WAIT_MAX + Duration::from_secs(1)), now), None);
    }
}

#[cfg(test)]
mod advert_tests {
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn waits_out_the_advert_ahead_of_a_video() {
        let ad = |v: serde_json::Value| json!({ "adPlacementRenderer": { "config": { "adPlacementConfig": { "kind": "AD_PLACEMENT_KIND_START" } }, "renderer": v } });
        let skippable =
            json!({ "instreamVideoAdRenderer": { "skipOffsetMilliseconds": 5000, "playerVars": "length_seconds=30" } });
        let whole = json!({ "instreamVideoAdRenderer": { "playerVars": "a=b&length_seconds=15" } });
        assert_eq!(super::advert(&json!({})), Duration::ZERO);
        assert_eq!(super::advert(&json!({ "adPlacements": [ad(skippable.clone())] })), Duration::from_secs(5));
        assert_eq!(
            super::advert(&json!({ "adPlacements": [ad(skippable), ad(whole.clone())] })),
            Duration::from_secs(20)
        );
        let late = json!({ "adPlacementRenderer": { "config": { "adPlacementConfig": { "kind": "AD_PLACEMENT_KIND_END" } }, "renderer": whole } });
        assert_eq!(super::advert(&json!({ "adPlacements": [late] })), Duration::ZERO);
    }
}

#[cfg(test)]
mod signed_tests {
    /// `DJSUGAR_COOKIES=<a cookies.txt> DJSUGAR_VIDEO=<id> cargo test -p sugar-net -- fetches_as_an_account --ignored`
    #[test]
    #[ignore = "network"]
    fn fetches_as_an_account() {
        let (Ok(file), Ok(video)) = (std::env::var("DJSUGAR_COOKIES"), std::env::var("DJSUGAR_VIDEO")) else { return };
        let jar = std::fs::read_to_string(file).unwrap();
        let rows = jar.lines().filter(|l| !l.starts_with("# ")).map(|l| l.split('\t').collect::<Vec<_>>());
        let cookies: Vec<String> = rows
            .filter(|r| r.len() == 7 && r[0].ends_with("youtube.com"))
            .map(|r| format!("{}={}", r[5], r[6]))
            .collect();
        crate::notes_to(|note| println!("{note}"));
        let yt = super::YouTube::new("US", "");
        yt.sign(&cookies.join("; "));
        let dir = std::env::temp_dir().join("djsugar-signed");
        let _ = std::fs::remove_dir_all(&dir);
        if let Ok(show) = std::env::var("DJSUGAR_SHOW") {
            let _ = yt.each_source(&video, None, |formats, ua| -> crate::Result<()> {
                let text: Vec<String> = formats.iter().map(|f| format!("{ua}\n{}", f.url)).collect();
                std::fs::write(&show, text.join("\n")).unwrap();
                Err(crate::Error::Stopped)
            });
            return;
        }
        let only = std::env::var("DJSUGAR_PIECES").is_ok();
        let to = if only {
            let got = yt.each_source(&video, None, |formats, ua| {
                let f = formats.into_iter().find(|f| f.pieces).ok_or(crate::Error::Parse("no stream of pieces"))?;
                std::fs::create_dir_all(&dir).unwrap();
                crate::hls::fetch(&f.url, &[("User-Agent", ua)], &dir.join(&video), &|_, _| true)
            });
            got.unwrap()
        } else {
            yt.fetch(&video, &dir, &|_, _| true).unwrap()
        };
        println!("{} {} bytes", to.display(), std::fs::metadata(&to).unwrap().len());
    }
}

#[cfg(test)]
mod elsewhere_tests {
    #[test]
    fn a_link_is_tried_on_the_other_servers_it_names() {
        let link =
            "https://rr2---sn-aaa-5uis.googlevideo.com/videoplayback?expire=1&mn=sn-aaa-5uis%2Csn-bbb&fvip=4&x=y";
        let other = super::elsewhere(link);
        assert_eq!(
            other[0],
            "https://rr4---sn-bbb.googlevideo.com/videoplayback?expire=1&mn=sn-aaa-5uis%2Csn-bbb&fvip=4&x=y&fallback_count=1"
        );
        assert_eq!(other.len(), 3);
        assert!(super::elsewhere("https://example.com/a?mn=x").is_empty());
    }

    #[test]
    fn a_piece_of_a_playlist_is_tried_on_the_other_servers_its_path_names() {
        let piece = "https://rr2---sn-aaa-5uis.googlevideo.com/videoplayback/id/abc/itag/230/mn/sn-aaa-5uis,sn-bbb/mvi/2/\
                     fvip/4/sig/xyz/playlist/index.m3u8/sq/3/dur/5.000/file/seg.ts";
        let other = super::elsewhere(piece);
        assert_eq!(
            other,
            ["rr4", "r4", "rr2"].map(|front| piece.replacen("rr2---sn-aaa-5uis", &format!("{front}---sn-bbb"), 1))
        );
        let one = "https://rr2---sn-aaa.googlevideo.com/videoplayback/id/abc/mn/sn-aaa/fvip/4/file/seg.ts";
        assert!(super::elsewhere(one).is_empty(), "held by one server alone");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pacing_letting_go_is_not_now_not_a_failure() {
        use super::{Error, LET_GO, let_go, upgrade_due};
        assert!(let_go(&Error::Refused(LET_GO.into())));
        assert!(!let_go(&Error::Refused("All InnerTube clients failed".into())));
        assert!(!let_go(&Error::Stopped));
        let t = std::time::Instant::now();
        let m = std::time::Duration::from_secs(60);
        assert!(upgrade_due(None, t, true), "the first goes once idle");
        assert!(!upgrade_due(None, t, false), "never while busy or warm");
        assert!(!upgrade_due(Some(t), t + m, true), "one a minute ago: wait");
        assert!(upgrade_due(Some(t), t + 5 * m, true));
    }

    use super::*;

    #[test]
    fn a_sabr_token_minted_anew_stays_bound_to_the_players_visitor() {
        // As minted on the phone for one MWEB answer: the visitor its player was asked as, and its tokens.
        let held =
            PoTokens { player: "MnQ_p1".into(), streaming: "MnQ_s1".into(), visitor: "CgtWaXNpdG9yMQ%3D%3D".into() };
        let never = |_: &str, _: bool| -> std::result::Result<PoTokens, String> { panic!("no mint for a held token") };
        assert_eq!(sabr_token("abcdefghijk", Some(&held), false, never), Some(held.clone()));
        let asked = std::cell::RefCell::new(Vec::new());
        let anew = |v: &str, fresh: bool| {
            asked.borrow_mut().push((v.to_owned(), fresh));
            Ok(PoTokens { streaming: "MnQ_s2".into(), ..held.clone() })
        };
        let got = sabr_token("abcdefghijk", Some(&held), true, anew).unwrap();
        assert_eq!(got.streaming, "MnQ_s2");
        assert_eq!(asked.into_inner(), vec![(held.visitor.clone(), true)], "bound to the player's visitor, anew");
        // The 0 ms "fresh" mint of the owner's log: the refused token handed back again is no token.
        let same = |_: &str, _: bool| Ok(held.clone());
        assert_eq!(sabr_token("abcdefghijk", Some(&held), true, same), None);
        assert_eq!(sabr_token("abcdefghijk", Some(&held), true, |_, _| Err("page gone".into())), None);
    }

    #[test]
    fn a_token_bound_to_another_visitor_is_refused() {
        static BOUND: Mutex<String> = Mutex::new(String::new());
        fn source(video: &str, visitor: &str, _: bool) -> std::result::Result<PoTokens, String> {
            let v = BOUND.lock().unwrap().clone();
            Ok(PoTokens {
                player: video.into(),
                streaming: "s".into(),
                visitor: if v.is_empty() { visitor.into() } else { v },
            })
        }
        assert_eq!(bound(source, "abcdefghijk", "CgtB", true).unwrap().visitor, "CgtB");
        *BOUND.lock().unwrap() = "CgtOther".into();
        let e = bound(source, "abcdefghijk", "CgtB", true).unwrap_err();
        assert!(e.contains(&fingerprint("CgtOther")) && !e.contains("CgtB"), "named by marks, not IDs: {e}");
        *BOUND.lock().unwrap() = String::new();
        assert_eq!(fingerprint(""), "none");
        assert_eq!(fingerprint("CgtB"), fingerprint("CgtB"));
        assert_ne!(fingerprint("CgtB"), fingerprint("CgtC"));
    }

    #[test]
    fn the_default_headset_of_ytdlp_is_asked_after_the_tested_one() {
        let last = PLAYER_CLIENTS[PLAYER_CLIENTS.len() - 1];
        assert_eq!((last.name, last.model, last.os_version), ("VISIONOS", "RealityDevice17,1", "26.5.23O471"));
        assert_eq!(PLAYER_CLIENTS[1], VISION, "the tested headset keeps its place");
        let l = Learned::default();
        let order = song_order(&l, &[0; SLOTS], false, false, 0);
        let at_of = |i: usize| order.iter().position(|&s| s == i).unwrap();
        assert!(at_of(1) < at_of(PLAYER_CLIENTS.len() - 1));
    }

    #[test]
    fn a_refused_upgrade_holds_over_launches() {
        let dir = std::env::temp_dir().join(format!("djsugar-need-po-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!upgrades_need_po(&dir));
        std::fs::write(dir.join(NEED_PO), b"").unwrap();
        assert!(upgrades_need_po(&dir), "a mark written now holds");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_token_is_minted_once_a_video_and_a_bot_called_client_stays_out() {
        let mut mints = 0;
        let mut mint = || {
            mints += 1;
            Ok(PoTokens::default())
        };
        assert!(fresh_token("tokenvideo1", &mut mint).is_ok());
        assert!(fresh_token("tokenvideo1", &mut mint).is_ok());
        assert_eq!(mints, 1, "the second client takes the first one's token");
        assert!(!botted("TEST_CLIENT", false));
        assert!(botted("TEST_CLIENT", true) && botted("TEST_CLIENT", false));
        assert!(!answered("answeredvid", false));
        assert!(answered("answeredvid", true) && answered("answeredvid", false));
    }

    #[test]
    fn clients_given_up_on_are_not_asked_while_a_link_waits_out_its_advert() {
        // Ten clients, the first two not given up on, three asked at the start.
        assert_eq!(asked_on(3, 2, 10, false), 3..6);
        assert_eq!(asked_on(9, 2, 10, false), 9..10);
        assert_eq!(asked_on(3, 2, 10, true), 3..3);
        assert_eq!(asked_on(3, 5, 10, true), 3..5);
        assert_eq!(asked_on(3, 10, 10, true), 3..6);
    }

    #[test]
    fn a_videos_ask_never_holds_back_a_songs() {
        let now = Instant::now();
        let gap = Duration::from_millis(300);
        // Videos' asks lined up for seconds ahead: a song's waits only for the songs' asks before it.
        let mut sent: VecDeque<(Instant, Ask)> = (1..=8).map(|i| (now + gap * i, Ask::Picture)).collect();
        assert_eq!(wait_for(&sent, Ask::Wanted, now, gap), Duration::ZERO);
        // The clients of a picture's race go out together, not one after another.
        assert_eq!(wait_for(&sent, Ask::Picture, now, gap), Duration::ZERO);
        // The asks of a song a deck waits for go out together, never spaced.
        sent.extend((0..6).map(|_| (now, Ask::Wanted)));
        assert_eq!(wait_for(&sent, Ask::Wanted, now, gap), Duration::ZERO);
        // A full window of songs' asks holds a song's back, as before.
        let full: VecDeque<(Instant, Ask)> = (0..BURST).map(|_| (now, Ask::Wanted)).collect();
        assert_eq!(wait_for(&full, Ask::Wanted, now, Duration::ZERO), WINDOW);
    }

    #[test]
    fn a_tap_goes_past_a_backlog_of_songs_got_ahead() {
        // As in the owner's log: songs got ahead lined up 35 s deep; a tap's asks wait for none of them.
        let now = Instant::now();
        let gap = Duration::from_millis(300);
        let sent: VecDeque<(Instant, Ask)> = (1..=20).map(|i| (now + gap * i, Ask::Ahead)).collect();
        assert_eq!(wait_for(&sent, Ask::Wanted, now, gap), Duration::ZERO);
        // A song got ahead would be held behind them: it is let go, not queued.
        let wait = wait_for(&sent, Ask::Ahead, now, gap);
        assert!(lets_go(Ask::Ahead, wait, false));
        // A tap is never let go, however long it is held; nor is a picture.
        assert!(!lets_go(Ask::Wanted, WINDOW, true));
        assert!(!lets_go(Ask::Picture, WINDOW, true));
        // A song got ahead goes when the pacing holds it a moment only, but never while a deck's song is coming.
        assert!(!lets_go(Ask::Ahead, Duration::from_millis(250), false));
        assert!(lets_go(Ask::Ahead, Duration::ZERO, true));
    }

    #[test]
    fn a_race_hedges_from_when_its_asks_went_out() {
        // Two asked, one still held by the pacing: no other client is asked, however long it is held.
        assert!(!hedges(2, 0, 1, Some(Duration::from_secs(30))));
        // Both out, but only 300 ms since the last went: not yet.
        assert!(!hedges(2, 0, 2, Some(Duration::from_millis(300))));
        // Both out 700 ms and still to answer: two are in flight already, enough.
        assert!(!hedges(2, 0, 2, Some(HEDGE)));
        // One asked, out 700 ms with no answer: the next is asked.
        assert!(hedges(1, 0, 1, Some(HEDGE)));
        // None out yet: nothing to count from.
        assert!(!hedges(1, 0, 0, None));
        // After an answer of no use, two more at most, and never more than three to answer.
        assert_eq!(asks_on(2, 1), 2);
        assert_eq!(asks_on(3, 1), 1);
        assert_eq!(asks_on(4, 1), 0);
        // The hedge waits out what is left of its time since the last ask went out.
        let race = Race::default();
        assert_eq!(hedge_left(&race), HEDGE);
        race.went();
        assert_eq!(race.out(), 1);
        assert!(hedge_left(&race) <= HEDGE && hedge_left(&race) > HEDGE / 2);
    }

    #[test]
    fn a_videos_ask_waits_on_no_song_ask_already_gone_out() {
        // As in the owner's log: songs' asks went out just before, none waits; the picture's three clients were
        // held back 1.1 to 3 s one after another.
        let now = Instant::now();
        let gap = Duration::from_millis(400);
        let mut sent: VecDeque<(Instant, Ask)> =
            (1..=4).map(|i| (now - gap * i, Ask::Wanted)).chain((1..=2).map(|i| (now - gap * i, Ask::Ahead))).collect();
        for _ in 0..3 {
            assert_eq!(wait_for(&sent, Ask::Picture, now, gap), Duration::ZERO);
            sent.push_back((now, Ask::Picture));
        }
        // Songs got ahead still go out spaced, and a full window holds back a picture's ask too.
        sent.extend((0..6).map(|_| (now, Ask::Wanted)));
        assert_eq!(wait_for(&sent, Ask::Ahead, now, gap), gap);
        let full: VecDeque<(Instant, Ask)> = (0..BURST).map(|_| (now, Ask::Picture)).collect();
        assert_eq!(wait_for(&full, Ask::Picture, now, Duration::ZERO), WINDOW);
    }

    #[test]
    fn a_videos_picture_is_not_asked_of_a_client_told_to_reload() {
        let fails = [0; SLOTS];
        let asked: Vec<&Client> = picture_order(0, &fails, true, false).into_iter().map(|s| at(s).0).collect();
        assert!(asked.iter().all(|c| !(c.name == "TVHTML5" && c.version.starts_with("7."))), "{asked:?}");
        assert!(asked.iter().any(|c| c.name == "TVHTML5"), "the Samsung still asked");
        assert!(order(0, &fails, true, false).iter().any(|&s| reloads(at(s).0)), "songs still may ask it");
    }

    #[test]
    fn a_songs_playlist_of_pieces_is_kept_for_its_video() {
        let yt = YouTube::default();
        let picture = yt.behind();
        yt.keep_list("abcdefghijk", "https://m/api/manifest/hls_variant/expire/99999999999/x.m3u8", "ua");
        let kept = picture.masters.lock().unwrap().get("abcdefghijk").map(|l| l.url.clone());
        assert_eq!(kept.as_deref(), Some("https://m/api/manifest/hls_variant/expire/99999999999/x.m3u8"));
    }

    #[test]
    fn a_link_got_ahead_is_kept_for_the_tap_and_waits_out_its_advert() {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600;
        let file = |url: &str, pieces: bool, height: u32| Format {
            url: format!("{url}?expire={at}"),
            sig: None,
            m4a: true,
            bitrate: 128_000,
            hz: 44_100,
            codec: "mp4a.40.2".into(),
            low: false,
            size: Some(3_000_000),
            pieces,
            ready: None,
            height,
            fast: false,
        };
        let tokens = PoTokens { player: "p".into(), streaming: "s".into(), visitor: "v".into() };
        // The first sound file, past a video stream, with the streaming token on.
        let got = link_ahead(&[file("https://v/1", false, 720), file("https://a/1", false, 0)], Some(&tokens), "ua");
        let got = got.unwrap();
        assert_eq!(got.url, format!("https://a/1?expire={at}&pot=s"));
        assert_eq!((got.ext, got.size), ("m4a", Some(3_000_000)));
        // A stream of pieces is fetched otherwise: nothing kept.
        assert!(link_ahead(&[file("https://a/2", true, 0)], None, "ua").is_none());
        let yt = YouTube::default();
        assert!(!yt.resolved("abcdefghijk"));
        yt.links.lock().unwrap().insert("abcdefghijk".into(), got);
        assert!(yt.resolved("abcdefghijk"));
        // Kept with its advert still running, the link is not tried before it would be answered.
        let mut held = link_ahead(&[file("https://a/3", false, 0)], None, "ua").unwrap();
        held.ready = Some(Instant::now() + Duration::from_secs(60));
        yt.links.lock().unwrap().insert("held_______".into(), held);
        let dir = std::env::temp_dir().join(format!("link-ahead-{}", std::process::id()));
        assert!(yt.by_kept_link("held_______", &dir, &|_, _| true, Instant::now(), false).is_none());
        assert!(yt.resolved("held_______"), "kept for when its advert is over");
        // An upgrade to opus passes over a kept AAC link, asking nothing, and leaves it for the next plain fetch.
        assert!(yt.by_kept_link("abcdefghijk", &dir, &|_, _| true, Instant::now(), true).is_none());
        assert!(yt.resolved("abcdefghijk"), "the AAC link stays kept");
    }

    #[test]
    fn a_song_got_ahead_never_holds_back_the_one_a_deck_waits_for() {
        let now = Instant::now();
        let gap = Duration::from_millis(400);
        // Three asks for songs lined up, as in the owner's log, went out just before the tap.
        let sent: VecDeque<(Instant, Ask)> = (1..=3).map(|i| (now + gap * i, Ask::Ahead)).collect();
        assert_eq!(wait_for(&sent, Ask::Wanted, now, gap), Duration::ZERO);
        assert_eq!(wait_for(&sent, Ask::Ahead, now, gap), gap * 4);
        // A picture's ask, for the song playing or next, waits for no song got ahead.
        assert_eq!(wait_for(&sent, Ask::Picture, now, gap), Duration::ZERO);
        let full: VecDeque<(Instant, Ask)> = (0..BURST).map(|_| (now, Ask::Ahead)).collect();
        assert_eq!(wait_for(&full, Ask::Picture, now, gap), Duration::ZERO);
        assert!(ahead(|| AHEAD.with(std::cell::Cell::get)));
        assert!(!AHEAD.with(std::cell::Cell::get));
    }

    #[test]
    fn a_playlist_is_kept_until_its_link_runs_out() {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600;
        let left =
            list_expires(&format!("https://m.example/api/manifest/hls_variant/expire/{at}/ei/x/file/index.m3u8"));
        let left = left.unwrap().saturating_duration_since(Instant::now()).as_secs();
        assert!((3500..=3540).contains(&left), "{left}");
        assert_eq!(list_expires("https://m.example/index.m3u8"), None);
        assert!(frames("not an id").is_err());
    }

    #[test]
    #[ignore = "asks YouTube"]
    fn live_three_frames_come_for_a_video() {
        let [a, b, c] = frames("suXe0BpNk7s").unwrap();
        assert!([&a, &b, &c].iter().all(|f| f.len() > 500 && f.len() < 20_000), "{} {} {}", a.len(), b.len(), c.len());
    }

    fn song(id: &str) -> Value {
        json!({"musicResponsiveListItemRenderer": {"playlistItemData": {"videoId": id}}})
    }

    fn next_row(t: &str) -> Value {
        json!({"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": t}}}})
    }

    #[test]
    fn the_lists_own_token_is_read_past_a_chip_bar_a_menu_and_a_related_shelf() {
        let chips = json!({"chipCloudRenderer": {"chips": [{"chipCloudChipRenderer":
            {"navigationEndpoint": {"continuationCommand": {"token": "CHIP"}}}}]}});
        let menu = json!({"menuRenderer": {"items": [{"continuationCommand": {"token": "MENU"}}]}});
        let related = json!({"musicCarouselShelfRenderer": {"contents": [song("r1"), song("r2"), song("r3")],
            "continuations": [{"nextContinuationData": {"continuation": "RELATED"}}]}});
        // The liked list's first page: its token under the shelf's "continuations".
        let liked = json!({"header": menu, "contents": {"chips": chips, "sectionListRenderer": {"contents": [
            {"musicPlaylistShelfRenderer": {"contents": [song("a"), song("b")],
                "continuations": [{"nextContinuationData": {"continuation": "P2"}}]}}, related]}}});
        assert_eq!(continuation(&liked).as_deref(), Some("P2"));
        // A playlist's first page: its token as the last row.
        let list = json!({"header": menu, "chips": chips, "contents": {"musicPlaylistShelfRenderer": {"contents":
            [song("a"), song("b"), next_row("P2")]}}});
        assert_eq!(continuation(&list).as_deref(), Some("P2"));
        // Next pages: under "continuationContents", then under "onResponseReceivedActions"; then the end.
        let p2 = json!({"header": menu, "continuationContents": {"musicPlaylistShelfContinuation": {
            "contents": [song("c")], "continuations": [{"nextContinuationData": {"continuation": "P3"}}]}}});
        let p3 = json!({"chips": chips, "onResponseReceivedActions": [{"appendContinuationItemsAction":
            {"continuationItems": [song("d"), song("e"), next_row("P4")]}}]});
        let end = json!({"chips": chips, "related": related, "onResponseReceivedActions":
            [{"appendContinuationItemsAction": {"continuationItems": [song("f")]}}]});
        let pages = [("P1", &liked), ("P2", &p2), ("P3", &p3), ("P4", &end)];
        let mut at = Some("P1".to_string());
        let mut walked = Vec::new();
        while let Some(t) = at {
            let page = pages.iter().find(|p| p.0 == t).unwrap().1;
            walked.push(t);
            at = continuation(page);
        }
        assert_eq!(walked, ["P1", "P2", "P3", "P4"], "chained to the end, never to a chip's or menu's token");
        // A search: the rows in a section, the token after it.
        let search = json!({"chips": chips, "contents": [{"itemSectionRenderer": {"contents": [song("s")]}},
            next_row("S2")]});
        assert_eq!(continuation(&search).as_deref(), Some("S2"));
        // A reply with no song rows still gives its token.
        assert_eq!(continuation(&json!({"x": [next_row("ONLY")]})).as_deref(), Some("ONLY"));
    }

    #[test]
    fn reads_both_renderers_and_skips_live_and_repeats() {
        let v = json!({"a": [
            {"compactVideoRenderer": {"videoId": "aaaaaaaaaaa", "title": {"runs": [{"text": "One"}]},
                "longBylineText": {"runs": [{"text": "Band"}]}, "lengthText": {"simpleText": "1:02:03"}}},
            {"videoRenderer": {"videoId": "bbbbbbbbbbb", "title": {"simpleText": "Live"}}},
            {"videoRenderer": {"videoId": "aaaaaaaaaaa", "title": {"simpleText": "Again"}, "lengthText": {"simpleText": "3:00"}}},
            {"videoRenderer": {"videoId": "ccccccccccc", "title": {"simpleText": "Two"},
                "shortBylineText": {"runs": [{"text": "Solo"}]}, "lengthText": {"simpleText": "3:25"}}},
            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "NEXT"}}}}]});
        let h = parse_search(&v, 60);
        assert_eq!(
            h.iter().map(|h| (h.title.as_str(), h.artist.as_str(), h.seconds)).collect::<Vec<_>>(),
            [("One", "Band", 3723), ("Two", "Solo", 205)]
        );
        assert_eq!(continuation(&v).as_deref(), Some("NEXT"));
        assert_eq!(parse_search(&v, 1).len(), 1);
    }

    #[test]
    fn a_length_on_the_picture_counts_and_a_reply_without_results_is_no_empty_page() {
        let v = json!({"contents": [{"videoRenderer": {"videoId": "ddddddddddd", "title": {"simpleText": "Three"},
            "thumbnailOverlays": [{"thumbnailOverlayTimeStatusRenderer": {"text": {"simpleText": "4:05"}}}]}}]});
        assert_eq!(parse_search(&v, 60).iter().map(|h| h.seconds).collect::<Vec<_>>(), [245]);
        assert!(searched(&v) && searched(&json!({"estimatedResults": "0", "contents": {}})));
        assert!(!searched(&json!({"responseContext": {"visitorData": "x"}})));
    }

    #[test]
    fn a_kept_aac_file_is_asked_again_for_opus_once_its_mark_ages() {
        let dir = std::env::temp_dir().join(format!("yt-settled-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (aac, webm, mark) = (dir.join("v.aac"), dir.join("v.webm"), dir.join("v.best"));
        std::fs::write(&aac, b"a").unwrap();
        std::fs::write(&webm, b"o").unwrap();
        assert!(!settled(&aac, &mark), "no mark: fetched again");
        std::fs::write(&mark, b"").unwrap();
        assert!(settled(&webm, &mark) && settled(&aac, &mark));
        let old = std::time::SystemTime::now() - AAC_RETRY - Duration::from_secs(60);
        std::fs::File::options().write(true).open(&mark).unwrap().set_modified(old).unwrap();
        assert!(settled(&webm, &mark), "opus stays best");
        assert!(!settled(&aac, &mark), "AAC is asked again for opus");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn takes_the_full_sound_over_thin_streams() {
        let v = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"itag": 599, "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "url": "u599", "bitrate": 31_000,
             "averageBitrate": 30_000, "audioQuality": "AUDIO_QUALITY_ULTRALOW", "audioSampleRate": "22050"},
            {"itag": 600, "mimeType": "audio/webm; codecs=\"opus\"", "url": "u600", "bitrate": 40_000,
             "audioQuality": "AUDIO_QUALITY_ULTRALOW", "audioSampleRate": "48000"},
            {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "url": "u251drc", "bitrate": 150_000,
             "isDrc": true, "audioQuality": "AUDIO_QUALITY_MEDIUM", "audioSampleRate": "48000"},
            {"itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "u140", "bitrate": 130_000,
             "averageBitrate": 129_000, "audioQuality": "AUDIO_QUALITY_MEDIUM", "audioSampleRate": "44100"},
            {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "url": "u251", "bitrate": 140_000,
             "averageBitrate": 135_000, "audioQuality": "AUDIO_QUALITY_MEDIUM", "audioSampleRate": "48000"}]}});
        let f = player_formats(&v).unwrap();
        let order: Vec<&str> = f.iter().map(|f| f.url.as_str()).collect();
        assert_eq!(order, ["u251", "u140", "u251drc", "u600", "u599"]);
        assert_eq!((f[0].hz, f[0].codec.as_str(), f[0].low), (48_000, "opus", false));
        assert!(full(&f));
        let thin = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"itag": 599, "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "url": "u", "bitrate": 31_000,
             "audioSampleRate": "22050"}]}});
        assert!(!full(&player_formats(&thin).unwrap()));
    }

    #[test]
    fn pictures_follow_the_devices_codecs_and_the_lighter_first() {
        let f = |mime: &str, bitrate: u64| serde_json::json!({"mimeType": mime, "height": 720, "fps": 30, "bitrate": bitrate, "url": format!("{mime}{bitrate}")});
        let list = [
            f("video/webm; codecs=\"vp9\"", 1),
            f("video/mp4; codecs=\"av01.0.05M.08\"", 9),
            f("video/mp4; codecs=\"av01.0.05M.08\"", 5),
        ];
        let got = videos_in(&list, None, &[VideoCodec::Av1, VideoCodec::Vp9]);
        assert_eq!(got.len(), 1);
        assert!(got[0].url.contains("av01") && got[0].bitrate == 5);
        assert!(videos_in(&list, None, &[VideoCodec::H264]).is_empty());
    }

    #[test]
    fn ranks_by_bitrate_then_aac_and_skips_ciphers() {
        let v = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"mimeType": "video/mp4", "url": "v", "bitrate": 9_000_000},
            {"mimeType": "audio/webm; codecs=\"opus\"", "url": "o", "bitrate": 160_000},
            {"mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "url": "lo", "bitrate": 48_000},
            {"mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "hi", "bitrate": 128_000},
            {"mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "signatureCipher": "x", "bitrate": 256_000}]}});
        let f = player_formats(&v).unwrap();
        assert_eq!(f.iter().map(|f| f.url.as_str()).collect::<Vec<_>>(), ["o", "hi", "lo"]);
        assert_eq!(f[0].ext(), "webm");
        // An AAC listed at a higher bitrate than the opus beside it still goes after it; a paid one before.
        let v = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "aac", "bitrate": 135_000},
            {"mimeType": "audio/webm; codecs=\"opus\"", "url": "o", "bitrate": 128_000},
            {"mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "paid", "bitrate": 260_000}]}});
        let f = player_formats(&v).unwrap();
        assert_eq!(f.iter().map(|f| f.url.as_str()).collect::<Vec<_>>(), ["paid", "o", "aac"]);
    }

    #[test]
    fn clients_that_keep_failing_are_asked_last() {
        let n = PLAYER_CLIENTS.len();
        let mut fails = [0; SLOTS];
        assert_eq!(order(0, &fails, false, false), (0..n).collect::<Vec<_>>());
        assert_eq!(order(0, &fails, true, false), (0..SLOTS).collect::<Vec<_>>(), "the account after the others");
        // The Samsung TV wants a sign-in and VISIONOS cannot be reached, every time: they go last.
        fails[0] = 2;
        fails[1] = 3;
        let o = order(0, &fails, false, false);
        assert_eq!((o[0], &o[n - 2..]), (2, &[0, 1][..]));
        // The client that gave the last file goes first.
        assert_eq!(order(5, &fails, false, false)[..2], [5, 2]);
        // Most failing, the account is asked next.
        for f in &mut fails[2..5] {
            *f = 2;
        }
        assert_eq!(order(0, &fails, true, false)[..4], [5, 6, 7, 8]);
        // Resting from a flag, only the account asks; a signed in client that won goes first.
        assert_eq!(order(n + 1, &[0; SLOTS], true, true), [n + 1, n, n + 2]);
        assert_eq!(at(n), (&SIGNED_CLIENTS[0], true));
        assert_eq!(slot(&SIGNED_CLIENTS[1], true), Some(n + 1));
    }

    #[test]
    fn the_client_that_gives_songs_is_asked_first_and_alone() {
        let n = PLAYER_CLIENTS.len();
        // The clients asked with no advert ahead come first (see below): here they keep failing.
        let mut fails = [0; SLOTS];
        fails[slot(&MOBILE, false).unwrap()] = GIVE_UP;
        fails[slot(&MUSIC, false).unwrap()] = GIVE_UP;
        // As in the owner's log: the Samsung answers with an advert six times, VISIONOS gives every song.
        let mut l = Learned::default();
        let mut slots = song_order(&l, &fails, false, false, 0);
        assert_eq!(slots[0], 1, "nothing known yet: VISIONOS");
        assert_eq!(first_asks(&l, &mut slots, n, 0), 3, "and three asked at once");
        l.adverts[0] = 1;
        assert_eq!(song_order(&l, &fails, false, false, 0)[..2], [1, 2], "an advert puts it after the others");
        l.won = Some(1);
        let mut slots = song_order(&l, &fails, false, false, 0);
        assert_eq!(slots[0], 1);
        assert_eq!(slots[n - 3], 0, "the advert client is asked after all but those given up on");
        assert_eq!(first_asks(&l, &mut slots, n, 0), 2, "two asks where one has given songs before: a spare link");
        // Kept between runs, as a few words beside the songs.
        assert_eq!(Learned::read(&l.text()), l);
        assert_eq!(Learned::read("won 99\nnonsense"), Learned::default());
    }

    #[test]
    fn a_refused_link_has_another_clients_answer_for_the_same_file_at_hand() {
        let v = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "url": "https://a/x?itag=251&clen=9", "bitrate": 160_000,
             "audioSampleRate": "48000", "contentLength": "9"}]}});
        let mine = player_formats(&v).unwrap();
        let mut theirs = mine.clone();
        theirs[0].url = "https://b/x?itag=251&clen=9".into();
        keep_spare("spare______", "me", &mine);
        keep_spare("spare______", "them", &theirs);
        keep_spare("other______", "them", &theirs);
        let spares = spare_for("spare______", "me", &mine[0]);
        assert_eq!(spares.len(), 1, "never the refused client's own");
        assert_eq!((spares[0].0, spares[0].1.url.as_str()), ("them", "https://b/x?itag=251&clen=9"));
        let mut other_size = mine[0].clone();
        other_size.size = Some(10);
        assert!(spare_for("spare______", "me", &other_size).is_empty(), "another length is another file");
    }

    #[test]
    fn a_client_with_nothing_to_play_is_asked_late_for_a_day() {
        let n = PLAYER_CLIENTS.len();
        let fails = [0; SLOTS];
        let (mobile, music) = (slot(&MOBILE, false).unwrap(), slot(&MUSIC, false).unwrap());
        let mut l = Learned::default();
        assert_eq!(song_order(&l, &fails, false, false, 1_000_000)[0], mobile);
        // As in the owner's log: MWEB had no plain audio stream, the televisions were told to reload the page.
        assert!(says_useless("YouTube: no plain audio stream for this client"));
        assert!(says_useless("YouTube: The page needs to be reloaded."));
        assert!(!says_useless("YouTube: Sign in to confirm you're not a bot"));
        l.useless[mobile] = 1_000_000 - 3600;
        let slots = song_order(&l, &fails, false, false, 1_000_000);
        assert_eq!(slots[0], music);
        assert!(slots.iter().position(|&s| s == mobile).unwrap() >= n - 2);
        assert_eq!(song_order(&l, &fails, false, false, 1_000_000 + 2 * 24 * 3600)[0], mobile);
        // The one that last gave a song goes before those asked with no advert.
        l.won = Some(1);
        assert_eq!(song_order(&l, &fails, false, false, 1_000_000)[0], 1);
        assert_eq!(Learned::read(&l.text()), l);
    }

    #[test]
    fn a_tap_asks_two_with_no_advert_at_once() {
        let mut l = Learned::default();
        l.adverts[0] = 3;
        let ios = 5;
        // The Samsung first, the others given up on and at the back.
        let mut slots = vec![0, 2, 3, 1, ios];
        let first = tap_asks(&l, &mut slots, 1, 0);
        assert_eq!(first, 3);
        assert_eq!(&slots[..3], &[0, 1, ios]);
    }

    #[test]
    fn one_refusal_does_not_put_a_client_last() {
        let min = Duration::from_secs(60);
        let mut seen = vec![("VISIONOS", "a", min), ("VISIONOS", "a", min), ("IOS", "b", min)];
        assert_eq!(files_refused_of(&seen, "VISIONOS"), 1, "one file, however many threads were refused");
        let free = ["IOS", "VISIONOS"];
        assert!(!demotes("VISIONOS", 1, &free, &[]));
        seen.push(("VISIONOS", "b", min));
        // An hour old, a refusal is let go.
        seen.push(("VISIONOS", "c", Duration::from_secs(3600)));
        assert_eq!(files_refused_of(&seen, "VISIONOS"), 2);
        seen.push(("VISIONOS", "d", min));
        assert_eq!(files_refused_of(&seen, "VISIONOS"), 3);
        assert!(demotes("VISIONOS", 3, &free, &[]));
        // The last client with no advert ahead stays, however often refused.
        assert!(!demotes("VISIONOS", 3, &free, &["IOS"]));
        assert!(!demotes("VISIONOS", 9, &["VISIONOS"], &[]));
    }

    #[test]
    fn the_clients_with_an_advert_are_not_advert_free() {
        let mut l = Learned::default();
        l.adverts[0] = 2;
        let free = advert_free(&l, 0);
        assert!(!free.contains(&"TVHTML5"), "one of the televisions had an advert: all go by its name");
        assert!(free.contains(&"VISIONOS") && free.contains(&"IOS"));
        l.useless[5] = 10;
        assert!(!advert_free(&l, 20).contains(&"IOS"));
        assert!(!free.contains(&"ANDROID_VR"), "the headset is not asked for songs");
    }

    #[test]
    fn only_the_browsers_files_take_the_streaming_token() {
        let t = PoTokens { player: "p".into(), streaming: "s".into(), visitor: "v".into() };
        assert!(!wants_pot(PLAYER_CLIENTS[1].agent, &t), "VISIONOS");
        let ios = &PLAYER_CLIENTS[5];
        assert!(!wants_pot(ios.agent, &t), "the phone, its player sent a token");
        assert!(wants_pot(ios.agent, &PoTokens { player: String::new(), ..t.clone() }));
        assert!(wants_pot(MOBILE.agent, &t));
        assert!(!wants_pot(PLAYER_CLIENTS[0].agent, &t), "the Samsung");
    }

    #[test]
    fn a_refused_music_page_is_not_pulled_into_the_first_asks() {
        let music = slot(&MUSIC, true).unwrap();
        let fails = [0; SLOTS];
        let l = Learned {
            won: Some(1),
            refused: std::array::from_fn(|s| if s == music { 100 } else { 0 }),
            ..Learned::default()
        };
        let mut slots = song_order(&l, &fails, true, false, 200);
        let first = first_asks(&l, &mut slots, SLOTS, 200);
        assert!(!slots[..first].contains(&music));
    }

    #[test]
    fn an_accounts_paid_stream_is_asked_for_first() {
        let music = slot(&MUSIC, true).unwrap();
        assert_eq!(at(music), (&MUSIC, true));
        let mut fails = [0; SLOTS];
        fails[slot(&MOBILE, false).unwrap()] = GIVE_UP;
        fails[slot(&MUSIC, false).unwrap()] = GIVE_UP;
        let mut l = Learned { won: Some(1), ..Learned::default() };
        // Signed in and never asked: YouTube Music's page joins the first ask, once, with the adverts, to learn
        // what the account is offered (asked with none, a paid account is offered no more than anybody).
        let mut slots = song_order(&l, &fails, true, false, 0);
        let first = first_asks(&l, &mut slots, SLOTS, 0);
        assert_eq!((first, slots[0], slots[2]), (3, 1, music));
        // Offered no more than anybody: asked with no advert ahead, as anybody may be, right after the one that
        // gave songs.
        l.best[music] = 160;
        let mut slots = song_order(&l, &fails, true, false, 0);
        assert_eq!((first_asks(&l, &mut slots, SLOTS, 0), slots[0], slots[1]), (2, 1, music));
        // Offered 256 kbit/s: asked first, with one other for a spare link.
        l.best[music] = 256;
        let mut slots = song_order(&l, &fails, true, false, 0);
        assert_eq!((first_asks(&l, &mut slots, SLOTS, 0), slots[0]), (2, music));
        // Signed out, it is never asked.
        assert!(!song_order(&l, &fails, false, false, 0).contains(&music));
    }

    #[test]
    fn a_paid_streams_256_kbits_are_taken_over_opus_at_160() {
        let v = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "url": "u251", "bitrate": 160_000,
             "audioSampleRate": "48000"},
            {"itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "u140", "bitrate": 130_000,
             "audioSampleRate": "44100"},
            {"itag": 774, "mimeType": "audio/webm; codecs=\"opus\"", "signatureCipher": "s=AB&sp=sig&url=u774",
             "bitrate": 260_000, "averageBitrate": 256_000, "audioSampleRate": "48000"},
            {"itag": 141, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "u141", "bitrate": 256_000,
             "audioSampleRate": "44100"}]}});
        let f = player_formats(&v).unwrap();
        let order: Vec<&str> = f.iter().map(|f| f.url.as_str()).collect();
        assert_eq!(order, ["u774", "u141", "u251", "u140"], "a scrambled link is kept, to be unlocked");
        assert_eq!(f[0].sig, Some(("AB".to_owned(), "sig".to_owned())));
        assert_eq!(told(&f[0]), "opus at 256 kbit/s, 48000 Hz");
        assert!(good(&f));
        // AAC alone at 128 kbit/s is a lesser answer, worth a moment's wait for another client's opus.
        assert!(!good(&f[3..]));
        assert!(good(&f[2..]));
    }

    #[test]
    fn the_clients_asked_with_no_advert_ahead_say_so_unless_the_account_is_paid() {
        let plain = player_body("abcdefghijk", Some(20_000), false);
        assert!(plain["playbackContext"].get("adPlaybackContext").is_none());
        assert_eq!(plain["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"], 20_000);
        let free = player_body("abcdefghijk", None, true);
        assert_eq!(free["playbackContext"]["adPlaybackContext"], json!({ "pyv": true }));
        assert_eq!(free["videoId"], "abcdefghijk");
        let named: Vec<&str> = PLAYER_CLIENTS.iter().filter(|c| c.ad_free).map(|c| c.name).collect();
        assert_eq!(named, ["MWEB", "WEB_REMIX"]);
    }

    #[test]
    fn opus_with_no_advert_is_asked_first_and_refused_files_last() {
        let n = PLAYER_CLIENTS.len();
        let fails = [0; SLOTS];
        let (mobile, music) = (slot(&MOBILE, false).unwrap(), slot(&MUSIC, false).unwrap());
        let mut l = Learned { won: Some(1), ..Learned::default() };
        let slots = song_order(&l, &fails, false, false, 1_000_000);
        assert_eq!(slots[..3], [1, mobile, music], "the one that gave songs, then the clients with no advert");
        assert_eq!(slot(&VR, false), None, "the headset, whose files are refused, is not asked");
        // A client whose files were refused part way two days ago is asked after the others; a week on, again.
        l.refused[mobile] = 1_000_000 - 2 * 24 * 3600;
        let slots = song_order(&l, &fails, false, false, 1_000_000);
        assert_eq!(slots[..2], [1, music]);
        assert!(slots.iter().position(|&s| s == mobile).unwrap() >= n - 2);
        assert_eq!(song_order(&l, &fails, false, false, 1_000_000 + 7 * 24 * 3600)[1], mobile);
        // A paid account's music page comes first and asks with the adverts, to keep its fuller streams.
        let signed_music = slot(&MUSIC, true).unwrap();
        l.best[signed_music] = 256;
        assert_eq!(song_order(&l, &fails, true, false, 1_000_000)[0], signed_music);
        // Kept between runs with the refusals; kept for another list of clients, it is learnt anew.
        assert_eq!(Learned::read(&l.text()), l);
        assert_eq!(Learned::read(&l.text().replace(&format!("slots {SLOTS}"), "slots 11")), Learned::default());
    }

    #[test]
    fn a_stream_of_pieces_is_a_lesser_answer_and_a_held_opus_link_is_waited_for() {
        let v = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {
            "hlsManifestUrl": "https://m/api/manifest/hls_variant/x.m3u8",
            "adaptiveFormats": [{"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "url": "u251",
                "bitrate": 139_000, "audioSampleRate": "48000"}]}});
        let all = player_formats(&v).unwrap();
        let pieces: Vec<Format> = all.iter().filter(|f| f.pieces).cloned().collect();
        assert!(!pieces.is_empty() && !good(&pieces), "pieces alone are AAC at 44.1 kHz: wait for opus");
        assert!(good(&all) && has_opus(&all));
        let mut opus: Vec<Format> = all.into_iter().filter(|f| !f.pieces).collect();
        opus[0].ready = Some(Instant::now() + Duration::from_secs(5));
        assert!(has_opus_held(&Some((opus.clone(), &MOBILE, false))));
        opus[0].ready = Some(Instant::now() - Duration::from_millis(1));
        assert!(!has_opus_held(&Some((opus, &MOBILE, false))), "its advert over, it is taken, not waited for");
        assert!(!has_opus_held(&None));
    }

    #[test]
    fn names_each_television_apart() {
        let names: Vec<String> = PLAYER_CLIENTS.iter().map(|c| who(c, false)).collect();
        let mut apart = names.clone();
        apart.sort();
        apart.dedup();
        assert_eq!(apart.len(), names.len(), "{names:?}");
        assert_eq!(who(&PLAYER_CLIENTS[1], false), "VISIONOS (Apple)");
        assert_eq!(who(&PLAYER_CLIENTS[12], false), "VISIONOS (Apple RealityDevice17,1)");
        assert_eq!(who(&PLAYER_CLIENTS[4], false), "TVHTML5 (Samsung 5.20150304)");
        assert_eq!(who(&PLAYER_CLIENTS[10], false), "TVHTML5 (Nintendo)");
        assert!(!PLAYER_CLIENTS[10].agent.contains("Wii U"), "with a space it is a Wii, asked for a token");
        assert_eq!(who(&SIGNED_CLIENTS[0], true), "TVHTML5 (Samsung), signed in");
    }

    #[test]
    fn spots_bot_checks() {
        assert!(bot_check(429, &Value::Null, "").is_some());
        let v = json!({"playabilityStatus": {"status": "UNPLAYABLE", "reason": "Sign in to confirm you're not a bot"}});
        assert!(bot_check(200, &v, "").unwrap().contains("not a bot"));
        assert!(bot_check(200, &json!({"playabilityStatus": {"status": "LOGIN_REQUIRED"}}), "").is_some());
        let page = format!("<html>{}Before you continue to YouTube</html>", " ".repeat(100));
        assert!(bot_check(200, &Value::Null, &page).is_some());
        let greek = format!("{}x{}", page, "\u{3ac}".repeat(3000));
        assert!(bot_check(200, &Value::Null, &greek).is_some());
        assert!(bot_check(200, &json!({"playabilityStatus": {"status": "OK"}}), "").is_none());
    }

    #[test]
    fn reads_piped_streams() {
        let v = json!({"audioStreams": [
            {"url": "a", "mimeType": "audio/webm", "codec": "opus", "bitrate": 160_000},
            {"url": "b", "mimeType": "audio/mp4", "codec": "mp4a.40.2", "bitrate": 128_000},
            {"url": "", "mimeType": "audio/mp4", "bitrate": 999_999}]});
        assert_eq!(piped_formats(&v).iter().map(|f| f.url.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn backs_off_when_flagged() {
        let yt = YouTube::new("GR", "vd");
        assert!(!yt.resting());
        yt.flag();
        assert!(yt.resting());
        yt.flag();
        assert_eq!(yt.lock().rest, REST_FIRST * 2);
        assert_eq!(yt.context(&VR)["client"]["gl"], "GR");
        assert_eq!(yt.context(&VR)["client"]["visitorData"], "vd");
        assert_eq!(yt.context(&PLAYER_CLIENTS[2])["client"].get("deviceMake"), None);
        assert_eq!(yt.context(&PLAYER_CLIENTS[1])["client"]["osName"], "visionOS");
        assert_eq!(yt.context(&PLAYER_CLIENTS[0])["client"]["osName"], "Tizen");
        assert!(!valid_id("abc") && valid_id("dQw4w9WgXcQ"));
    }

    /// Only YouTube's own kept files name a video: other services' names of the same length do not.
    #[test]
    fn a_kept_file_of_another_service_names_no_video() {
        fn id(name: &str) -> Option<&str> {
            kept_id(std::path::Path::new(name))
        }
        assert_eq!(id("/cache/dQw4w9WgXcQ.webm"), Some("dQw4w9WgXcQ"));
        assert_eq!(id("/cache/scout_AbC-9.m4a"), Some("scout_AbC-9"), "a video's name may begin as a mark does");
        for other in ["am-20500182.m4a", "sc123456789.m4a", "tidal123456.m4a", "au123456789.m4a", "mc-dj-mix01.m4a"] {
            assert_eq!(id(other), None, "{other}");
        }
        assert_eq!(id("dQw4w9WgXcQ.mp3"), None);
        assert_eq!(id("a song.m4a"), None);
    }

    #[test]
    #[ignore = "network: talks to YouTube"]
    fn live_comments_are_found_or_told_off() {
        let yt = YouTube::new("US", "");
        let next = |v: &str| {
            let body = json!({ "videoId": v, "contentCheckOk": true, "racyCheckOk": true });
            yt.post("next", &SEARCH_CLIENTS[0], body, SEARCH_TIMEOUT).unwrap().1
        };
        // PAJO's upload has a few comments; asked as the first search client, the menu is the apps' shape.
        let token = comments_token(&next("_PIpmMt57CA")).expect("a comments token");
        let (status, page, _) =
            yt.post("next", &SEARCH_CLIENTS[0], json!({ "continuation": token }), SEARCH_TIMEOUT).unwrap();
        let said = top_comments(&page);
        eprintln!("_PIpmMt57CA: {status}, {} comments: {said:?}", said.len());
        assert!(status == 200 && !said.is_empty());
        // IV DASI's "არ დანებდე" has its comments turned off: the apps' answer leaves the panel out.
        assert_eq!(comments_token(&next("N-MqDxEtUjs")), None);
        // Mgzavrebi's own video of "Nana" has the words in a comment.
        let words = crate::said::find("j4JBXFaRDas").unwrap().expect("Nana's words under its video");
        eprintln!("j4JBXFaRDas: {} lines: {}", words.lines().count(), words.lines().next().unwrap_or(""));
        assert!(words.lines().count() >= 12 && words.contains("სიყვარულ"));
    }

    #[test]
    #[ignore = "network: talks to YouTube"]
    fn live_each_client_answers() {
        let yt = YouTube::new("US", "");
        for video in ["ftLi17Fp9bM", "gm9G2BqxEEY", "smwCW-I16Ak"] {
            for c in &PLAYER_CLIENTS {
                let at = Instant::now();
                let got = yt.answer(video, c, false, None, "").map(|f| f.len()).map_err(|e| e.0.to_string());
                eprintln!("{video} {} {}: {got:?} in {} ms", c.name, c.version, at.elapsed().as_millis());
            }
        }
    }

    #[test]
    #[ignore = "network: talks to YouTube"]
    fn live_search_and_fetch() {
        let yt = YouTube::new("US", "");
        let hits = yt.search("daft punk one more time", None).unwrap().hits;
        assert!(!hits.is_empty());
        let dir = std::env::temp_dir().join(format!("djsugar-yt-{}", std::process::id()));
        let got = yt.fetch(&hits[0].id, &dir, &|_, _| true);
        let _ = std::fs::remove_dir_all(&dir);
        let file = got.unwrap();
        assert!(file.extension().is_some(), "{file:?}");
    }

    #[test]
    fn reads_scrambled_links() {
        let v = json!({"playabilityStatus": {"status": "OK"}, "streamingData": {"adaptiveFormats": [
            {"mimeType": "audio/mp4", "bitrate": 128, "signatureCipher": "s=AB%3DC&sp=sig&url=https%3A%2F%2Fr.example%2Fvideoplayback%3Fn%3Dxyz%26id%3D1"},
            {"mimeType": "audio/webm", "bitrate": 160, "url": "https://r.example/v?n=q"}
        ]}});
        let f = player_formats(&v).unwrap();
        assert_eq!(f[1].url, "https://r.example/videoplayback?n=xyz&id=1");
        assert_eq!(f[1].sig, Some(("AB=C".to_string(), "sig".to_string())));
        assert_eq!(f[0].sig, None);
        assert_eq!(form("a=1+2&b=%2F%zz"), [("a".into(), "1 2".into()), ("b".into(), "/%zz".into())]);
    }

    #[test]
    fn captions_a_person_wrote_become_timed_lines() {
        let reply = json!({ "captions": { "playerCaptionsTracklistRenderer": { "captionTracks": [
            { "baseUrl": "https://x/api/timedtext?v=a&lang=en&kind=asr", "kind": "asr" },
            { "baseUrl": "https://x/api/timedtext?v=a&lang=el" },
        ] } } });
        assert_eq!(caption_link(&reply).as_deref(), Some("https://x/api/timedtext?v=a&lang=el&fmt=json3"));
        // Made by ear only (a Georgian song, 7FCjLmG-pWw on 2026-12-28): taken, and its link says so.
        let ear = caption_link(&json!({ "captions": { "playerCaptionsTracklistRenderer": { "captionTracks": [
            { "baseUrl": "https://x/a?v=b&exp=xpe", "kind": "asr", "languageCode": "ka" },
        ] } } }))
        .unwrap();
        assert_eq!(ear, "https://x/a?v=b&exp=xpe&kind=asr&fmt=json3");
        assert!(caption_link_by_ear(&ear) && !caption_link_by_ear("https://x/api/timedtext?v=a&lang=el&fmt=json3"));
        // Georgian written by a person comes before other written ones.
        let ka = caption_link(&json!({ "captions": { "playerCaptionsTracklistRenderer": { "captionTracks": [
            { "baseUrl": "https://x/t?lang=en", "languageCode": "en" },
            { "baseUrl": "https://x/t?lang=ka", "languageCode": "ka" },
        ] } } }));
        assert_eq!(ka.as_deref(), Some("https://x/t?lang=ka&fmt=json3"));
        // j4JBXFaRDas's Georgian captions by ear came as XML: the link named srv3 before the json3 put after it.
        let srv3 = caption_link(&json!({ "captions": { "playerCaptionsTracklistRenderer": { "captionTracks": [
            { "baseUrl": "https://x/t?v=j4JBXFaRDas&caps=asr&kind=asr&lang=ka&fmt=srv3", "kind": "asr" },
        ] } } }));
        assert_eq!(srv3.as_deref(), Some("https://x/t?v=j4JBXFaRDas&caps=asr&kind=asr&lang=ka&fmt=json3"));
        // The token goes on a link that asks for it, and on no other.
        let t = PoTokens { player: "PT".into(), streaming: "ST".into(), visitor: "V".into() };
        assert_eq!(caption_link_with(&ear, Some(&t), "WEB"), format!("{ear}&pot=PT&c=WEB"));
        assert_eq!(caption_link_with("https://x/t?lang=ka&exp=xpo", Some(&t), "WEB"), "https://x/t?lang=ka&exp=xpo");
        assert_eq!(caption_link_with(&ear, None, "WEB"), ear);
        assert!(by_ear(&format!("{BY_EAR}\n[00:01.00]la")) && !by_ear("[00:01.00]la"));
        let mut events = vec![json!({ "tStartMs": 0, "segs": [{ "utf8": "[Music]" }] }), json!({ "id": 1 })];
        events.extend(
            (1..=8)
                .map(|i| json!({ "tStartMs": 61_230 * i, "segs": [{ "utf8": "\u{266a} Sing\nline" }, { "utf8": " on \u{266a}" }] })),
        );
        let got = caption_lines(&json!({ "events": events })).unwrap();
        assert!(got.starts_with("[01:01.23]Sing line on\n[02:02.46]Sing line on\n"), "{got}");
        assert_eq!(got.lines().count(), 8);
        assert_eq!(caption_lines(&json!({ "events": [{ "tStartMs": 5, "segs": [{ "utf8": "one" }] }] })), None);
    }
}

/// One song inside a mix, as the video's own tracklist names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start_s: u32,
    pub artist: String,
    pub title: String,
}

impl Segment {
    /// The name a player shows: "Artist - Title", or the title alone.
    pub fn name(&self) -> String {
        if self.artist.is_empty() { self.title.clone() } else { format!("{} - {}", self.artist, self.title) }
    }
}

/// Where a mix's tracklist was found, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracklist {
    Chapters,
    Description,
    Comment,
}

impl Tracklist {
    pub fn word(self) -> &'static str {
        match self {
            Tracklist::Chapters => "chapters",
            Tracklist::Description => "description",
            Tracklist::Comment => "comment",
        }
    }
}

/// The tracklist of a mix from the player/next replies (chapters first, then the description) or, as the
/// last try, the first of `comments` (pinned, then most liked) that reads as one. `length_s` 0 means unknown.
pub fn mix_segments(replies: &[&Value], comments: &[&str], length_s: u32) -> Option<(Tracklist, Vec<Segment>)> {
    let mut marks = Vec::new();
    for r in replies {
        chapter_marks(r, &mut marks);
    }
    let chapters: Vec<Segment> = marks.into_iter().map(|(s, t)| split_name(s, &t)).collect();
    if let Some(s) = checked(chapters, length_s) {
        return Some((Tracklist::Chapters, s));
    }
    let described =
        replies.iter().find_map(|r| r["videoDetails"]["shortDescription"].as_str().or_else(|| described(r)));
    if let Some(s) = described.and_then(|d| checked(timestamped(d), length_s)) {
        return Some((Tracklist::Description, s));
    }
    comments.iter().find_map(|c| checked(timestamped(c), length_s)).map(|s| (Tracklist::Comment, s))
}

/// The comments section's continuation, sorted by top: the sort menu's first item, else the section's own.
pub fn comments_token(next: &Value) -> Option<String> {
    fn sorted(v: &Value) -> Option<&str> {
        match v {
            Value::Object(m) => match m.get("sortFilterSubMenuRenderer") {
                // The web page's menu says it as a command; the apps' (as asked here) as a reload of the panel.
                Some(r) => {
                    let top = &r["subMenuItems"][0];
                    top["serviceEndpoint"]["continuationCommand"]["token"]
                        .as_str()
                        .or_else(|| top["continuation"]["reloadContinuationData"]["continuation"].as_str())
                }
                None => m.values().find_map(sorted),
            },
            Value::Array(a) => a.iter().find_map(sorted),
            _ => None,
        }
    }
    fn section(v: &Value) -> Option<&str> {
        match v {
            Value::Object(m) => {
                let r = &m.get("itemSectionRenderer");
                if let Some(r) = r.filter(|r| r["sectionIdentifier"] == "comment-item-section") {
                    return r["contents"].as_array()?.iter().find_map(|c| {
                        c["continuationItemRenderer"]["continuationEndpoint"]["continuationCommand"]["token"].as_str()
                    });
                }
                m.values().find_map(section)
            }
            Value::Array(a) => a.iter().find_map(section),
            _ => None,
        }
    }
    sorted(next).or_else(|| section(next)).map(str::to_owned)
}

/// Whether the watch page says its comments are turned off: the comments section holds a message, no comments.
pub fn comments_off(next: &Value) -> bool {
    fn off(v: &Value) -> bool {
        match v {
            Value::Object(m) => {
                let section = m.get("itemSectionRenderer").filter(|r| r["sectionIdentifier"] == "comment-item-section");
                if let Some(r) = section {
                    return r["contents"]
                        .as_array()
                        .is_some_and(|c| c.iter().any(|c| c.get("messageRenderer").is_some()));
                }
                m.values().any(off)
            }
            Value::Array(a) => a.iter().any(off),
            _ => false,
        }
    }
    off(next)
}

/// How many comments a tracklist is looked for in besides the pinned one.
const LIKED: usize = 5;

/// The pinned comment, then up to five most liked, from a comments reply in either shape: the older
/// commentRenderer, or the newer commentViewModel whose text sits in frameworkUpdates' commentEntityPayload.
pub fn top_comments(v: &Value) -> Vec<String> {
    let mut found: Vec<(bool, u64, String)> = Vec::new();
    let mut pinned_ids = Vec::new();
    walk_comments(v, &mut found, &mut pinned_ids);
    let mutations = v["frameworkUpdates"]["entityBatchUpdate"]["mutations"].as_array();
    for m in mutations.into_iter().flatten() {
        let p = &m["payload"]["commentEntityPayload"];
        let Some(text) = p["properties"]["content"]["content"].as_str() else { continue };
        let id = p["properties"]["commentId"].as_str().unwrap_or("");
        let likes = p["toolbar"]["likeCountNotliked"].as_str().map_or(0, likes);
        found.push((pinned_ids.iter().any(|p| p == id), likes, text.to_owned()));
    }
    // Pinned first, then by likes; a stable sort keeps the reply's own order among equals.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let pinned = usize::from(found.first().is_some_and(|f| f.0));
    found.truncate(pinned + LIKED);
    found.into_iter().map(|f| f.2).collect()
}

fn walk_comments(v: &Value, out: &mut Vec<(bool, u64, String)>, pinned: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if let Some(c) = m.get("commentRenderer") {
                let likes = c["voteCount"]["simpleText"].as_str().map_or(0, likes);
                out.push((c.get("pinnedCommentBadge").is_some(), likes, text(&c["contentText"])));
            } else if let Some(c) = m.get("commentViewModel").filter(|c| c.get("commentId").is_some()) {
                if c.get("pinnedText").is_some() {
                    pinned.push(c["commentId"].as_str().unwrap_or("").to_owned());
                }
            } else {
                m.values().for_each(|x| walk_comments(x, out, pinned));
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk_comments(x, out, pinned)),
        _ => {}
    }
}

/// "1.2K", "3M" or "57" likes as a number.
fn likes(s: &str) -> u64 {
    let s = s.trim().replace(',', "");
    let (n, by) = match s.chars().last() {
        Some('K' | 'k') => (&s[..s.len() - 1], 1e3),
        Some('M' | 'm') => (&s[..s.len() - 1], 1e6),
        _ => (s.as_str(), 1.0),
    };
    n.parse::<f64>().map_or(0, |n| (n * by) as u64)
}

/// The segment playing at `pos_s`: the last one that started at or before it.
pub fn segment_at(segments: &[Segment], pos_s: f64) -> Option<usize> {
    segments.iter().rposition(|s| f64::from(s.start_s) <= pos_s)
}

/// Chapters sit in several renderers depending on the reply; one walk finds them all.
fn chapter_marks(v: &Value, out: &mut Vec<(u32, String)>) {
    match v {
        Value::Object(m) => {
            if let Some(c) = m.get("chapterRenderer") {
                if let Some(ms) = c["timeRangeStartMillis"].as_u64() {
                    out.push(((ms / 1000) as u32, text(&c["title"])));
                }
            } else if let Some(c) = m.get("macroMarkersListItemRenderer") {
                let at = c["onTap"]["watchEndpoint"]["startTimeSeconds"]
                    .as_u64()
                    .map(|s| s as u32)
                    .or_else(|| clock(&text(&c["timeDescription"])));
                if let Some(at) = at {
                    out.push((at, text(&c["title"])));
                }
            } else {
                m.values().for_each(|x| chapter_marks(x, out));
            }
        }
        Value::Array(a) => a.iter().for_each(|x| chapter_marks(x, out)),
        _ => {}
    }
}

/// The next reply holds the description in its panel rather than in videoDetails.
fn described(v: &Value) -> Option<&str> {
    match v {
        Value::Object(m) => match m.get("attributedDescriptionBodyText") {
            Some(d) => d["content"].as_str(),
            None => m.values().find_map(described),
        },
        Value::Array(a) => a.iter().find_map(described),
        _ => None,
    }
}

/// Keeps a list only when it reads as a tracklist: three or more marks, each later than the one before and
/// inside the video, so a stray time in a description is not taken for one.
fn checked(mut s: Vec<Segment>, length_s: u32) -> Option<Vec<Segment>> {
    s.dedup_by(|b, a| a.start_s == b.start_s && a.title == b.title);
    let ordered = s.windows(2).all(|w| w[0].start_s < w[1].start_s);
    let inside = length_s == 0 || s.iter().all(|x| x.start_s < length_s);
    (s.len() >= 3 && ordered && inside).then_some(s)
}

/// Lines like "0:00 Artist - Title", "1:02:33 Title", "\[12:30\] ...", "3. 4:10 ..." or "Title 4:10".
fn timestamped(text: &str) -> Vec<Segment> {
    text.lines().filter_map(timestamped_line).collect()
}

fn timestamped_line(line: &str) -> Option<Segment> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let first = words.iter().take(2).position(|w| stamp(w).is_some());
    let (at, rest) = match first {
        Some(i) if i == 0 || numbering(words[0]) => (stamp(words[i])?, words[i + 1..].join(" ")),
        _ => {
            let last = words.last()?;
            (stamp(last)?, words[..words.len() - 1].join(" "))
        }
    };
    let sep = |c: char| c.is_whitespace() || "-|:".contains(c) || c == '\u{2013}';
    let rest = rest.trim_start_matches(|c: char| sep(c) || ".)]".contains(c)).trim_end_matches(sep);
    (!rest.is_empty() && rest.chars().any(char::is_alphanumeric)).then(|| split_name(at, rest))
}

fn numbering(w: &str) -> bool {
    let d = w.trim_end_matches(['.', ')']);
    w.len() > d.len() && !d.is_empty() && d.chars().all(|c| c.is_ascii_digit())
}

/// A time written as "m:ss" or "h:mm:ss", bare or in brackets.
fn stamp(w: &str) -> Option<u32> {
    let w = w.trim_start_matches(['[', '(']).trim_end_matches([']', ')', ',', '-']);
    let parts: Vec<&str> = w.split(':').collect();
    let shaped = (2..=3).contains(&parts.len())
        && parts.iter().all(|p| !p.is_empty() && p.len() <= 2 && p.bytes().all(|b| b.is_ascii_digit()))
        && parts[1..].iter().all(|p| p.len() == 2 && p.as_bytes()[0] < b'6');
    if shaped { clock(w) } else { None }
}

fn split_name(start_s: u32, name: &str) -> Segment {
    let name = name.trim();
    for sep in [" - ", " \u{2013} ", " \u{2014} "] {
        if let Some((a, t)) = name.split_once(sep) {
            return Segment { start_s, artist: a.trim().to_string(), title: t.trim().to_string() };
        }
    }
    Segment { start_s, artist: String::new(), title: name.to_string() }
}

#[cfg(test)]
mod mix_tests {
    use super::*;
    use serde_json::json;

    fn names(s: &[Segment]) -> Vec<(u32, String)> {
        s.iter().map(|x| (x.start_s, x.name())).collect()
    }

    #[test]
    fn chapters_come_first() {
        let player = json!({"videoDetails": {"shortDescription": "0:00 a\n1:00 b\n2:00 c"}});
        let next = json!({"engagementPanels": [{"x": {"contents": [
            {"macroMarkersListItemRenderer": {"title": {"simpleText": "One - Uno"},
                "onTap": {"watchEndpoint": {"startTimeSeconds": 0}}}},
            {"macroMarkersListItemRenderer": {"title": {"simpleText": "Two - Dos"},
                "timeDescription": {"simpleText": "4:05"}}},
            {"macroMarkersListItemRenderer": {"title": {"runs": [{"text": "Tres"}]},
                "onTap": {"watchEndpoint": {"startTimeSeconds": 3725}}}}]}}]});
        let (from, s) = mix_segments(&[&player, &next], &[], 4000).unwrap();
        assert_eq!(from, Tracklist::Chapters);
        assert_eq!(names(&s), [(0, "One - Uno".into()), (245, "Two - Dos".into()), (3725, "Tres".into())]);
        assert_eq!(s[1].artist, "Two");
    }

    #[test]
    fn chapter_renderer_in_milliseconds() {
        let v = json!({"chapters": [
            {"chapterRenderer": {"title": {"simpleText": "A"}, "timeRangeStartMillis": 0}},
            {"chapterRenderer": {"title": {"simpleText": "B"}, "timeRangeStartMillis": 61500}},
            {"chapterRenderer": {"title": {"simpleText": "C"}, "timeRangeStartMillis": 200000}}]});
        let (_, s) = mix_segments(&[&v], &[], 0).unwrap();
        assert_eq!(s.iter().map(|x| x.start_s).collect::<Vec<_>>(), [0, 61, 200]);
    }

    #[test]
    fn description_with_junk_hours_brackets_and_numbers() {
        let d = "Best mix of the year!\nFollow me: https://example.com\n\nTracklist:\n\
                 1. 0:00 Artist One - First Song\n[12:30] Artist Two \u{2013} Second (Remix)\n\
                 junk 99:99 line\n1:02:33 Only A Title\nLast Song 1:10:00\n\nThanks 4 listening";
        let player = json!({"videoDetails": {"shortDescription": d}});
        let (from, s) = mix_segments(&[&player], &[], 5000).unwrap();
        let next = json!({"panels": [{"attributedDescriptionBodyText": {"content": d}}]});
        assert_eq!(mix_segments(&[&next], &[], 5000).map(|x| x.1), Some(s.clone()));
        assert_eq!(from, Tracklist::Description);
        assert_eq!(
            names(&s),
            [
                (0, "Artist One - First Song".into()),
                (750, "Artist Two - Second (Remix)".into()),
                (3753, "Only A Title".into()),
                (4200, "Last Song".into()),
            ]
        );
    }

    #[test]
    fn out_of_order_or_too_few_or_past_the_end_is_refused() {
        let back = json!({"videoDetails": {"shortDescription": "0:00 a\n5:00 b\n3:00 c\n9:00 d"}});
        assert_eq!(mix_segments(&[&back], &[], 0), None);
        let two = json!({"videoDetails": {"shortDescription": "0:00 a\n5:00 b"}});
        assert_eq!(mix_segments(&[&two], &[], 0), None);
        let long = json!({"videoDetails": {"shortDescription": "0:00 a\n5:00 b\n9:00 c"}});
        assert_eq!(mix_segments(&[&long], &[], 400), None);
        assert!(mix_segments(&[&long], &[], 600).is_some());
    }

    #[test]
    fn comment_is_the_last_try() {
        let player = json!({"videoDetails": {"shortDescription": "no list here 3:00"}});
        let c = "tracklist pls\n00:00 X - One\n03:10 Y - Two\n(07:45) Z - Three";
        let (from, s) = mix_segments(&[&player], &[c], 600).unwrap();
        assert_eq!(from, Tracklist::Comment);
        assert_eq!(s[2].start_s, 465);
        assert_eq!(s[2].artist, "Z");
    }

    #[test]
    fn lookup_by_position() {
        let s: Vec<Segment> = [0, 100, 250].iter().map(|&t| split_name(t, "a - b")).collect();
        assert_eq!(segment_at(&s, 0.0), Some(0));
        assert_eq!(segment_at(&s, 99.9), Some(0));
        assert_eq!(segment_at(&s, 100.0), Some(1));
        assert_eq!(segment_at(&s, 9999.0), Some(2));
        let late: Vec<Segment> = [30, 100, 250].iter().map(|&t| split_name(t, "a")).collect();
        assert_eq!(segment_at(&late, 10.0), None);
    }

    #[test]
    fn comments_are_read_in_both_shapes_pinned_first() {
        let next = json!({"engagementPanels": [{"sortFilterSubMenuRenderer": {"subMenuItems": [
            {"title": "Top", "serviceEndpoint": {"continuationCommand": {"token": "TOP"}}},
            {"title": "Newest", "serviceEndpoint": {"continuationCommand": {"token": "NEW"}}}]}}],
            "contents": {"itemSectionRenderer": {"sectionIdentifier": "comment-item-section", "contents": [
                {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "SEC"}}}}]}}});
        assert_eq!(comments_token(&next).as_deref(), Some("TOP"));
        let plain = json!({"x": {"itemSectionRenderer": {"sectionIdentifier": "comment-item-section", "contents": [
            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "SEC"}}}}]}}});
        assert_eq!(comments_token(&plain).as_deref(), Some("SEC"));
        // As ANDROID_VR answers (seen 2026-12-28 for _PIpmMt57CA): the menu reloads the panel, no command.
        let vr = json!({"engagementPanels": [{"engagementPanelSectionListRenderer": {
            "panelIdentifier": "comment-item-section", "header": {"engagementPanelTitleHeaderRenderer": {"menu": {
            "sortFilterSubMenuRenderer": {"subMenuItems": [
                {"title": "Top", "selected": true, "continuation": {"reloadContinuationData": {"continuation": "VRTOP"}}},
                {"title": "Newest", "continuation": {"reloadContinuationData": {"continuation": "VRNEW"}}}]}}}}}}]});
        assert_eq!(comments_token(&vr).as_deref(), Some("VRTOP"));
        let off = json!({"x": {"itemSectionRenderer": {"sectionIdentifier": "comment-item-section", "contents": [
            {"messageRenderer": {"text": {"runs": [{"text": "Comments are turned off. "}]}}}]}}});
        assert!(comments_token(&off).is_none() && comments_off(&off) && !comments_off(&plain));
        let list = "0:00 A - One\n4:00 B - Two\n8:00 C - Three";
        let view = |id: &str, pin: bool| {
            let mut m = json!({"commentId": id, "commentKey": "k"});
            if pin {
                m["pinnedText"] = json!("Pinned by mixer");
            }
            json!({"commentThreadRenderer": {"commentViewModel": {"commentViewModel": m}}})
        };
        let entity = |id: &str, text: &str, likes: &str| {
            json!({"payload": {"commentEntityPayload": {"properties": {"commentId": id, "content": {"content": text}},
                "toolbar": {"likeCountNotliked": likes}}}})
        };
        let reply = json!({
            "onResponseReceivedEndpoints": [{"reloadContinuationItemsCommand": {"continuationItems": [
                view("a", false), view("b", false), view("p", true)]}}],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [
                entity("a", "great mix 1:00", "12"), entity("b", list, "1.2K"), entity("p", "thanks all", "3")]}}});
        let texts = top_comments(&reply);
        assert_eq!(texts[0], "thanks all");
        assert_eq!(texts[1], list);
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let (from, s) = mix_segments(&[], &refs, 600).unwrap();
        assert_eq!((from, s.len(), s[2].artist.as_str()), (Tracklist::Comment, 3, "C"));
        let old = json!({"items": [
            {"commentThreadRenderer": {"comment": {"commentRenderer": {"contentText": {"runs": [{"text": "nice"}]},
                "voteCount": {"simpleText": "40"}}}}},
            {"commentThreadRenderer": {"comment": {"commentRenderer": {"contentText": {"runs": [{"text": list}]},
                "voteCount": {"simpleText": "2K"}, "pinnedCommentBadge": {}}}}}]});
        assert_eq!(top_comments(&old), vec![list.to_string(), "nice".to_string()]);
        assert_eq!(likes("1,234"), 1234);
    }

    #[test]
    fn a_song_got_ahead_waits_out_the_advert_and_a_held_link_is_not_tried_early() {
        assert!(gives_up_on_held(HELD_BUDGET, false));
        assert!(!gives_up_on_held(HELD_BUDGET - Duration::from_millis(1), false));
        assert!(!gives_up_on_held(Duration::from_secs(60), true));
        assert!(!worth_probing(Duration::from_millis(5000)));
        assert!(worth_probing(Duration::from_millis(4300)));
        assert!(worth_probing(Duration::from_millis(3294)));
        let (c, signed) = at(0);
        came_from("came_from__", c, signed);
        assert_eq!(source_of("came_from__"), Some(who(c, signed)));
        assert_eq!(source_of("never_asked"), None);
        assert_eq!(param("https://r.googlevideo.com/videoplayback?a=1&itag=251&n=2", "itag"), Some("251"));
        assert_eq!(param("https://r.googlevideo.com/videoplayback?xitag=1", "itag"), None);
    }
}
