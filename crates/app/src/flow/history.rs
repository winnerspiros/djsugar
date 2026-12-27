//! Flow's taste from what the owner hears elsewhere: the plays, likes and top songs of the services he is signed
//! in to, asked a page at a time on a thread of their own, kept on the device among the small caches.
//! Each source's say in the taste is a weight learned from what he lets play, like the planner's own.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use sugar_net::{Heard, Played};

/// How often the sources are asked again, in seconds: a few small pages, so mobile data is fine.
const EVERY: u64 = 6 * 3600;
/// A play's weight halves over this many days, as the planner's own plays do.
const HALF_LIFE: f32 = 30.0;
/// How fast a source's weight follows what is let play or skipped.
const RATE: f32 = 0.05;
/// Most rows kept of one source.
const KEEP: usize = 3000;
/// Where the Last.fm username is kept, in the app's store.
const LASTFM_FILE: &str = "lastfm_user";

/// A signed-in service's history through its own client, or `None` when it could not be had.
pub type Ask = Arc<dyn Fn(crate::hub::Service) -> Option<Vec<Played>> + Send + Sync>;

/// A source's history: its plays, likes and top songs newer than a cursor where it can tell; nothing on failure.
pub trait HistorySource: Send {
    fn name(&self) -> &'static str;
    /// Whether its plays carry their own times; those that do not are told new from the newest kept.
    fn timed(&self) -> bool;
    fn fetch(&self, since: u64) -> Vec<Played>;
}

/// A streaming service, through the hub's client and its sign-in.
struct Hub {
    sv: crate::hub::Service,
    ask: Ask,
}

impl HistorySource for Hub {
    fn name(&self) -> &'static str {
        self.sv.name()
    }

    fn timed(&self) -> bool {
        !matches!(self.sv, crate::hub::Service::YouTube)
    }

    fn fetch(&self, _since: u64) -> Vec<Played> {
        (self.ask)(self.sv).unwrap_or_default()
    }
}

/// Last.fm's scrobbles of the username set in Settings, with the key of `DJSUGAR_LASTFM_KEY`.
struct LastFm {
    user: String,
    key: String,
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

impl HistorySource for LastFm {
    fn name(&self) -> &'static str {
        "lastfm"
    }

    fn timed(&self) -> bool {
        true
    }

    fn fetch(&self, since: u64) -> Vec<Played> {
        let url = format!(
            "https://ws.audioscrobbler.com/2.0/?method=user.getrecenttracks&user={}&api_key={}&format=json&limit=200&from={since}",
            encode(&self.user),
            encode(&self.key)
        );
        let body = sugar_net::http::get_if(&url, None, &[]).ok().flatten().map(|b| b.0).unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        lastfm_rows(&v)
    }
}

/// The scrobbles of a reply, with their times; the song playing now has none and waits for the next round.
fn lastfm_rows(v: &serde_json::Value) -> Vec<Played> {
    let rows = v["recenttracks"]["track"].as_array().into_iter().flatten();
    rows.filter_map(|t| {
        Some(Played {
            at: t["date"]["uts"].as_str()?.parse().ok()?,
            artist: t["artist"]["#text"].as_str()?.to_owned(),
            title: t["name"].as_str()?.to_owned(),
            isrc: String::new(),
            seconds: 0,
            how: Heard::Played,
        })
    })
    .collect()
}

/// The services with a history the hub can ask for.
const SERVICES: [crate::hub::Service; 6] = {
    use crate::hub::Service::{Deezer, Instagram, SoundCloud, Spotify, Tidal, YouTube};
    [YouTube, Spotify, Tidal, SoundCloud, Instagram, Deezer]
};

/// The sources asked: the services in `on`, and Last.fm with a username and a key.
fn sources(ask: &Ask, on: &[crate::hub::Service]) -> Vec<Box<dyn HistorySource>> {
    let mut out: Vec<Box<dyn HistorySource>> = SERVICES
        .into_iter()
        .filter(|sv| on.contains(sv))
        .map(|sv| Box::new(Hub { sv, ask: ask.clone() }) as Box<dyn HistorySource>)
        .collect();
    let key = std::env::var("DJSUGAR_LASTFM_KEY").unwrap_or_default();
    let user = lastfm_user();
    if !key.is_empty() && !user.is_empty() {
        out.push(Box::new(LastFm { user, key }));
    }
    out
}

/// The switch in Settings for a service's history.
pub fn switch(sv: crate::hub::Service) -> Option<crate::settings::Opt> {
    use crate::hub::Service;
    use crate::settings::Opt;
    Some(match sv {
        Service::YouTube => Opt::HistoryYouTube,
        Service::Spotify => Opt::HistorySpotify,
        Service::Tidal => Opt::HistoryTidal,
        Service::SoundCloud => Opt::HistorySoundCloud,
        Service::Instagram => Opt::HistoryInstagram,
        Service::Deezer => Opt::HistoryDeezer,
        _ => return None,
    })
}

fn lastfm_cell() -> &'static Mutex<String> {
    static U: OnceLock<Mutex<String>> = OnceLock::new();
    U.get_or_init(|| {
        let kept = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(LASTFM_FILE)).ok());
        Mutex::new(kept.unwrap_or_default().trim().to_owned())
    })
}

/// The Last.fm username set, empty if none.
pub fn lastfm_user() -> String {
    lastfm_cell().lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Sets the Last.fm username ("-" clears it); its scrobbles are asked on the next round, which is now.
pub fn set_lastfm_user(name: &str) {
    let name = if name.trim() == "-" { "" } else { name.trim() };
    name.clone_into(&mut lastfm_cell().lock().unwrap_or_else(PoisonError::into_inner));
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::write(d.join(LASTFM_FILE), name);
    }
    if let Some(d) = dir() {
        let _ = std::fs::remove_file(d.join("fetched"));
    }
}

fn dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("flow-history"))
}

fn file(name: &str) -> Option<PathBuf> {
    dir().map(|d| d.join(format!("{name}.tsv")))
}

fn line(h: &Played) -> String {
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    let how = match h.how {
        Heard::Played => "p",
        Heard::Liked => "l",
        Heard::Top => "t",
    };
    let (a, t, i) = (clean(&h.artist), clean(&h.title), clean(&h.isrc));
    format!("{}\t{how}\t{}\t{i}\t{a}\t{t}\n", h.at, h.seconds)
}

fn read(name: &str) -> Vec<Played> {
    let text = file(name).and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut p = l.splitn(6, '\t');
            Some(Played {
                at: p.next()?.parse().ok()?,
                how: match p.next()? {
                    "l" => Heard::Liked,
                    "t" => Heard::Top,
                    _ => Heard::Played,
                },
                seconds: p.next()?.parse().ok()?,
                isrc: p.next()?.into(),
                artist: p.next()?.into(),
                title: p.next()?.into(),
            })
        })
        .collect()
}

fn song(p: &Played) -> String {
    super::audience::norm(&p.artist, &p.title)
}

/// A source's kept rows and a new fetch together: likes and tops are states, taken whole from a fetch that has
/// any; timed plays are told apart by song and time, so repeats count; untimed ones are new down to the newest
/// kept.
fn merge(mut kept: Vec<Played>, new: Vec<Played>, timed: bool) -> Vec<Played> {
    for how in [Heard::Liked, Heard::Top] {
        if new.iter().any(|p| p.how == how) {
            kept.retain(|p| p.how != how);
        }
    }
    let plays = || kept.iter().filter(|p| p.how == Heard::Played);
    let seen: HashSet<(String, u64)> = plays().map(|p| (song(p), p.at)).collect();
    let newest = plays().max_by_key(|p| p.at).map(song);
    let mut reached = false;
    let mut add = Vec::new();
    for p in new {
        let fresh = match p.how {
            Heard::Played if timed => p.at > 0 && !seen.contains(&(song(&p), p.at)),
            Heard::Played => {
                reached |= newest.as_deref() == Some(song(&p).as_str());
                !reached
            }
            _ => !add.iter().any(|k: &Played| k.how == p.how && song(k) == song(&p)),
        };
        if fresh {
            add.push(p);
        }
    }
    kept.append(&mut add);
    kept.sort_by_key(|r| std::cmp::Reverse(r.at));
    kept.truncate(KEEP);
    kept
}

/// What one song earned from the histories, each source weighed by its weight.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Credit {
    pub liked: f32,
    /// Plays faded by age, and top songs, counted as the planner's own plays.
    pub plays: f32,
    /// Days since it was last heard there.
    pub age: Option<f32>,
}

/// Every source's rows by song, by recording code and by artist, and each source's learned weight.
#[derive(Default)]
pub struct Taste {
    songs: HashMap<String, Vec<(&'static str, Played)>>,
    isrcs: HashMap<String, String>,
    artists: HashMap<String, Vec<(&'static str, u64)>>,
    weights: HashMap<String, f32>,
    on: Vec<&'static str>,
}

impl Taste {
    fn build(on: &[&'static str], weights: HashMap<String, f32>) -> Self {
        let mut t = Self { weights, on: on.to_vec(), ..Self::default() };
        let now = crate::plays::now();
        for &name in on {
            for p in read(name) {
                let at = if p.at == 0 { now } else { p.at };
                t.artists.entry(super::audience::norm(&p.artist, "")).or_default().push((name, at));
                if p.title.is_empty() {
                    continue;
                }
                if !p.isrc.is_empty() {
                    t.isrcs.insert(p.isrc.to_uppercase(), song(&p));
                }
                t.songs.entry(song(&p)).or_default().push((name, p));
            }
        }
        t
    }

    fn weight(&self, name: &str) -> f32 {
        self.weights.get(name).copied().unwrap_or(1.0)
    }

    fn rows(&self, artist: &str, title: &str, isrc: &str) -> &[(&'static str, Played)] {
        let by_code = (!isrc.is_empty()).then(|| self.isrcs.get(&isrc.to_uppercase())).flatten();
        let key = by_code.cloned().unwrap_or_else(|| super::audience::norm(artist, title));
        self.songs.get(&key).map_or(&[], Vec::as_slice)
    }

    /// A song's credit, found by its recording code where both sides have one, else by artist and title; with
    /// `seconds` known (not 0), a row longer or shorter by over 15 s is another recording.
    pub fn credit(&self, artist: &str, title: &str, isrc: &str, seconds: u32) -> Credit {
        let now = crate::plays::now();
        let mut c = Credit::default();
        for (name, p) in self.rows(artist, title, isrc) {
            if seconds > 0 && p.seconds > 0 && seconds.abs_diff(p.seconds) > 15 {
                continue;
            }
            let w = self.weight(name);
            match p.how {
                Heard::Liked => c.liked += w,
                Heard::Top => c.plays += 2.0 * w,
                Heard::Played => {
                    let days = now.saturating_sub(p.at) as f32 / 86_400.0;
                    c.plays += w * 0.5f32.powf(days / HALF_LIFE);
                    c.age = Some(c.age.map_or(days, |a: f32| a.min(days)));
                }
            }
        }
        c
    }

    /// The songs liked on the services, the latest first, as artist and title.
    pub fn liked(&self) -> Vec<(String, String)> {
        let mut rows: Vec<&Played> =
            self.songs.values().flatten().map(|(_, p)| p).filter(|p| p.how == Heard::Liked).collect();
        rows.sort_by_key(|p| std::cmp::Reverse(p.at));
        rows.into_iter().map(|p| (p.artist.clone(), p.title.clone())).collect()
    }

    /// How much the owner hears `artist` elsewhere, faded by age: his top artists there.
    pub fn artist(&self, artist: &str) -> f32 {
        let now = crate::plays::now();
        let rows = self.artists.get(&super::audience::norm(artist, "")).into_iter().flatten();
        rows.map(|&(n, at)| self.weight(n) * 0.5f32.powf(now.saturating_sub(at) as f32 / 86_400.0 / HALF_LIFE)).sum()
    }
}

fn store() -> &'static Mutex<Taste> {
    static T: OnceLock<Mutex<Taste>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(Taste::build(&[], weights_kept())))
}

/// Set when the histories changed, so the planner's pool is made again with them.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether the histories changed since last asked.
pub fn changed() -> bool {
    CHANGED.swap(false, Ordering::Relaxed)
}

/// The taste the histories give, for the planner and the audience's familiarity.
pub fn taste() -> std::sync::MutexGuard<'static, Taste> {
    store().lock().unwrap_or_else(PoisonError::into_inner)
}

fn weights_kept() -> HashMap<String, f32> {
    let text = dir().and_then(|d| std::fs::read_to_string(d.join("weights")).ok()).unwrap_or_default();
    text.lines().filter_map(|l| l.split_once('\t').and_then(|(n, w)| Some((n.to_owned(), w.parse().ok()?)))).collect()
}

fn rebuild(on: &[&'static str]) {
    let weights = std::mem::take(&mut taste().weights);
    let t = Taste::build(on, weights);
    *taste() = t;
    CHANGED.store(true, Ordering::Relaxed);
}

/// Asks the services in `on` (signed in, their switch on) and Last.fm again when due, on a thread of its own.
pub fn refresh_soon(ask: &Ask, on: &[crate::hub::Service]) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let todo = sources(ask, on);
    let names: Vec<&'static str> = todo.iter().map(|s| s.name()).collect();
    if taste().on != names {
        rebuild(&names);
    }
    let Some(dir) = dir() else { return };
    let stamp = dir.join("fetched");
    let since = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if since.is_some_and(|e| e.as_secs() < EVERY) || todo.is_empty() || BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    // From an hour before the last round, so a play logged late is still had; repeats are told apart.
    let cursor = since.map_or(0, |e| crate::plays::now().saturating_sub(e.as_secs() + 3600));
    let _ = std::thread::Builder::new().name("flow-history".into()).spawn(move || {
        djsugar_engine::background::lower_priority();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&stamp, b"");
        for s in &todo {
            let new = s.fetch(cursor);
            crate::log::note(&format!("flow history: {} gave {} rows", s.name(), new.len()));
            if new.is_empty() {
                continue;
            }
            let rows = merge(read(s.name()), new, s.timed());
            if let Some(f) = file(s.name()) {
                let _ = std::fs::write(f, rows.iter().map(line).collect::<String>());
            }
        }
        rebuild(&names);
        crate::small_cache::trim_soon();
        BUSY.store(false, Ordering::Relaxed);
    });
}

/// How a song went that the histories spoke for: `heard` the part played, so each source that credited it
/// earns or loses a say.
pub fn feedback(artist: &str, title: &str, heard: f32) {
    let y = if heard >= 0.8 {
        1.0
    } else if heard < 0.25 {
        0.0
    } else {
        return;
    };
    let mut t = taste();
    let names: Vec<&'static str> = t.rows(artist, title, "").iter().map(|r| r.0).collect();
    if names.is_empty() {
        return;
    }
    for n in names {
        let w = t.weights.entry(n.to_owned()).or_insert(1.0);
        *w = (*w + RATE * (y - 0.5)).clamp(0.0, 3.0);
    }
    let text: String = t.weights.iter().map(|(n, w)| format!("{n}\t{w}\n")).collect();
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("weights"), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(title: &str, at: u64, how: Heard) -> Played {
        Played { artist: "Daft Punk".into(), title: title.into(), isrc: String::new(), seconds: 320, at, how }
    }

    #[test]
    fn credit_matches_by_code_name_and_length() {
        let mut t = Taste::default();
        let now = crate::plays::now();
        let mut liked = row("One More Time", now, Heard::Liked);
        liked.isrc = "GBDUW0000059".into();
        t.isrcs.insert("GBDUW0000059".into(), song(&liked));
        t.songs.insert(song(&liked), vec![("spotify", liked), ("youtube", row("One More Time", now, Heard::Played))]);
        let c = t.credit("Daft Punk", "One More Time (Radio Edit)", "", 322);
        assert!(c.liked > 0.9 && c.plays > 0.9 && c.age.is_some());
        assert!(t.credit("Someone", "Else", "gbduw0000059", 0).liked > 0.9, "the code finds it under any name");
        assert_eq!(t.credit("Daft Punk", "One More Time", "", 200), Credit::default());
        t.weights.insert("spotify".into(), 0.0);
        assert!(t.credit("daft punk", "one more time", "", 0).liked < 0.01);
    }

    #[test]
    fn repeat_plays_count_and_untimed_stop_at_the_newest_kept() {
        let kept = vec![row("A", 100, Heard::Played), row("B", 50, Heard::Liked)];
        let new = vec![row("A", 100, Heard::Played), row("A", 200, Heard::Played), row("C", 0, Heard::Liked)];
        let got = merge(kept.clone(), new, true);
        let plays: Vec<u64> = got.iter().filter(|p| p.how == Heard::Played).map(|p| p.at).collect();
        assert_eq!(plays, [200, 100]);
        let likes: Vec<&str> = got.iter().filter(|p| p.how == Heard::Liked).map(|p| p.title.as_str()).collect();
        assert_eq!(likes, ["C"], "likes are taken whole from the fetch");
        let new = vec![row("D", 300, Heard::Played), row("A", 290, Heard::Played), row("E", 280, Heard::Played)];
        let got = merge(kept, new, false);
        assert_eq!(got.iter().filter(|p| p.how == Heard::Played).count(), 2);
    }

    #[test]
    fn lastfm_rows_leave_out_the_song_playing_now() {
        let v = serde_json::json!({"recenttracks": {"track": [
            {"artist": {"#text": "Daft Punk"}, "name": "Aerodynamic", "@attr": {"nowplaying": "true"}},
            {"artist": {"#text": "Daft Punk"}, "name": "One More Time", "date": {"uts": "1700000000"}}]}});
        let rows = lastfm_rows(&v);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].title.as_str(), rows[0].at), ("One More Time", 1_700_000_000));
        assert_eq!(encode("a b/é"), "a%20b%2F%C3%A9");
    }
}
