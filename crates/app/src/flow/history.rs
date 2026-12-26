//! Flow's taste from what the owner hears elsewhere: the plays and likes of the services he is signed in to, asked
//! a page at a time on a thread of their own, kept on the device among the small caches and never sent on.
//! Each service's say in the taste is a weight learned from what he lets play, like the planner's own.

use crate::hub::Service;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// How often the services are asked again, in seconds: a few small pages, so mobile data is fine.
const EVERY: u64 = 6 * 3600;
/// A heard song's weight halves over this many days, as the planner's own plays do.
const HALF_LIFE: f32 = 30.0;
/// How fast a service's weight follows what is let play or skipped.
const RATE: f32 = 0.05;
/// Most rows kept of one service.
const KEEP: usize = 2000;

/// One page of an account's list, or `None` when it could not be had.
pub type Ask = Arc<dyn Fn(Service, &str) -> Option<Vec<sugar_net::Hit>> + Send + Sync>;

/// One song the owner heard or kept on a service, `at` when (seconds since the epoch).
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub artist: String,
    pub title: String,
    pub seconds: u32,
    pub at: u64,
    pub liked: bool,
}

/// A service's history: its recent plays and the songs it keeps, newer than `since`; nothing on any failure.
pub trait HistorySource: Send {
    fn service(&self) -> Service;
    fn fetch(&self, since: u64) -> Vec<Heard>;
}

/// A service read through the lists its client already offers: each list's name and whether it is of likes.
struct Lists {
    sv: Service,
    lists: &'static [(&'static str, bool)],
    ask: Ask,
}

impl HistorySource for Lists {
    fn service(&self) -> Service {
        self.sv
    }

    fn fetch(&self, since: u64) -> Vec<Heard> {
        let now = crate::plays::now();
        let mut out = Vec::new();
        for &(list, liked) in self.lists {
            // Lists come newest first with no times of their own: a minute apart, from now back.
            let hits = (self.ask)(self.sv, list).unwrap_or_default();
            out.extend(hits.into_iter().enumerate().map(|(i, h)| Heard {
                artist: h.artist,
                title: h.title,
                seconds: h.seconds,
                at: now.saturating_sub(60 * i as u64).max(since),
                liked,
            }));
        }
        out
    }
}

/// The sources the app can reach, each through its own client and sign-in.
pub fn sources(ask: &Ask) -> Vec<Box<dyn HistorySource>> {
    const TABLE: [(Service, &[(&str, bool)]); 6] = [
        (Service::YouTube, &[("FEmusic_history", false), ("liked", true)]),
        (Service::Spotify, &[("liked", true)]),
        (Service::Tidal, &[("liked", true)]),
        (Service::SoundCloud, &[("liked", true)]),
        (Service::Instagram, &[("liked", true)]),
        (Service::Deezer, &[("liked", true)]),
    ];
    TABLE.iter().map(|&(sv, lists)| Box::new(Lists { sv, lists, ask: ask.clone() }) as Box<dyn HistorySource>).collect()
}

/// The switch in Settings for a service's history.
pub fn switch(sv: Service) -> Option<crate::settings::Opt> {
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

fn dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("flow-history"))
}

fn file(sv: Service) -> Option<PathBuf> {
    dir().map(|d| d.join(format!("{}.tsv", sv.name())))
}

fn line(h: &Heard) -> String {
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    format!("{}\t{}\t{}\t{}\t{}\n", h.at, u8::from(h.liked), h.seconds, clean(&h.artist), clean(&h.title))
}

fn read(sv: Service) -> Vec<Heard> {
    let text = file(sv).and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut p = l.splitn(5, '\t');
            Some(Heard {
                at: p.next()?.parse().ok()?,
                liked: p.next()? == "1",
                seconds: p.next()?.parse().ok()?,
                artist: p.next()?.into(),
                title: p.next()?.into(),
            })
        })
        .collect()
}

/// What one song or artist earned from the services' histories.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Credit {
    /// Liked on a service, weighed by its weight; plays faded by age, so many as the planner's own.
    pub liked: f32,
    pub plays: f32,
    /// Days since it was last heard there.
    pub age: Option<f32>,
}

/// Every service's rows by song and by artist, and each service's learned weight.
#[derive(Default)]
pub struct Taste {
    songs: HashMap<String, Vec<(Service, Heard)>>,
    artists: HashMap<String, Vec<(Service, u64)>>,
    weights: HashMap<Service, f32>,
    on: Vec<Service>,
}

impl Taste {
    fn build(on: &[Service], weights: HashMap<Service, f32>) -> Self {
        let mut t = Self { weights, on: on.to_vec(), ..Self::default() };
        for &sv in on {
            for h in read(sv) {
                let artist = super::audience::norm(&h.artist, "");
                t.artists.entry(artist).or_default().push((sv, h.at));
                t.songs.entry(super::audience::norm(&h.artist, &h.title)).or_default().push((sv, h));
            }
        }
        t
    }

    fn weight(&self, sv: Service) -> f32 {
        self.weights.get(&sv).copied().unwrap_or(1.0)
    }

    /// The credit of a song by `artist` and `title`, `seconds` long if known (0 if not): a row of another
    /// length by more than 15 s is another recording.
    pub fn credit(&self, artist: &str, title: &str, seconds: u32) -> Credit {
        let now = crate::plays::now();
        let mut c = Credit::default();
        for (sv, h) in self.songs.get(&super::audience::norm(artist, title)).into_iter().flatten() {
            if seconds > 0 && h.seconds > 0 && seconds.abs_diff(h.seconds) > 15 {
                continue;
            }
            let w = self.weight(*sv);
            let days = now.saturating_sub(h.at) as f32 / 86_400.0;
            if h.liked {
                c.liked += w;
            } else {
                c.plays += w * 0.5f32.powf(days / HALF_LIFE);
                c.age = Some(c.age.map_or(days, |a: f32| a.min(days)));
            }
        }
        c
    }

    /// How much the owner hears `artist` on the services, faded by age: his top artists there.
    pub fn artist(&self, artist: &str) -> f32 {
        let now = crate::plays::now();
        let rows = self.artists.get(&super::audience::norm(artist, "")).into_iter().flatten();
        rows.map(|&(sv, at)| self.weight(sv) * 0.5f32.powf(now.saturating_sub(at) as f32 / 86_400.0 / HALF_LIFE)).sum()
    }
}

fn store() -> &'static Mutex<Taste> {
    static T: OnceLock<Mutex<Taste>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(Taste::build(&[], weights_kept())))
}

/// The taste the histories give, for the planner and the audience's familiarity.
pub fn taste() -> std::sync::MutexGuard<'static, Taste> {
    store().lock().unwrap_or_else(PoisonError::into_inner)
}

fn weights_kept() -> HashMap<Service, f32> {
    let text = dir().and_then(|d| std::fs::read_to_string(d.join("weights")).ok()).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let (name, w) = l.split_once('\t')?;
            Some((Service::ALL.into_iter().find(|s| s.name() == name)?, w.parse().ok()?))
        })
        .collect()
}

/// Asks the services in `on` (signed in, their switch on) again when due, on a thread of its own.
pub fn refresh_soon(ask: &Ask, on: Vec<Service>) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if taste().on != on {
        let weights = std::mem::take(&mut taste().weights);
        *taste() = Taste::build(&on, weights);
    }
    let Some(dir) = dir() else { return };
    let stamp = dir.join("fetched");
    let since = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if since.is_some_and(|e| e.as_secs() < EVERY) || on.is_empty() || BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let cursor = crate::plays::now().saturating_sub(since.map_or(EVERY, |e| e.as_secs()));
    let todo: Vec<Box<dyn HistorySource>> = sources(ask).into_iter().filter(|s| on.contains(&s.service())).collect();
    let _ =
        std::thread::Builder::new().name("flow-history".into()).spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&stamp, b"");
            for s in todo {
                let new = s.fetch(cursor);
                crate::log::note(&format!("flow history: {} gave {} rows", s.service().name(), new.len()));
                if new.is_empty() {
                    continue;
                }
                let mut rows = read(s.service());
                // Likes are a state, asked whole: the new ones stand for all; a play still on top is not new.
                rows.retain(|r| !r.liked);
                let seen: std::collections::HashSet<String> =
                    rows.iter().map(|r| super::audience::norm(&r.artist, &r.title)).collect();
                rows.extend(new.into_iter().filter(|h| {
                    h.liked || (h.at > cursor && !seen.contains(&super::audience::norm(&h.artist, &h.title)))
                }));
                rows.sort_by_key(|r| std::cmp::Reverse(r.at));
                rows.truncate(KEEP);
                if let Some(f) = file(s.service()) {
                    let _ = std::fs::write(f, rows.iter().map(line).collect::<String>());
                }
            }
            let weights = std::mem::take(&mut taste().weights);
            let on = taste().on.clone();
            *taste() = Taste::build(&on, weights);
            crate::small_cache::trim_soon();
            BUSY.store(false, Ordering::Relaxed);
        });
}

/// How a song went that the histories spoke for: `heard` the part played, so each service that credited it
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
    let svs: Vec<Service> =
        t.songs.get(&super::audience::norm(artist, title)).into_iter().flatten().map(|r| r.0).collect();
    if svs.is_empty() {
        return;
    }
    for sv in svs {
        let w = t.weights.entry(sv).or_insert(1.0);
        *w = (*w + RATE * (y - 0.5)).clamp(0.0, 3.0);
    }
    let text: String = t.weights.iter().map(|(sv, w)| format!("{}\t{w}\n", sv.name())).collect();
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("weights"), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credit_matches_by_name_and_length() {
        let mut t = Taste::default();
        let h =
            |liked, at| Heard { artist: "Daft Punk".into(), title: "One More Time".into(), seconds: 320, at, liked };
        let now = crate::plays::now();
        t.songs.insert(
            crate::flow::audience::norm("Daft Punk", "One More Time"),
            vec![(Service::Spotify, h(true, now)), (Service::YouTube, h(false, now))],
        );
        let c = t.credit("Daft Punk", "One More Time (Radio Edit)", 322);
        assert!(c.liked > 0.9 && c.plays > 0.9 && c.age.is_some());
        assert_eq!(t.credit("Daft Punk", "One More Time", 200), Credit::default());
        t.weights.insert(Service::Spotify, 0.0);
        assert!(t.credit("daft punk", "one more time", 0).liked < 0.01);
    }
}
