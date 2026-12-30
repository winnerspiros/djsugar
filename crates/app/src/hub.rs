//! Streaming hub: services searched and fetched on worker threads, their
//! audio cached on disk and loaded to the decks like any file.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use sugar_net::archive::Archive;
use sugar_net::audius::Audius;
use sugar_net::bandcamp::Bandcamp;
use sugar_net::catalog::{self, Which};
use sugar_net::hearthis::HearThis;
use sugar_net::mixcloud::Mixcloud;
use sugar_net::soundcloud::SoundCloud;
use sugar_net::youtube::Segment;
use sugar_net::youtube::YouTube;
use sugar_net::ytmusic::{self, Channel};
use sugar_net::{Hit, Result};

use crate::state::Art;

/// Pixels on a side of a hit's picture in the list.
const THUMB: usize = 96;
/// Pictures fetched at once.
const FETCHERS: usize = 4;
/// How many past searches are kept.
const RECENT: usize = 8;
/// The most tracks suggested for one.
const SUGGESTED: usize = 50;
/// Where suggestions come from, whichever service is shown: the first service in use that keeps a radio for
/// every song; while none is, its asks are refused and the player falls back on the songs it has linked.
pub fn suggester() -> Service {
    crate::services::suggester().unwrap_or(Service::YouTube)
}

/// `recent` with `query` moved to its front, the oldest dropped past [`RECENT`].
fn remembered(recent: &[String], query: &str) -> Vec<String> {
    let same = |r: &String| r.eq_ignore_ascii_case(query);
    let rest = recent.iter().filter(|r| !same(r)).cloned();
    std::iter::once(query.to_owned()).chain(rest).take(RECENT).collect()
}

/// A service tab, in DJ Sugar's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    YouTube,
    SoundCloud,
    Audius,
    Archive,
    Spotify,
    Bandcamp,
    HearThis,
    Mixcloud,
    Deezer,
    AppleMusic,
    Tidal,
    Beatport,
    Vk,
    Instagram,
    AmazonMusic,
    Audiomack,
    Panik,
    /// An installed service mod, by its place for the run.
    Mod(u8),
}

impl Service {
    pub const ALL: [Self; 17] = [
        Self::YouTube,
        Self::SoundCloud,
        Self::Spotify,
        Self::AppleMusic,
        Self::Deezer,
        Self::Tidal,
        Self::Beatport,
        Self::AmazonMusic,
        Self::Vk,
        Self::Instagram,
        Self::Audiomack,
        Self::Panik,
        Self::Mixcloud,
        Self::Bandcamp,
        Self::Audius,
        Self::HearThis,
        Self::Archive,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Mod(n) => crate::mods::service::slotted(n).map_or(crate::services::UNKNOWN, |(_, name, _)| name),
            Self::YouTube => "YOUTUBE",
            Self::SoundCloud => "SOUNDCLOUD",
            Self::Audius => "AUDIUS",
            Self::Archive => "ARCHIVE",
            Self::Spotify => "SPOTIFY",
            Self::Bandcamp => "BANDCAMP",
            Self::HearThis => "HEARTHIS",
            Self::Mixcloud => "MIXCLOUD",
            Self::Deezer => "DEEZER",
            Self::AppleMusic => "APPLE MUSIC",
            Self::Tidal => "TIDAL",
            Self::Beatport => "BEATPORT",
            Self::Vk => "VK",
            Self::Instagram => "INSTAGRAM",
            Self::AmazonMusic => "AMAZON MUSIC",
            Self::Audiomack => "AUDIOMACK",
            Self::Panik => "PANIK",
        }
    }

    /// The service a saved song names by [`Self::name`], a built-in one or an installed mod's.
    pub fn named(name: &str) -> Option<Self> {
        let mods = crate::mods::service::installed().into_iter().map(|m| m.service());
        Self::ALL.into_iter().chain(mods).find(|s| s.name() == name)
    }

    /// Its place in [`Self::ALL`]; a mod's is the place after them all, which no account fills.
    fn at(self) -> usize {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(Self::ALL.len())
    }

    /// The name in running text.
    pub fn title(self) -> &'static str {
        match self {
            Self::Mod(n) => crate::mods::service::slotted(n).map_or(crate::services::UNKNOWN, |(_, _, title)| title),
            Self::YouTube => "YouTube",
            Self::SoundCloud => "SoundCloud",
            Self::Audius => "Audius",
            Self::Archive => "the Internet Archive",
            Self::Spotify => "Spotify",
            Self::Bandcamp => "Bandcamp",
            Self::HearThis => "hearthis.at",
            Self::Mixcloud => "Mixcloud",
            Self::Deezer => "Deezer",
            Self::AppleMusic => "Apple Music",
            Self::Tidal => "TIDAL",
            Self::Beatport => "Beatport",
            Self::Vk => "VK Music",
            Self::Instagram => "Instagram",
            Self::AmazonMusic => "Amazon Music",
            Self::Audiomack => "Audiomack",
            Self::Panik => "Panik Records",
        }
    }

    /// The name on its own, as a list shows it: "Unknown service" while it is hidden, its songs kept.
    pub fn label(self) -> &'static str {
        if crate::services::shown(self) { self.own_label() } else { crate::services::UNKNOWN }
    }

    /// The name on its own, hidden or not.
    pub fn own_label(self) -> &'static str {
        match self {
            Self::Archive => "Internet Archive",
            _ => self.title(),
        }
    }

    /// The first list of the service's account; none where the tab starts with a search.
    const fn first(self) -> &'static str {
        match self {
            Self::Spotify => crate::spotify::LIKED,
            _ => "",
        }
    }

    /// The service's sign-in page, where it has one inside the app.
    fn form(self) -> Option<crate::signin::Form> {
        let ((url, host, cookie), wide) = match self {
            Self::YouTube => (ytmusic::SIGN_IN, false),
            Self::SoundCloud => (sugar_net::soundcloud::SIGN_IN, true),
            Self::Deezer => (sugar_net::deezer::SIGN_IN, true),
            Self::AppleMusic => (sugar_net::apple::SIGN_IN, true),
            Self::Beatport => (sugar_net::beatport::SIGN_IN, true),
            Self::Vk => (sugar_net::vk::SIGN_IN, false),
            Self::Instagram => {
                let (_, host, cookie) = sugar_net::instagram::SIGN_IN;
                ((sugar_net::instagram::sign_in_page(), host, cookie), false)
            }
            Self::AmazonMusic => (sugar_net::amazon::SIGN_IN, false),
            Self::Audiomack => (sugar_net::audiomack::SIGN_IN, false),
            Self::Mixcloud => (sugar_net::mixcloud::SIGN_IN, true),
            _ => return None,
        };
        Some(crate::signin::Form { url, host, cookie, wide })
    }

    /// The tab's underline.
    pub const fn colour(self) -> u32 {
        match self {
            Self::YouTube => 0xff0033,
            Self::SoundCloud => 0xff5500,
            Self::Audius => 0xcc0fe0,
            Self::Archive => 0x9a9a9e,
            Self::Spotify => 0x1db954,
            Self::Bandcamp => 0x1da0c3,
            Self::HearThis => 0xd81900,
            Self::Mixcloud => 0x5000ff,
            Self::Deezer => 0xa238ff,
            Self::AppleMusic => 0xfa243c,
            Self::Tidal => 0x33ffee,
            Self::Beatport => 0x01ff95,
            Self::Vk => 0x0077ff,
            Self::Instagram => 0xe1306c,
            Self::AmazonMusic => 0x25d1da,
            Self::Audiomack => 0xffa200,
            Self::Panik => 0xe30613,
            Self::Mod(_) => 0x8a8f98,
        }
    }
}

/// A search of one service for words, from where an earlier page left off.
pub type Search = Arc<dyn Fn(Service, &str, Option<&str>) -> Result<Page> + Send + Sync>;

/// A fetch of one service's track into a folder, on whichever thread asks.
pub type Fetch = Arc<dyn Fn(Service, &Hit, &std::path::Path, sugar_net::Progress<'_>) -> Result<PathBuf> + Send + Sync>;

/// One page of hits and where the next starts.
#[derive(Debug, Default)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub more: Option<String>,
}

/// Every service's client, shared by the worker threads.
#[derive(Debug)]
struct Clients {
    youtube: YouTube,
    soundcloud: SoundCloud,
    audius: Audius,
    archive: Archive,
    bandcamp: Bandcamp,
    hearthis: HearThis,
    mixcloud: Mixcloud,
    mixcloud_file: PathBuf,
    /// Where the Spotify account is kept.
    spotify: PathBuf,
    /// The YouTube Music account, and the file SoundCloud's token and name are kept in.
    ytmusic: ytmusic::Account,
    soundcloud_file: PathBuf,
    /// The Deezer account, and the file its cookie and name are kept in.
    deezer: sugar_net::deezer::Account,
    deezer_file: PathBuf,
    /// The Apple Music account, and the file its cookie is kept in.
    apple: sugar_net::apple::Account,
    apple_file: PathBuf,
    /// The TIDAL and Beatport accounts, and the files they are kept in.
    tidal: sugar_net::tidal::Account,
    tidal_file: PathBuf,
    beatport: sugar_net::beatport::Account,
    beatport_file: PathBuf,
    /// The VK, Instagram and Amazon Music accounts, and the files they are kept in.
    vk: sugar_net::vk::Account,
    vk_file: PathBuf,
    instagram: sugar_net::instagram::Account,
    instagram_file: PathBuf,
    amazon: sugar_net::amazon::Account,
    amazon_file: PathBuf,
    audiomack: sugar_net::audiomack::Audiomack,
    audiomack_file: PathBuf,
    panik: sugar_net::panik::Panik,
    /// Where a sign-in page leaves its answer.
    answer: PathBuf,
    /// The video shown for each YouTube video asked about, itself or the one found; none where there is none.
    videos: std::sync::Mutex<std::collections::HashMap<String, Option<String>>>,
    /// Whether each video looked at moves, by its frames: each is looked at once a session.
    moving: std::sync::Mutex<std::collections::HashMap<String, bool>>,
    /// The onsets of each found video's sound: a song asked for again fetches no sound to match it.
    onsets: std::sync::Mutex<std::collections::HashMap<String, Vec<f32>>>,
    /// Music videos are shown: those of the songs lined up are looked for ahead.
    videos_on: std::sync::atomic::AtomicBool,
}

/// A page of a service mod's search; its next page goes by number.
fn mod_search(n: u8, q: &str, more: Option<&str>) -> Result<Page> {
    let m = crate::mods::service::at(n).ok_or_else(crate::services::refusal)?;
    let page = more.and_then(|p| p.parse().ok()).unwrap_or(0u32);
    let hits = m.search(q, page).map_err(sugar_net::Error::Refused)?;
    let more = (hits.len() >= m.page_size()).then(|| (page + 1).to_string());
    Ok(Page { hits, more })
}

/// The rows of `first`, then those of `second` that are not among them.
fn merged(mut first: Vec<Hit>, second: Vec<Hit>) -> Vec<Hit> {
    for hit in second {
        if !first.iter().any(|h| h.id == hit.id) {
            first.push(hit);
        }
    }
    first
}

impl Clients {
    /// The first page of a search; words in another script are asked in Latin letters too, at once, as many
    /// catalogues know a name only so, and the second's rows not already found follow the first's.
    fn search_both(&self, sv: Service, q: &str, listed: bool) -> Result<Page> {
        let latin = sugar_net::latin::latin(q);
        if listed || !sugar_net::latin::non_latin(q) || latin.trim().is_empty() {
            return self.search(sv, q, None, listed);
        }
        crate::log::note(&format!("search: asked again as \"{latin}\""));
        let (native, spelled) = std::thread::scope(|scope| {
            let spelled = scope.spawn(|| self.search(sv, &latin, None, false));
            (self.search(sv, q, None, false), spelled.join().unwrap_or(Err(sugar_net::Error::Unreachable)))
        });
        match (native, spelled) {
            (Ok(mut page), Ok(more)) => {
                page.hits = merged(page.hits, more.hits);
                Ok(page)
            }
            (Ok(page), Err(_)) => Ok(page),
            (Err(_), Ok(page)) => Ok(Page { hits: page.hits, more: None }),
            (Err(e), Err(_)) => Err(e),
        }
    }

    /// A page of a search, or of the account's list `q` when `listed`.
    /// An account's plays, likes and top songs; liked lists come with no times of their own.
    fn history(&self, sv: Service) -> Option<Vec<sugar_net::Played>> {
        let liked = |hits: Vec<Hit>| {
            hits.into_iter().map(|h| sugar_net::Played {
                artist: h.artist,
                title: h.title,
                isrc: String::new(),
                seconds: h.seconds,
                at: 0,
                how: sugar_net::Heard::Liked,
            })
        };
        let page = |list: &str| self.search(sv, list, None, true).ok().map(|p| p.hits).unwrap_or_default();
        let got = match sv {
            Service::YouTube => {
                let mut out = self.ytmusic.history().unwrap_or_default();
                out.extend(liked(page(ytmusic::LIKED)));
                out
            }
            Service::Spotify => crate::spotify::history(&self.spotify),
            Service::Tidal => self.tidal.history().ok()?,
            Service::Deezer => self.deezer.history().ok()?,
            Service::SoundCloud | Service::Instagram => liked(page("liked")).collect(),
            _ => return None,
        };
        Some(got)
    }

    fn search(&self, sv: Service, q: &str, more: Option<&str>, listed: bool) -> Result<Page> {
        if !crate::services::shown(sv) {
            return Err(crate::services::refusal());
        }
        match sv {
            Service::Mod(n) => mod_search(n, q, more),
            Service::YouTube if listed => self.ytmusic.list(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::SoundCloud if listed => match self.soundcloud.likes(more) {
                Ok(p) => Ok(Page { hits: p.hits, more: p.more }),
                // Asking whose account it is tells a token that ran out from a bad day at SoundCloud.
                Err(sugar_net::Error::Status(401 | 403)) => {
                    Err(self.soundcloud.me().err().unwrap_or(sugar_net::Error::Status(401)))
                }
                Err(e) => Err(e),
            },
            Service::Tidal if listed => self.tidal.list(q, more).map(|(hits, more)| Page { hits, more }),
            // Signed in and asked by name: TIDAL's own search, whose rows can play its own sound.
            Service::Tidal if self.tidal.signed_in() => {
                self.tidal.search(q, more).map(|(hits, more)| Page { hits, more })
            }
            Service::Beatport if listed => self.beatport.list(q, more).map(|(hits, more)| Page { hits, more }),
            Service::Vk if listed => self.vk.list(q, more).map(|(hits, more)| Page { hits, more }),
            Service::Audiomack if listed => self.audiomack.list(q, more).map(|(hits, more)| Page { hits, more }),
            Service::Instagram if listed => self.instagram.list(q, more).map(|(hits, more)| Page { hits, more }),
            Service::Vk if self.vk.signed_in() => self.vk.search(q, more).map(|(hits, more)| Page { hits, more }),
            Service::Instagram => self.instagram.search(q, more).map(|(hits, more)| Page { hits, more }),
            Service::AmazonMusic if self.amazon.signed_in() && more.is_none() && !listed => {
                self.amazon.search(q).map(|hits| Page { hits, more: None })
            }
            Service::Audiomack => self.audiomack.search(q, more).map(|(hits, more)| Page { hits, more }),
            Service::Panik => panik_search(&self.panik, q, more),
            // Unsigned, VK shows what it shows anyone of what was asked for, then the catalogue's.
            Service::Vk => {
                let mut page = catalog::search(Which::Deezer, q, more).map(|p| Page { hits: p.hits, more: p.more })?;
                if more.is_none() {
                    let asked: Vec<String> = q.to_lowercase().split_whitespace().map(str::to_owned).collect();
                    let named = |h: &Hit| {
                        let name = format!("{} {}", h.artist, h.title).to_lowercase();
                        asked.iter().all(|w| name.contains(w.as_str()))
                    };
                    let mut own: Vec<Hit> = self.vk.chart().unwrap_or_default().into_iter().filter(named).collect();
                    own.append(&mut page.hits);
                    page.hits = own;
                }
                Ok(page)
            }
            Service::AmazonMusic => {
                catalog::search(Which::Deezer, q, more).map(|p| Page { hits: p.hits, more: p.more })
            }
            // Signed out, searched by name in Deezer's catalogue: the tracks are the same, and the sound is the match anyway.
            Service::Tidal | Service::Beatport => {
                catalog::search(Which::Deezer, q, more).map(|p| Page { hits: p.hits, more: p.more })
            }
            Service::AppleMusic if listed => self.apple.list(q, more).map(|(hits, more)| Page { hits, more }),
            Service::Deezer if listed => self.deezer.list(q, more).map(|(hits, more)| Page { hits, more }),
            Service::YouTube => self.youtube.search(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::SoundCloud => self.soundcloud.search(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::Audius => self.audius.search(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::Archive => self.archive.search(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::Bandcamp => self.bandcamp.search(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::HearThis => self.hearthis.search(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            // The account's liked songs are its favourites, its playlists the makers it follows.
            Service::Mixcloud if listed => {
                let list = match q {
                    crate::spotify::LIKED => sugar_net::mixcloud::FAVOURITES,
                    crate::spotify::LISTS => sugar_net::mixcloud::FOLLOWS,
                    l => l,
                };
                self.mixcloud.list(list, more).map(|p| Page { hits: p.hits, more: p.more })
            }
            Service::Mixcloud => self.mixcloud.search(q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::Deezer => catalog::search(Which::Deezer, q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::AppleMusic => catalog::search(Which::Apple, q, more).map(|p| Page { hits: p.hits, more: p.more }),
            Service::Spotify if listed => crate::spotify::list(&self.spotify, q, more),
            // Bare words, as the all-services search sends them, are a search of Spotify's own.
            Service::Spotify => crate::spotify::list(&self.spotify, &crate::spotify::search(q), more),
        }
    }

    fn fetch(
        self: &Arc<Self>,
        sv: Service,
        hit: &Hit,
        dir: &std::path::Path,
        progress: sugar_net::Progress<'_>,
    ) -> Result<PathBuf> {
        if !crate::services::shown(sv) {
            return Err(crate::services::refusal());
        }
        // A track no source of its own had was found elsewhere before: that find is taken again, not looked for.
        let found = elsewhere_note(sv, hit, dir);
        if let Some(file) = std::fs::read_to_string(&found).ok().map(PathBuf::from) {
            // A saved TIDAL file in Dolby sound, from before stereo was asked for, is not taken again.
            if file.exists()
                && right(&file, hit)
                && crate::wrong_tidal::wrong(&file, &hit.title, &hit.artist).is_none()
                && !sugar_net::tidal::dolby(&file)
            {
                return Ok(file);
            }
            let _ = std::fs::remove_file(&found);
        }
        // A song kept on the phone plays at once; TIDAL's lossless is fetched behind it, for the next play.
        if sv == Service::YouTube
            && self.tidal_plays(sv)
            && let Some(file) = kept(dir, &hit.id)
            && right(&file, hit)
        {
            crate::log::note(&format!("{}: playing the kept file; TIDAL's lossless is fetched behind it", hit.id));
            let (me, hit, dir) = (self.clone(), hit.clone(), dir.to_path_buf());
            std::thread::spawn(move || {
                sugar_net::youtube::ahead(|| {
                    if let Some(file) = me.tidal_sound(sv, &hit, &dir, &|_, _| true) {
                        let _ = std::fs::write(&found, file.to_string_lossy().as_bytes());
                    }
                });
            });
            return Ok(file);
        }
        if let Some(file) = self.tidal_sound(sv, hit, dir, progress) {
            let _ = std::fs::write(&found, file.to_string_lossy().as_bytes());
            return Ok(file);
        }
        let why = match self.fetch_from(sv, hit, dir, progress) {
            Ok(file) if right(&file, hit) => return Ok(file),
            Ok(file) => {
                crate::log::note(&format!(
                    "{} {}: the sound runs another length; asking every other source",
                    sv.name(),
                    hit.id
                ));
                forget(&file, sv, hit, dir);
                sugar_net::Error::Parse("another song")
            }
            Err(sugar_net::Error::Stopped) => return Err(sugar_net::Error::Stopped),
            // The pacing let a song got ahead go: not now, and no other source is asked for it.
            Err(why) if sugar_net::youtube::let_go(&why) => return Err(why),
            Err(why) => {
                crate::log::note(&format!("{} {}: {why}; asking every other source", sv.name(), hit.id));
                why
            }
        };
        let file = self.elsewhere(sv, hit, dir, progress).ok_or(why)?;
        let _ = std::fs::write(&found, file.to_string_lossy().as_bytes());
        Ok(file)
    }

    /// The same track from any other source that keeps its own sound. Every source is asked at once by artist
    /// and title and every find goes through the one judge, `pick::judge`; the surest right finds are
    /// downloaded in turn, nearer source first on a tie, until one whose file runs as long is had.
    fn elsewhere(
        self: &Arc<Self>,
        tried: Service,
        hit: &Hit,
        dir: &std::path::Path,
        progress: sugar_net::Progress<'_>,
    ) -> Option<PathBuf> {
        // A reupload names the song's own artist in its title, not the uploader: the song is looked for as that.
        let hit = &crate::pick::as_named(hit);
        let words = format!("{} {}", hit.artist, crate::pick::core_by(&hit.artist, &hit.title));
        let words = words.trim();
        let began = std::time::Instant::now();
        let (tx, rx) = channel();
        let asked: Vec<Service> = OWN.into_iter().filter(|&sv| sv != tried && crate::services::shown(sv)).collect();
        for &sv in &asked {
            let (me, tx, words, want) = (self.clone(), tx.clone(), words.to_owned(), hit.clone());
            std::thread::spawn(move || {
                let at = std::time::Instant::now();
                let found = me.search(sv, &words, None, false).map(|p| p.hits);
                let found = again_in_latin(found, &words, &want, |w| me.search(sv, w, None, false).map(|p| p.hits));
                let _ = tx.send((sv, found, at.elapsed().as_millis()));
            });
        }
        drop(tx);
        // Every source is heard out while none has a right find; once one has, the rest get a short while more,
        // so the surest find wins rather than the first.
        let mut said: Vec<String> = Vec::new();
        let mut right_finds: Vec<(i32, usize, Service, Hit)> = Vec::new();
        let mut heard: Vec<Service> = Vec::new();
        let mut found_at: Option<std::time::Instant> = None;
        while heard.len() < asked.len() {
            let wait = found_at.map_or(ELSEWHERE_ALL, |at| ELSEWHERE_MORE.saturating_sub(at.elapsed()));
            let Ok((sv, found, ms)) = rx.recv_timeout(wait) else { break };
            heard.push(sv);
            let rank = OWN.iter().position(|&o| o == sv).unwrap_or(OWN.len());
            said.push(match found {
                Err(why) => {
                    signed_out_note(sv, &why);
                    format!("{} refused ({why}) {ms} ms", sv.name())
                }
                Ok(hits) => {
                    let mut refused = None;
                    let before = right_finds.len();
                    for h in hits {
                        match crate::pick::judge(&h, hit) {
                            Ok(sure) => right_finds.push((sure, rank, sv, h)),
                            Err(why) => {
                                refused.get_or_insert(why);
                            }
                        }
                    }
                    let fit = right_finds.len() - before;
                    if fit > 0 && found_at.is_none() {
                        found_at = Some(std::time::Instant::now());
                    }
                    match (fit, refused) {
                        (0, None) => format!("{} nothing {ms} ms", sv.name()),
                        (0, Some(why)) => format!("{} none right, first refused as {why} {ms} ms", sv.name()),
                        (n, _) => format!("{} {n} right {ms} ms", sv.name()),
                    }
                }
            });
        }
        let gone: Vec<&str> = asked.iter().filter(|sv| !heard.contains(sv)).map(|sv| sv.name()).collect();
        crate::log::note(&format!(
            "other sources for \"{words}\" in {} ms: {}{}",
            began.elapsed().as_millis(),
            said.join("; "),
            if gone.is_empty() { String::new() } else { format!("; not waited for: {}", gone.join(", ")) }
        ));
        right_finds.sort_by_key(|(sure, rank, _, _)| (std::cmp::Reverse(*sure), *rank));
        for (_, _, sv, found) in right_finds.iter().take(ELSEWHERE_TRIES) {
            let at = std::time::Instant::now();
            match self.fetch_from(*sv, found, dir, progress) {
                Ok(file) if right_file(&file, found, hit) => {
                    let ms = at.elapsed().as_millis();
                    self.instagram_missed();
                    crate::log::note(&format!(
                        "got \"{words}\" from {} instead as \"{}\" by {}, its file in {ms} ms",
                        sv.name(),
                        found.title,
                        found.artist
                    ));
                    return Some(file);
                }
                Ok(file) => {
                    crate::log::note(&format!("{} {}: its file runs another length, not taken", sv.name(), found.id));
                    forget(&file, *sv, found, dir);
                }
                Err(sugar_net::Error::Stopped) => return None,
                Err(e) => crate::log::note(&format!("{} {}: {e}", sv.name(), found.id)),
            }
        }
        self.instagram_missed();
        crate::log::note(&format!("no other source has \"{words}\" for sure: none is played in its place"));
        None
    }

    /// Marks that a song went without its own source while Instagram, which may have had it, was signed out.
    fn instagram_missed(&self) {
        if !self.instagram.signed_in() {
            let mut ask = INSTAGRAM_ASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if *ask == Ask::Never {
                *ask = Ask::Wanted;
            }
        }
    }

    /// YouTube Music's songs by some words, as a catalogue's track is matched with.
    fn songs(self: &Arc<Self>) -> crate::spotify::Songs {
        let me = self.clone();
        Arc::new(move |words: &str| me.ytmusic.songs(words))
    }

    fn fetch_from(
        self: &Arc<Self>,
        sv: Service,
        hit: &Hit,
        dir: &std::path::Path,
        progress: sugar_net::Progress<'_>,
    ) -> Result<PathBuf> {
        if !crate::services::shown(sv) {
            return Err(crate::services::refusal());
        }
        let id = hit.id.as_str();
        self.youtube.sign(&self.ytmusic.cookies());
        match sv {
            Service::Mod(n) => {
                let m = crate::mods::service::at(n).ok_or_else(crate::services::refusal)?;
                m.fetch(id, dir, &|| progress(0, 0)).map_err(sugar_net::Error::Refused)
            }
            Service::Spotify => crate::spotify::fetch(&self.spotify, &self.youtube, hit, dir, progress),
            Service::YouTube => self.youtube.fetch(id, dir, progress),
            Service::SoundCloud => self.soundcloud.fetch(id, dir, progress),
            Service::Audius => self.audius.fetch(id, dir, progress),
            Service::Archive => self.archive.fetch(id, dir, progress),
            Service::Bandcamp => self.bandcamp.fetch(id, dir, progress),
            Service::HearThis => self.hearthis.fetch(id, dir, progress),
            Service::Mixcloud => self.mixcloud.fetch(id, dir, progress),
            Service::Panik => self.panik.fetch(id, dir, progress),
            // Their own sound where they give it, else the track's match.
            Service::Vk | Service::Instagram | Service::AmazonMusic | Service::Audiomack => {
                let own = match sv {
                    Service::Vk if sugar_net::vk::own_id(id) => self
                        .vk
                        .fetch(id, dir, progress)
                        .inspect_err(|e| {
                            crate::log::note(&format!("VK {id}: its own sound not had ({e}); its match instead"))
                        })
                        .ok(),
                    Service::Instagram => self
                        .instagram
                        .fetch(id, dir, progress)
                        .inspect_err(|e| {
                            signed_out_note(sv, e);
                            crate::log::note(&format!(
                                "INSTAGRAM {id}: its own sound not had ({e}); its match instead"
                            ));
                        })
                        .ok(),
                    Service::Audiomack => self
                        .audiomack
                        .fetch(id, dir, progress)
                        .inspect_err(|e| {
                            crate::log::note(&format!("AUDIOMACK {id}: its own sound not had ({e}); its match instead"))
                        })
                        .ok(),
                    _ => None,
                };
                match own {
                    Some(file) => Ok(file),
                    None => crate::spotify::matched(&self.youtube, hit, dir, sv.name(), &self.songs(), progress),
                }
            }
            // Signed in, TIDAL's own sound: the whole track its subscription streams, kept on disk;
            // a track it would not stream to the account is the match, as signed out.
            Service::Tidal if self.tidal.signed_in() => match self.tidal_file(id, hit, dir, progress) {
                Ok(file) => Ok(file),
                Err(_) => crate::spotify::matched(&self.youtube, hit, dir, sv.name(), &self.songs(), progress),
            },
            // These name the track; the sound is its match on YouTube.
            Service::Deezer | Service::AppleMusic | Service::Tidal | Service::Beatport => {
                crate::spotify::matched(&self.youtube, hit, dir, sv.name(), &self.songs(), progress)
            }
        }
    }
}

impl Clients {
    /// Whether a song of `sv`'s is played from TIDAL, signed in there, before any other source is asked.
    fn tidal_plays(&self, sv: Service) -> bool {
        let songs = matches!(
            sv,
            Service::YouTube
                | Service::Spotify
                | Service::Deezer
                | Service::AppleMusic
                | Service::Beatport
                | Service::AmazonMusic
                | Service::Audiomack
                | Service::Instagram
                | Service::Vk
        );
        songs && self.tidal.signed_in() && crate::services::shown(Service::Tidal)
    }

    /// A song of the line fetched whole from TIDAL before its turn, so its tap sounds at once: no YouTube match or
    /// link is spent on a song TIDAL plays.
    fn tidal_ahead(&self, sv: Service, hit: &Hit, dir: &std::path::Path) {
        let found = elsewhere_note(sv, hit, dir);
        if std::fs::read_to_string(&found).is_ok_and(|f| std::path::Path::new(&f).is_file()) {
            return;
        }
        let began = std::time::Instant::now();
        match self.tidal_sound(sv, hit, dir, &|_, _| gets_ahead()) {
            Some(file) => {
                let _ = std::fs::write(&found, file.to_string_lossy().as_bytes());
                crate::log::note(&format!(
                    "{} {}: ready before a tap, from TIDAL whole in {} ms",
                    kind_name(sv, &hit.id),
                    hit.id,
                    began.elapsed().as_millis()
                ));
            }
            None => crate::log::note(&format!("{} {}: not got ahead from TIDAL", kind_name(sv, &hit.id), hit.id)),
        }
    }

    /// The song from TIDAL, lossless where it streams so, when an account is signed in there: asked before any
    /// other source's sound, as its whole file beats every stream. None, with why logged, when TIDAL has no
    /// recording that runs as long.
    fn tidal_sound(
        &self,
        sv: Service,
        hit: &Hit,
        dir: &std::path::Path,
        progress: sugar_net::Progress<'_>,
    ) -> Option<PathBuf> {
        if !self.tidal_plays(sv) || hit.title.is_empty() {
            return None;
        }
        let began = std::time::Instant::now();
        // A song TIDAL's radio lined up is its own track: fetched by its ID, not looked for again.
        if tidal_own(sv, &hit.id) && !crate::wrong_tidal::blocked(dir, &hit.id) {
            streamed_as(sv, &hit.id, &format!("tidal{}", hit.id));
            match self.tidal_file(&hit.id, hit, dir, progress) {
                Ok(file) => return Some(file),
                Err(sugar_net::Error::Stopped) => {
                    crate::log::note(&format!("TIDAL {}: its fetch was called off, a newer pick or a stop", hit.id));
                    return None;
                }
                Err(e) => crate::log::note(&format!("TIDAL {}: its own track would not come ({e})", hit.id)),
            }
        }
        let named = crate::pick::as_named(hit);
        let words = format!("{} {}", named.artist, crate::pick::core_by(&named.artist, &named.title));
        // The recording's code, from Deezer's catalogue, asked beside TIDAL's search by name: the very recording
        // goes before the closest by name.
        // Whichever answers first with a recording that runs as long wins; the other is left to end on its own.
        let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<(Hit, String), String>>();
        {
            let (tx, tidal, hit, named, sv) = (tx.clone(), self.tidal.clone(), hit.clone(), named.clone(), sv);
            std::thread::spawn(move || {
                // A row that names its recording needs no ask; Apple Music names it in one, not by a match on Deezer.
                let deezer = (sv == Service::Deezer).then_some(hit.id.as_str());
                let apple = || (sv == Service::AppleMusic).then(|| sugar_net::apple::isrc(&hit.id)).flatten();
                let isrc = hit
                    .isrc
                    .clone()
                    .or_else(apple)
                    .or_else(|| sugar_net::catalog::isrc(deezer, &named.artist, &named.title, hit.seconds));
                let Some(code) = isrc else {
                    let _ = tx.send(Err("no ISRC".to_owned()));
                    return;
                };
                crate::video::canvas::code(&hit.artist, &hit.title, &code);
                let found = tidal.by_isrc(&code).inspect_err(|e| crate::log::note(&format!("TIDAL isrc {code}: {e}")));
                let near = |t: &&Hit| hit.seconds == 0 || t.seconds.abs_diff(hit.seconds) <= 3;
                let got = found.ok().and_then(|f| f.into_iter().find(|t| near(&t)));
                let _ =
                    tx.send(got.map(|t| (t, format!("by its ISRC {code}"))).ok_or_else(|| "no ISRC match".to_owned()));
            });
        }
        {
            let (tidal, named) = (self.tidal.clone(), named.clone());
            std::thread::spawn(move || {
                let got = match tidal.search(words.trim(), None) {
                    Err(e) => Err(e.to_string()),
                    Ok((hits, _)) => crate::pick::named_twin(&hits, &named)
                        .map(|t| (t.clone(), "by its name".to_owned()))
                        .ok_or_else(|| "no recording there that runs as long".to_owned()),
                };
                let _ = tx.send(got);
            });
        }
        let mut whys = Vec::new();
        let chosen = loop {
            match rx.recv() {
                // The name answered first: the very recording, by its code, is waited for a moment longer, as it
                // most often follows within a few hundred ms (Apple Music's and Deezer's songs went by name).
                Ok(Ok(found)) if found.1 == "by its name" => {
                    let grace = std::time::Instant::now() + std::time::Duration::from_millis(400);
                    let coded = loop {
                        match rx.recv_timeout(grace.saturating_duration_since(std::time::Instant::now())) {
                            Ok(Ok(by_code)) => break Some(by_code),
                            Ok(Err(why)) => whys.push(why),
                            Err(_) => break None,
                        }
                    };
                    break Ok(coded.unwrap_or(found));
                }
                Ok(Ok(found)) => break Ok(found),
                Ok(Err(why)) => whys.push(why),
                Err(_) => break Err(whys.join("; ")),
            }
        };
        let why = match chosen {
            Err(why) => why,
            Ok((t, _)) if crate::wrong_tidal::blocked(dir, &t.id) => {
                format!("TIDAL {} was found by its own tags to be another song before", t.id)
            }
            Ok((t, how)) => {
                // Named for the deck's wait: it plays TIDAL's file from its front while the rest comes.
                streamed_as(sv, &hit.id, &format!("tidal{}", t.id));
                match self.tidal_file(&t.id, &t, dir, progress) {
                    Ok(file) if right(&file, hit) => {
                        if sv == Service::YouTube {
                            sugar_net::youtube::lossless_from_elsewhere(&hit.id);
                        }
                        crate::log::note(&format!(
                            "{} {}: got from TIDAL {} {how} as {} in {} ms",
                            sv.name(),
                            hit.id,
                            t.id,
                            file.extension().and_then(|e| e.to_str()).unwrap_or("its file"),
                            began.elapsed().as_millis()
                        ));
                        return Some(file);
                    }
                    Ok(file) => {
                        let _ = std::fs::remove_file(file);
                        format!("its sound found {how} runs another length")
                    }
                    Err(e) => e.to_string(),
                }
            }
        };
        crate::log::note(&format!(
            "{} {}: not from TIDAL after {} ms ({why}), from {} instead",
            sv.name(),
            hit.id,
            began.elapsed().as_millis(),
            sv.name()
        ));
        None
    }

    /// TIDAL's own file for its track `id`, kept on disk; fetched fresh, it is given what TIDAL says of the track
    /// that its tags leave out (tempo, key, album, recording code, ReplayGain, credits), and the log says which.
    fn tidal_file(
        &self,
        id: &str,
        hit: &Hit,
        dir: &std::path::Path,
        progress: sugar_net::Progress<'_>,
    ) -> sugar_net::Result<PathBuf> {
        let kept = ["flac", "m4a"].iter().any(|ext| dir.join(format!("tidal{id}.{ext}")).is_file());
        let file = self.tidal.fetch(id, dir, progress)?;
        if kept {
            // The code written into the file when it came finds the song's Spotify canvas and lyrics by ISRC.
            if let Some(code) = djsugar_engine::tags::isrc(&file) {
                crate::video::canvas::code(&hit.artist, &hit.title, &code);
            }
            return Ok(file);
        }
        // Two asks of one track share its download: only the first writes what TIDAL says into it.
        let Some(_tagging) = Tagging::claim(id) else { return Ok(file) };
        match self.tidal.about(id) {
            Ok(a) => {
                crate::log::note(&format!("TIDAL {id}: {a}"));
                // The recording's code finds its Spotify canvas when it plays, whatever its name there.
                if !a.isrc.is_empty() {
                    crate::video::canvas::code(&hit.artist, &hit.title, &a.isrc);
                }
                let credits: Vec<String> = a.credits.iter().map(|(role, who)| format!("{role}: {who}")).collect();
                let given = djsugar_engine::tags::Given {
                    fields: djsugar_engine::tags::TagFields {
                        title: hit.title.clone(),
                        artist: hit.artist.clone(),
                        album: a.album,
                        bpm: a.bpm,
                        key: a.key,
                        comment: credits.join("; "),
                        ..Default::default()
                    },
                    isrc: a.isrc,
                    gain: a.gain,
                    peak: a.peak,
                };
                // Written into a copy put in its place: a deck playing the file as it came reads on, unshifted.
                let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let copy = dir.join(format!("tagging-{name}"));
                let filled = std::fs::copy(&file, &copy)
                    .map_err(|e| e.to_string())
                    .and_then(|_| djsugar_engine::tags::fill(&copy, &given))
                    .and_then(|()| std::fs::rename(&copy, &file).map_err(|e| e.to_string()));
                if let Err(e) = filled {
                    let _ = std::fs::remove_file(&copy);
                    crate::log::note(&format!("TIDAL {id}: what TIDAL said was not written into its file ({e})"));
                }
            }
            Err(e) => crate::log::note(&format!("TIDAL {id}: said nothing more of the track ({e})")),
        }
        Ok(file)
    }

    /// Takes the cookies a sign-in page left; the account's name, or nothing when they are no sign-in.
    fn signed(&self, sv: Service, cookies: &str) -> Option<String> {
        if sv == Service::YouTube {
            return self.ytmusic.sign_in(cookies).then(|| self.ytmusic.whose().unwrap_or_default());
        }
        if sv == Service::Beatport {
            let name = self.beatport.sign_in(cookies).ok()?;
            keep(&self.beatport_file, cookies);
            return Some(name);
        }
        if sv == Service::Vk {
            let name = self.vk.sign_in(cookies).inspect_err(|why| refused(sv, why)).ok()?;
            keep(&self.vk_file, cookies);
            return Some(name);
        }
        if sv == Service::Mixcloud {
            let name = self.mixcloud.sign_in(cookies).inspect_err(|why| refused(sv, why)).ok()?;
            // The username is kept beside the session, so a restart asks nothing.
            keep(&self.mixcloud_file, &format!("{cookies}; mixcloud_user={name}"));
            return Some(name);
        }
        if sv == Service::Audiomack {
            let name = self.audiomack.sign_in(cookies).inspect_err(|why| refused(sv, why)).ok()?;
            keep(&self.audiomack_file, cookies);
            return Some(name);
        }
        if sv == Service::Instagram {
            let name = self.instagram.sign_in(cookies).inspect_err(|why| refused(sv, why)).ok()?;
            keep(&self.instagram_file, cookies);
            return Some(name);
        }
        if sv == Service::AmazonMusic {
            self.amazon.sign_in(cookies).inspect_err(|why| refused(sv, why)).ok()?;
            keep(&self.amazon_file, cookies);
            return Some(String::new());
        }
        if sv == Service::AppleMusic {
            let token = cookies.split(';').find_map(|p| p.trim().strip_prefix("media-user-token="))?;
            self.apple.sign_in(token).ok()?;
            keep(&self.apple_file, token);
            return Some(String::new());
        }
        if sv == Service::Deezer {
            let arl = cookies.split(';').find_map(|p| p.trim().strip_prefix("arl="))?;
            let name = self.deezer.sign_in(arl).ok()?;
            keep(&self.deezer_file, &format!("{arl}\n{name}"));
            return Some(name);
        }
        let token = cookies.split(';').find_map(|p| p.trim().strip_prefix("oauth_token="))?;
        self.soundcloud.sign_in(token);
        let Ok((_, name)) = self.soundcloud.me() else {
            self.soundcloud.sign_out();
            return None;
        };
        keep(&self.soundcloud_file, &format!("{token}\n{name}"));
        Some(name)
    }
}

/// Notes why a service turned a sign-in down.
fn refused(sv: Service, why: &sugar_net::Error) {
    crate::log::note(&format!("{} turned the sign-in down: {why:?}", sv.title()));
}

/// Writes an account's file, for the user's eyes only.
fn keep(file: &std::path::Path, text: &str) {
    if std::fs::write(file, text).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
        }
    }
}

/// Why a list did not come, for the DJ: Spotify's own reasons are not for reading.
/// A deck's load that moves no byte for this long is asked of the other sources too, and the DJ is told.
const LOAD_STALL: std::time::Duration = std::time::Duration::from_secs(8);

/// Whether a load whose bytes last moved `still` ago is asked again on another path: once a load.
fn stalled(still: std::time::Duration, retried: bool) -> bool {
    !retried && still >= LOAD_STALL
}

/// A deck's fetch, `stop` calling it off: with no byte in for [`LOAD_STALL`] the other sources are asked too and
/// the first file of either is taken. A tap once waited 35 s on a fetch that said nothing more, and was let be.
#[allow(clippy::too_many_arguments)]
fn fetch_watched(
    c: &Arc<Clients>,
    sv: Service,
    wanted: &Hit,
    dir: &std::path::Path,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    tx: &Sender<Reply>,
    id: &str,
    began: std::time::Instant,
) -> Result<PathBuf> {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    let (got_tx, got) = channel();
    let won = Arc::new(AtomicBool::new(false));
    // When bytes last came, in ms since `began`.
    let moved = Arc::new(AtomicU64::new(0));
    let attempt = |again: bool| {
        let (c, wanted, dir, tx, id) = (c.clone(), wanted.clone(), dir.to_path_buf(), tx.clone(), id.to_owned());
        let (stop, won, moved, got_tx) = (stop.clone(), won.clone(), moved.clone(), got_tx.clone());
        // A try made under the video's name belongs to the song fetched here: dropped, it waits for the next.
        let song = sugar_net::growing::current();
        std::thread::spawn(move || {
            sugar_net::growing::joins(song);
            // The last share told and the bytes in.
            let last = std::sync::Mutex::new((0u8, 0u64));
            let progress = |done: u64, total: u64| {
                if stop.load(Relaxed) || won.load(Relaxed) {
                    return false;
                }
                let mut l = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if done > l.1 {
                    l.1 = done;
                    moved.store(began.elapsed().as_millis() as u64, Relaxed);
                }
                if let Some(pct) = (done * 100).checked_div(total) {
                    let pct = pct as u8;
                    if pct != l.0 {
                        l.0 = pct;
                        let _ = tx.send(Reply::Progress(id.clone(), f32::from(pct) / 100.0));
                    }
                }
                true
            };
            let r = if again {
                c.elsewhere(sv, &wanted, &dir, &progress)
                    .ok_or_else(|| sugar_net::Error::Refused("no other source has it".into()))
            } else {
                c.fetch(sv, &wanted, &dir, &progress)
            };
            let _ = got_tx.send((again, r));
        });
    };
    attempt(false);
    let (mut out, mut retried) = (1, false);
    loop {
        match got.recv_timeout(std::time::Duration::from_millis(250)) {
            Ok((again, Ok(file))) => {
                won.store(true, Relaxed);
                if again {
                    crate::log::note(&format!("{id}: taken from another source, the first path still had nothing"));
                }
                return Ok(file);
            }
            Ok((_, Err(e))) => {
                out -= 1;
                if out == 0 || matches!(e, sugar_net::Error::Stopped) {
                    won.store(true, Relaxed);
                    return settle(&got, out, Err(e));
                }
            }
            // Called off: the paths still asking are told to stop, and the song stays under way until they end,
            // so a new ask of it waits for them and takes what they brought rather than fetching it twice.
            Err(_) if stop.load(Relaxed) => {
                won.store(true, Relaxed);
                return settle(&got, out, Err(sugar_net::Error::Stopped));
            }
            Err(_) => {
                let still = began.elapsed().saturating_sub(std::time::Duration::from_millis(moved.load(Relaxed)));
                if stalled(still, retried) {
                    retried = true;
                    out += 1;
                    crate::log::note(&format!(
                        "{id}: nothing came in {} ms; the other sources are asked too",
                        still.as_millis()
                    ));
                    let why = format!("Still getting \"{}\": asking other sources too", wanted.title);
                    let _ = tx.send(Reply::Slow(id.to_owned(), why));
                    attempt(true);
                }
            }
        }
    }
}

/// How long a fetch waits on the paths of one called off, and a new ask of a song on the fetch under way of it.
const TURN_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Waits for the `out` paths of a fetch still asking to end, a while at most: the first file one brings is the
/// fetch's, else `r`.
fn settle(
    got: &std::sync::mpsc::Receiver<(bool, Result<PathBuf>)>,
    mut out: usize,
    r: Result<PathBuf>,
) -> Result<PathBuf> {
    let until = std::time::Instant::now() + TURN_WAIT;
    while out > 0 {
        let left = until.saturating_duration_since(std::time::Instant::now());
        match got.recv_timeout(left) {
            Ok((_, Ok(file))) => return Ok(file),
            Ok((_, Err(_))) => out -= 1,
            Err(_) => break,
        }
    }
    r
}

/// The songs a fetch waits on another fetch of, by ID.
static WAITING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Whether a fetch waits for the one under way of the song `id`.
fn waited_on(id: &str) -> bool {
    WAITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|w| w == id)
}

/// Waits while the song `id` is fetched already, `limit` at most: false when called off meanwhile.
fn wait_turn(
    dir: &std::path::Path,
    id: &str,
    stop: &std::sync::atomic::AtomicBool,
    limit: std::time::Duration,
) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    if !sugar_net::growing::under_way(dir, id) {
        return true;
    }
    crate::log::note(&format!("{id}: a fetch of it is under way already; this ask waits for it, none started beside"));
    WAITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(id.to_owned());
    let until = std::time::Instant::now() + limit;
    while sugar_net::growing::under_way(dir, id) && !stop.load(Relaxed) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut w = WAITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(n) = w.iter().position(|x| x == id) {
        w.remove(n);
    }
    !stop.load(Relaxed)
}

fn plain(sv: Service, e: &sugar_net::Error) -> String {
    crate::log::note(&format!("{} did not answer a search: {e:?}", sv.title()));
    if sv == Service::Spotify { "Spotify did not answer. Try again".into() } else { e.to_string() }
}

/// The hits with a picture to fetch and none yet: their IDs and links.
fn unpictured(hits: &[Hit], have: &std::collections::HashMap<String, Art>) -> Vec<(String, String)> {
    hits.iter()
        .filter(|h| !h.art.is_empty() && !have.contains_key(&h.id))
        .map(|h| (h.id.clone(), h.art.clone()))
        .collect()
}

/// Ranks one service's answer in with the others' on the thread that got it, giving every row so far.
/// One service's page of a search of every service merged into the rows so far and ranked, on its search thread.
fn merge_part(
    c: &Clients,
    m: &std::sync::Mutex<crate::every::Merged>,
    asked: &str,
    known: &Known,
    sv: Service,
    page: Page,
    era: u64,
) -> Reply {
    let tidal = c.tidal.tier_known().unwrap_or(sugar_net::tidal::Tier::Lossless);
    let mut m = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    m.add(sv, page.hits, tidal);
    m.more_from(sv, page.more);
    Reply::Ranked(Box::new(make_sense(&mut m, asked, known)), true, era)
}

fn merge_apart(
    m: &std::sync::Mutex<crate::every::Merged>,
    q: &str,
    sv: Service,
    hits: Vec<Hit>,
    tidal: sugar_net::tidal::Tier,
) -> Vec<(Hit, Service)> {
    let mut m = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    m.add(sv, hits, tidal);
    let artists = m.artists();
    let names: Vec<&str> = artists.iter().map(String::as_str).collect();
    let intent = crate::seek::intent(q, &names);
    m.rank(q, &intent, &|_| crate::seek::Heard::default());
    m.rows.iter().map(|r| (r.hit.clone(), r.from)).collect()
}

/// Fetches `want`'s pictures a few at a time, each sent as `reply` while `round` stays as it was.
fn pictures(
    want: Vec<(String, String)>,
    round: Arc<std::sync::atomic::AtomicU64>,
    tx: Sender<Reply>,
    reply: fn(String, Art, u64) -> Reply,
) {
    use std::sync::atomic::Ordering;
    let asked = round.load(Ordering::Acquire);
    let (want, next) = (Arc::new(want), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    for _ in 0..FETCHERS.min(want.len()) {
        let (want, next, now, tx) = (want.clone(), next.clone(), round.clone(), tx.clone());
        std::thread::spawn(move || {
            while let Some((id, url)) = want.get(next.fetch_add(1, Ordering::AcqRel)) {
                if now.load(Ordering::Acquire) != asked {
                    return;
                }
                let art = sugar_net::http::picture(url)
                    .ok()
                    .and_then(|bytes| djsugar_engine::cover::decode(&bytes, 4 * THUMB as u32))
                    .and_then(|c| Art::square(url, &c, THUMB));
                if let Some(art) = art
                    && tx.send(reply(id.clone(), art, asked)).is_err()
                {
                    return;
                }
            }
        });
    }
}

#[derive(Debug)]
pub enum Reply {
    /// A page, whether it follows the one shown, and the era it was asked in.
    Page(Page, bool, u64),
    /// A search of every service as merged and ranked on its thread after one more answer: whether that was a
    /// service's rows (else the songs related to the best match), and the era it was asked in.
    Ranked(Box<Ranked>, bool, u64),
    /// The search kept apart as ranked so far, each row with the service it plays from, and its round.
    Apart(Vec<(Hit, Service)>, u64),
    /// A picture for the search kept apart, by the hit's ID, and the round.
    ApartThumb(String, Art, u64),
    /// A sign-in ended: the account's name, or why not; then the count of sign-outs it was started in.
    Account(Service, std::result::Result<String, String>, u64),
    /// The lasting Google sign-in: the account's address, or why not.
    Stayed(std::result::Result<String, String>),
    /// The YouTube account's channels.
    Channels(Vec<Channel>, u64),
    Progress(String, f32),
    Ready(String, PathBuf, usize, Service),
    /// A hit's picture, for the search it was asked in.
    Thumb(String, Art, u64),
    Failed(Option<String>, String),
    /// A deck's load that is slow to come, named by its key, and what is done about it, for the DJ to see.
    Slow(String, String),
    /// What the service has that goes with the track asked about, named by its key.
    Suggested(String, Service, Vec<Hit>),
    /// Songs like one of the player's line, named by its key.
    Related(String, Vec<Hit>),
    /// What a sign-in under way asks of the listener, such as TIDAL's code.
    Said(Service, String),
    /// A mix's name, the songs of it found and where, and how many were not.
    MixSongs(String, Vec<(Service, Hit)>, usize),
}

/// A song of a mix as a source has it: TIDAL when signed in, then Deezer's catalogue, then YouTube. Each is
/// matched both ways round, as uploads often swap the artist and the title.
fn find_song(c: &Clients, t: &sugar_net::mixcloud::Track) -> Option<(Service, Hit)> {
    let words = format!("{} {}", t.artist, t.title);
    let fits = |h: &Hit| song_fits(h, &t.artist, &t.title) || song_fits(h, &t.title, &t.artist);
    if c.tidal.signed_in()
        && let Ok((found, _)) = c.tidal.search(words.trim(), None)
        && let Some(h) = found.into_iter().find(fits)
    {
        return Some((Service::Tidal, h));
    }
    if let Ok(p) = catalog::search(Which::Deezer, words.trim(), None)
        && let Some(h) = p.hits.into_iter().find(fits)
    {
        return Some((Service::Deezer, h));
    }
    let h = c.youtube.search(words.trim(), None).ok()?.hits.into_iter().find(fits)?;
    Some((Service::YouTube, h))
}

/// Whether a find is the song `title` by `artist`: by them, and holding most of the title's words.
fn song_fits(h: &Hit, artist: &str, title: &str) -> bool {
    let fold = |s: &str| -> Vec<String> {
        let core = s.split(['(', '[']).next().unwrap_or(s);
        core.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
    };
    let want = fold(title);
    let theirs = fold(&format!("{} {}", h.title, h.artist));
    let held = want.iter().filter(|w| theirs.contains(w)).count();
    let by = Hit { artist: artist.to_owned(), title: title.to_owned(), ..Default::default() };
    !want.is_empty() && held * 3 >= want.len() * 2 && crate::pick::made(h, &by)
}

/// Said before Instagram's sign-in first opens: it may ask for a phone and lock the account it sees.
const INSTAGRAM_SPARE: &str = "Use a spare Instagram account, not your own: Instagram may ask for a phone number or lock it. Tap Sign in again to go on";

/// A search of every service as merged and ranked so far, made on a search thread: the screen's thread only
/// takes it in. Merging and ranking every row as each service answered held the screen's thread 23-46 ms.
#[derive(Debug)]
pub struct Ranked {
    merged: crate::every::Merged,
    intent: crate::seek::Intent,
    card: Option<crate::every::Card>,
    meant: Option<String>,
    hits: Vec<Hit>,
}

/// Reads the words `asked` again as the rows so far tell them, ranks the rows, and finds the artist's card and
/// a name to offer, by what the app knows of the owner's listening. Run on a search thread.
fn make_sense(m: &mut crate::every::Merged, asked: &str, known: &Known) -> Ranked {
    use crate::seek::{Heard, Intent};
    let artists = m.artists();
    let names: Vec<&str> = artists.iter().chain(&known.names).map(String::as_str).collect();
    let intent = crate::seek::intent(asked, &names);
    {
        let (taste, trends) = (crate::flow::history::taste(), crate::flow::audience::trends());
        let heard = |h: &Hit| {
            let isrc = h.isrc.as_deref().unwrap_or("");
            let c = taste.credit(&h.artist, &h.title, isrc, h.seconds);
            let key = crate::flow::audience::norm(&h.artist, &h.title);
            let here = known.played.get(&key).copied().unwrap_or(0) as f32;
            Heard {
                liked: c.liked.min(1.0),
                played: (c.plays + here / 3.0).min(1.0),
                flow: f32::from(u8::from(known.picks.contains(&key))),
                artist: (taste.artist(&h.artist) / 5.0).min(1.0),
                local: trends.of(isrc, &h.artist, &h.title).map_or(0.0, |t| trends.local(t)),
            }
        };
        m.rank(asked, &intent, &heard);
    }
    let card = match &intent {
        Intent::Artist(a) => m.card(a),
        _ => None,
    };
    let best = m.rows.first().map_or(0.0, |r| r.why.fit);
    let titles: Vec<String> = m.rows.iter().take(10).map(|r| crate::every::title(&r.hit)).collect();
    let meant = crate::seek::meant(asked, names.into_iter().chain(titles.iter().map(String::as_str)), best);
    Ranked { merged: m.clone(), intent, card, meant, hits: m.hits() }
}

/// What the app knows of the owner's listening, for ranking the rows: the library's artists, plays by song,
/// and the songs Flow picked to come.
#[derive(Debug, Default)]
pub struct Known {
    pub names: Vec<String>,
    pub played: std::collections::HashMap<String, u32>,
    pub picks: std::collections::HashSet<String>,
}

/// A search of every service kept apart from the one shown on the search page, as the karaoke page asks.
#[derive(Debug, Default)]
pub struct Apart {
    pub asked: String,
    /// Merged and ranked on the search threads, so the screen's thread only takes the rows in.
    merged: Arc<std::sync::Mutex<crate::every::Merged>>,
    pub hits: Vec<Hit>,
    /// The service each of `hits` plays from.
    pub from: Vec<Service>,
    pub thumbs: std::collections::HashMap<String, Art>,
    pub searching: bool,
    waiting: usize,
    /// Counts its searches, so answers and pictures for an old one are dropped.
    round: Arc<std::sync::atomic::AtomicU64>,
}

#[derive(Debug)]
pub struct Hub {
    pub service: Service,
    /// The karaoke page's own search, leaving the search page's rows as they are.
    pub apart: Apart,
    /// Every service is searched at once, its rows merged; the services not yet answered.
    pub all: bool,
    pub merged: crate::every::Merged,
    /// The rows as merged on the search threads, of which `merged` is the last copy taken in.
    shared: Arc<std::sync::Mutex<crate::every::Merged>>,
    waiting: usize,
    /// The words every service was asked, what they ask for, the artist they name, and a near name to offer.
    asked: String,
    /// The era whose best match was asked for related songs.
    related_era: u64,
    pub intent: crate::seek::Intent,
    pub card: Option<crate::every::Card>,
    pub meant: Option<String>,
    /// The owner's listening as the app knows it, and the page shown before anything is typed.
    pub known: Arc<Known>,
    pub home: Vec<(crate::seek::Shelf, String)>,
    pub query: String,
    pub focus: bool,
    pub hits: Vec<Hit>,
    pub more: Option<String>,
    pub searching: bool,
    /// Services that came to another account by a sign-in while signed in, for their kept lists to go.
    pub switched: Vec<Service>,
    /// Signed in to Instagram on its page just now: the playing song's lyrics are to be asked for again.
    pub instagram_again: bool,
    pub status: String,
    /// Songs no source could find this session: the player passes over them rather than ask again.
    pub unfound: Vec<String>,
    /// Downloads under way: video, deck, done 0..1.
    /// What the service suggests for the track of the Related tab, the track it was asked for, and whether the
    /// answer is still awaited.
    pub suggested: Vec<Hit>,
    pub suggested_for: (String, Service),
    pub suggesting: bool,
    /// The player's asks for related songs, side by side; their answers by song, not yet taken; and whether
    /// asks and fetches go to the net, which tests turn off to answer themselves.
    pub asks: crate::related::Asks,
    pub related_got: Vec<(String, Vec<Hit>, u128)>,
    pub ask_net: bool,
    /// Tracks lined up whose sound was got ahead, by ID.
    prepared: std::collections::HashSet<String>,
    /// The rows in sight, for which are due to be got ready before a tap, and the queue getting them.
    sight: crate::ahead::Sight,
    ahead: Arc<std::sync::Mutex<crate::ahead::Queue<(Hit, Service)>>>,
    /// The songs of the player's line got ready in order, and the signal that it changed.
    line: Arc<(std::sync::Mutex<Line>, std::sync::Condvar)>,
    /// Tracks lined up whose kept file was fetched again at the best quality this session, by ID.
    bettered: std::collections::HashSet<String>,
    pub fetching: Vec<(String, usize, f32)>,
    /// The service each download is from, by its id.
    origins: Vec<(String, Service)>,
    /// A mix's songs waiting to come down, and the playlists made of mixes, by name and keys, for the app.
    mix_queue: std::collections::VecDeque<(Hit, Service)>,
    pub mix_lists: Vec<(String, Vec<String>)>,
    /// What calls each download off, by its id.
    stops: Vec<(String, Arc<std::sync::atomic::AtomicBool>)>,
    /// What each track being got is called, by its id, for the list of downloads and for the library once the
    /// search that found it has gone.
    names: Vec<(String, String, String)>,
    pub scroll: f32,
    /// The hits' pictures by ID, fetched as soon as a search answers.
    pub thumbs: std::collections::HashMap<String, Art>,
    /// Each service's account by its place in `Service::ALL`, a mod's place last: its name once signed in, empty until the service has told it.
    accounts: [Option<String>; Service::ALL.len() + 1],
    /// The service whose sign-in page is open, and what ends the wait for it.
    signing: Option<Service>,
    /// Whether this launch has said to sign in to Instagram with a spare account, before its page first opens.
    warned: bool,
    stop: Arc<std::sync::atomic::AtomicBool>,
    /// The account's list shown: liked songs, the playlists, one playlist or a Spotify search; none for a search.
    pub list: String,
    /// The searches typed lately, the newest first; kept across runs.
    pub recent: Vec<String>,
    /// The YouTube account's channels, when it has more than its own.
    pub channels: Vec<Channel>,
    /// Counts sign-outs, so the answer to an earlier sign-in is dropped.
    signs: u64,
    /// Counts service switches and sign-outs, so answers to an earlier one are dropped.
    era: u64,
    /// Counts searches, so pictures for an old one are dropped.
    round: Arc<std::sync::atomic::AtomicU64>,
    clients: Arc<Clients>,
    cache: PathBuf,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
}

impl Hub {
    pub fn new(cache: PathBuf) -> Self {
        crate::services::start(&cache.with_file_name("services"));
        let (tx, rx) = channel();
        // The charts and the taste a search ranks by are read from the disk here, not by the first search's
        // answer on the screen's thread, which they held 24 to 46 ms.
        std::thread::spawn(|| drop((crate::flow::audience::trends(), crate::flow::history::taste())));
        let spotify = cache.with_file_name("spotify");
        crate::spotify::kept_in(&spotify);
        let youtube = ytmusic::Account::open(cache.with_file_name("youtube_account"));
        let soundcloud_file = cache.with_file_name("soundcloud_account");
        let soundcloud = SoundCloud::new();
        let kept = std::fs::read_to_string(&soundcloud_file).unwrap_or_default();
        let (token, name) = kept.split_once('\n').unwrap_or((&kept, ""));
        soundcloud.sign_in(token);
        let deezer_file = cache.with_file_name("deezer_account");
        let deezer = sugar_net::deezer::Account::default();
        let kept_dz = std::fs::read_to_string(&deezer_file).unwrap_or_default();
        let (arl, dz_name) = kept_dz.split_once('\n').unwrap_or((&kept_dz, ""));
        deezer.restore(arl);
        let apple_file = cache.with_file_name("apple_account");
        let apple = sugar_net::apple::Account::default();
        apple.restore(&std::fs::read_to_string(&apple_file).unwrap_or_default());
        let (tidal_file, beatport_file) =
            (cache.with_file_name("tidal_account"), cache.with_file_name("beatport_account"));
        let (tidal, beatport) = (sugar_net::tidal::Account::default(), sugar_net::beatport::Account::default());
        tidal.restore(&std::fs::read_to_string(&tidal_file).unwrap_or_default());
        beatport.restore(&std::fs::read_to_string(&beatport_file).unwrap_or_default());
        let (vk_file, instagram_file, amazon_file) = (
            cache.with_file_name("vk_account"),
            cache.with_file_name("instagram_account"),
            cache.with_file_name("amazon_account"),
        );
        let (vk, instagram, amazon) = (
            sugar_net::vk::Account::default(),
            sugar_net::instagram::Account::default(),
            sugar_net::amazon::Account::default(),
        );
        vk.restore(&std::fs::read_to_string(&vk_file).unwrap_or_default());
        instagram.restore(&std::fs::read_to_string(&instagram_file).unwrap_or_default());
        crate::lyrics::instagram_kept_in(&instagram_file);
        crate::lyrics::tidal_kept_in(&tidal_file);
        crate::flow::perceive::tidal_kept_in(&tidal_file);
        amazon.restore(&std::fs::read_to_string(&amazon_file).unwrap_or_default());
        let mut accounts = [const { None }; Service::ALL.len() + 1];
        accounts[Service::Vk.at()] = vk.signed_in().then(String::new);
        accounts[Service::Instagram.at()] = instagram.signed_in().then(String::new);
        let mixcloud_file = cache.with_file_name("mixcloud_account");
        let mixcloud = Mixcloud::default();
        mixcloud.restore(&std::fs::read_to_string(&mixcloud_file).unwrap_or_default());
        accounts[Service::Mixcloud.at()] = mixcloud.signed_in().then(|| mixcloud.username());
        let audiomack_file = cache.with_file_name("audiomack_account");
        let audiomack = sugar_net::audiomack::Audiomack::default();
        audiomack.restore(&std::fs::read_to_string(&audiomack_file).unwrap_or_default());
        accounts[Service::Audiomack.at()] = audiomack.signed_in().then(String::new);
        accounts[Service::AmazonMusic.at()] = amazon.signed_in().then(String::new);
        accounts[Service::Tidal.at()] = tidal.signed_in().then(String::new);
        accounts[Service::Beatport.at()] = beatport.signed_in().then(String::new);
        accounts[Service::AppleMusic.at()] = apple.signed_in().then(String::new);
        accounts[Service::Deezer.at()] = deezer.signed_in().then(|| dz_name.to_owned());
        accounts[Service::YouTube.at()] = youtube.signed_in().then(|| youtube.name());
        accounts[Service::SoundCloud.at()] = soundcloud.signed_in().then(|| name.to_owned());
        accounts[Service::Spotify.at()] = djsugar_spotify::logged_in(&spotify).then(String::new);
        if accounts[Service::Spotify.at()].is_some() && crate::services::shown(Service::Spotify) {
            let dir = spotify.clone();
            std::thread::spawn(move || djsugar_spotify::warm(&dir));
        }
        let recent = std::fs::read_to_string(cache.with_file_name("searches")).unwrap_or_default();
        let recent = recent.lines().filter(|l| !l.trim().is_empty()).take(RECENT).map(str::to_owned).collect();
        let hub = Self {
            recent,
            service: crate::services::in_use().next().unwrap_or(Service::YouTube),
            all: true,
            merged: crate::every::Merged::default(),
            apart: Apart::default(),
            waiting: 0,
            asked: String::new(),
            related_era: 0,
            intent: crate::seek::Intent::Song,
            card: None,
            meant: None,
            known: Arc::default(),
            shared: Arc::default(),
            home: Vec::new(),
            query: String::new(),
            focus: false,
            hits: Vec::new(),
            more: None,
            searching: false,
            switched: Vec::new(),
            instagram_again: false,
            status: String::new(),
            unfound: Vec::new(),
            fetching: Vec::new(),
            origins: Vec::new(),
            mix_queue: std::collections::VecDeque::new(),
            mix_lists: Vec::new(),
            suggested: Vec::new(),
            suggested_for: (String::new(), Service::YouTube),
            suggesting: false,
            asks: crate::related::Asks::default(),
            related_got: Vec::new(),
            ask_net: true,
            prepared: std::collections::HashSet::new(),
            sight: crate::ahead::Sight::default(),
            ahead: Arc::default(),
            line: Arc::default(),
            bettered: std::collections::HashSet::new(),
            stops: Vec::new(),
            names: Vec::new(),
            scroll: 0.0,
            thumbs: std::collections::HashMap::new(),
            accounts,
            signing: None,
            warned: false,
            stop: Arc::default(),
            list: String::new(),
            channels: Vec::new(),
            signs: 0,
            era: 0,
            round: Arc::default(),
            clients: Arc::new(Clients {
                youtube: YouTube::new("US", ""),
                soundcloud,
                audius: Audius::new(),
                archive: Archive,
                bandcamp: Bandcamp,
                hearthis: HearThis,
                mixcloud,
                mixcloud_file,
                spotify,
                ytmusic: youtube,
                soundcloud_file,
                deezer,
                deezer_file,
                apple,
                apple_file,
                tidal,
                tidal_file,
                beatport,
                beatport_file,
                vk,
                vk_file,
                instagram,
                instagram_file,
                amazon,
                amazon_file,
                audiomack,
                audiomack_file,
                panik: sugar_net::panik::Panik,
                answer: cache.with_file_name("signin_answer"),
                videos: std::sync::Mutex::default(),
                moving: std::sync::Mutex::default(),
                onsets: std::sync::Mutex::default(),
                videos_on: std::sync::atomic::AtomicBool::new(false),
            }),
            cache,
            tx,
            rx,
        };
        crate::google::start(hub.cache.with_file_name("google_account"));
        #[cfg(not(target_os = "ios"))]
        crate::potoken::start();
        hub.clients.youtube.prewarm();
        hub.ask_channels();
        hub.better_kept();
        hub
    }

    /// The title and artist of a track being got.
    fn named(&self, id: &str) -> (String, String) {
        let kept = self.names.iter().find(|n| n.0 == id);
        kept.map_or_else(|| (id.to_owned(), String::new()), |n| (n.1.clone(), n.2.clone()))
    }

    /// The tracks being got: title, deck and how far along, in the order asked for.
    pub fn downloads(&self) -> Vec<(String, usize, f32)> {
        self.fetching.iter().map(|(id, deck, f)| (self.named(id).0, *deck, *f)).collect()
    }

    /// Whether an answer is waited for, so the screen keeps looking for it.
    pub fn busy(&self) -> bool {
        self.searching || self.suggesting || !self.fetching.is_empty()
    }

    /// Calls off the nth download under way; its line goes at once, whatever the network is doing.
    pub fn stop(&mut self, n: usize) {
        if n >= self.fetching.len() {
            return;
        }
        let (id, ..) = self.fetching.remove(n);
        if let Some((_, stop)) = self.stops.iter().find(|s| s.0 == id) {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.stops.retain(|s| s.0 != id);
        self.status = format!("Stopped \"{}\"", self.named(&id).0);
        self.names.retain(|x| x.0 != id);
        crate::log::note(&format!("stopped {id}"));
    }

    fn keep_recent(&self) {
        let _ = std::fs::write(self.cache.with_file_name("searches"), self.recent.join("\n"));
    }

    /// Searches again for one of the past searches.
    pub fn again(&mut self, n: usize) {
        if let Some(q) = self.recent.get(n) {
            self.query = q.clone();
            self.search();
        }
    }

    /// Forgets the past searches.
    pub fn forget(&mut self) {
        self.recent.clear();
        self.keep_recent();
    }

    /// The services signed in to, of those in use.
    pub fn signed_in(&self) -> Vec<Service> {
        crate::services::in_use().filter(|&sv| self.accounts[sv.at()].is_some()).collect()
    }

    /// The account signed in to a service: its name, empty while the service has not told it.
    pub fn account_of(&self, sv: Service) -> Option<&str> {
        self.accounts[sv.at()].as_deref()
    }

    /// Whether a service can be signed in to here.
    pub fn can_sign_in_to(&self, sv: Service) -> bool {
        matches!(sv, Service::Spotify | Service::Tidal) || (crate::signin::HERE && sv.form().is_some())
    }

    /// Opens a service's sign-in, or signs out of it, from Settings: as its tab would, whichever tab is shown.
    pub fn sign_in_to(&mut self, sv: Service, out: bool) {
        let shown = std::mem::replace(&mut self.service, sv);
        if out {
            self.sign_out()
        } else {
            self.sign_in()
        }
        self.service = shown;
    }

    /// Whether a sign-in page is open for a service.
    pub fn signing_in(&self, sv: Service) -> bool {
        self.signing == Some(sv)
    }

    /// After a service is hidden or shown: a hidden one's tab, rows and downloads go at once.
    pub fn services_changed(&mut self) {
        if !crate::services::shown(self.service) {
            self.switch_all();
        }
        let hidden = |id: &str| self.origins.iter().any(|(i, sv)| i == id && !crate::services::shown(*sv));
        let gone: Vec<usize> = (0..self.fetching.len()).rev().filter(|&n| hidden(&self.fetching[n].0)).collect();
        for n in gone {
            self.stop(n);
        }
        self.origins.retain(|(id, _)| self.fetching.iter().any(|f| &f.0 == id));
        self.suggested.clear();
        self.suggested_for.0.clear();
        if self.all && !self.query.is_empty() {
            self.search();
        }
    }

    /// The signed-in services' charts for Flow's trends: TIDAL's and YouTube Music's playlists found at run time,
    /// and Spotify's by its Web API apart from the lists the owner browses.
    pub fn chart_sources(&self) -> Vec<Box<dyn crate::flow::audience::Source>> {
        use crate::flow::audience::{Lists, Row};
        let rows = |hits: Vec<Hit>| -> Vec<Row> {
            hits.into_iter()
                .enumerate()
                .map(|(i, h)| Row { pos: i as u16 + 1, isrc: String::new(), artist: h.artist, title: h.title })
                .collect()
        };
        let pairs = |hits: Vec<Hit>| hits.into_iter().map(|h| (h.id, h.title)).collect::<Vec<_>>();
        let mut out: Vec<Box<dyn crate::flow::audience::Source>> = Vec::new();
        let charts = |sv| crate::services::allows(sv, crate::services::can::CHARTS);
        if self.clients.tidal.signed_in() && charts(Service::Tidal) {
            let (a, b) = (self.clients.clone(), self.clients.clone());
            out.push(Box::new(Lists {
                name: "tidal",
                trust: 0.7,
                find: Box::new(move |q| a.tidal.find_playlists(q).map(pairs).unwrap_or_default()),
                charts: None,
                rows: Box::new(move |id| {
                    let (mut hits, mut more) = (Vec::new(), None);
                    for _ in 0..4 {
                        let Ok((page, next)) = b.tidal.list(id, more.as_deref()) else { break };
                        hits.extend(page);
                        more = next;
                        if more.is_none() {
                            break;
                        }
                    }
                    rows(hits)
                }),
            }));
        }
        let (a, b, c) = (self.clients.clone(), self.clients.clone(), self.clients.clone());
        if charts(Service::YouTube) {
            out.push(Box::new(Lists {
                name: "youtube music",
                trust: 0.8,
                find: Box::new(move |q| pairs(a.ytmusic.find_playlists(q))),
                charts: Some(Box::new(move |code| pairs(b.ytmusic.charts(code)))),
                rows: Box::new(move |id| rows(c.ytmusic.playlist_songs(id))),
            }));
        }
        if let Some(dir) = crate::spotify::account() {
            let (d1, d2) = (dir.to_path_buf(), dir.to_path_buf());
            out.push(Box::new(Lists {
                name: "spotify",
                trust: 0.9,
                // Spotify's own charts are its own account's.
                find: Box::new(move |q| {
                    let found = djsugar_spotify::find_playlists(&d1, q).unwrap_or_default();
                    found.into_iter().filter(|p| p.2 == "spotify").map(|p| (p.0, p.1)).collect()
                }),
                charts: None,
                rows: Box::new(move |id| {
                    let found = djsugar_spotify::playlist_rows(&d2, id).unwrap_or_default();
                    found
                        .into_iter()
                        .enumerate()
                        .map(|(i, (artist, title, isrc))| Row { pos: i as u16 + 1, isrc, artist, title })
                        .collect()
                }),
            }));
        }
        out
    }

    /// Asks for one of an account's lists (its liked songs, its playlists, or a playlist), away from the DJ's
    /// own view of the service.
    pub fn list_asker(&self, sv: Service, list: &str) -> impl crate::listen::online::Asker {
        let (c, list) = (self.clients.clone(), list.to_owned());
        move |sink: &mut dyn FnMut(Vec<Hit>) -> bool| {
            every_page(&format!("{} {list}", sv.title()), |more| c.search(sv, &list, more, true), sink)
        }
    }

    /// Asks an account's history for Flow through the service's own client, apart from the DJ's view of it.
    pub fn history_asker(&self) -> crate::flow::history::Ask {
        let c = self.clients.clone();
        std::sync::Arc::new(move |sv: Service| c.history(sv))
    }

    /// Asks a mix's tracklist with the hub's own YouTube session, so its visitor ID and pacing are shared.
    pub fn tracklist_asker(
        &self,
    ) -> impl FnOnce(&str) -> std::result::Result<Option<Vec<Segment>>, String> + Send + 'static {
        let c = self.clients.clone();
        move |id: &str| c.youtube.tracklist(id, 0).map(|t| t.map(|(_, s)| s)).map_err(|e| e.to_string())
    }

    /// The shown service's account: its name, empty until the service has told it.
    pub fn account(&self) -> Option<&str> {
        self.accounts[self.service.at()].as_deref()
    }

    /// The shown service's sign-in page is open.
    pub fn signing(&self) -> bool {
        self.signing == Some(self.service)
    }

    /// Whether the shown service can be signed in to here.
    pub fn can_sign_in(&self) -> bool {
        matches!(self.service, Service::Spotify | Service::Tidal)
            || (crate::signin::HERE && self.service.form().is_some())
    }

    /// Gives up the wait for a sign-in page.
    fn stop_waiting(&mut self) {
        match self.signing {
            Some(Service::Spotify) => djsugar_spotify::cancel_login(),
            Some(_) => {
                self.stop.store(true, std::sync::atomic::Ordering::Release);
                crate::signin::close();
            }
            None => {}
        }
    }

    /// Opens the service's sign-in page and waits for it; Instagram's first tap only says to use a spare account; a second call gives the wait up.
    pub fn sign_in(&mut self) {
        if self.signing.is_some() {
            self.stop_waiting();
            return;
        }
        let (sv, c, tx, signs) = (self.service, self.clients.clone(), self.tx.clone(), self.signs);
        if sv == Service::Spotify {
            self.signing = Some(sv);
            self.status = "Sign in on the page that opened".into();
            std::thread::spawn(move || {
                let answer = c.answer.clone();
                let r = djsugar_spotify::login(&c.spotify, move |url| spotify_page(url, &answer));
                let _ = tx.send(Reply::Account(sv, r, signs));
            });
            return;
        }
        if sv == Service::Tidal {
            self.signing = Some(sv);
            self.status = "Asking TIDAL for a sign-in code".into();
            crate::log::note("tidal: sign-in asked by a tap");
            self.stop.store(false, std::sync::atomic::Ordering::Release);
            let stop = self.stop.clone();
            std::thread::spawn(move || {
                let r = c
                    .tidal
                    .sign_in(
                        |url, code| {
                            let _ = tx.send(Reply::Said(sv, format!("Confirm {code} on TIDAL's page that opened")));
                            if !crate::open::open(url) {
                                crate::log::note("tidal: no browser took the sign-in page");
                            }
                        },
                        || stop.load(std::sync::atomic::Ordering::Acquire),
                    )
                    .map_err(|e| e.to_string());
                if r.is_ok() {
                    keep(&c.tidal_file, &c.tidal.kept());
                    c.tidal.tier();
                }
                let _ = tx.send(Reply::Account(sv, r, signs));
            });
            return;
        }
        let Some(form) = sv.form() else { return };
        if sv == Service::Instagram && !std::mem::replace(&mut self.warned, true) {
            self.status = INSTAGRAM_SPARE.into();
            return;
        }
        let _ = std::fs::remove_file(&c.answer);
        if !crate::signin::open(form, &c.answer) {
            self.status = format!("The sign-in page for {} did not open", sv.title());
            return;
        }
        self.signing = Some(sv);
        self.status = String::new();
        self.stop = Arc::default();
        let stop = self.stop.clone();
        std::thread::spawn(move || {
            let r = match crate::signin::wait(&c.answer, &stop) {
                Some(cookies) if !cookies.trim().is_empty() => {
                    // Which cookies came, never what they hold.
                    let names: Vec<&str> =
                        cookies.split(';').filter_map(|p| p.split('=').next()).map(str::trim).collect();
                    crate::log::note(&format!("{} sign-in page left {}", sv.title(), names.join(" ")));
                    c.signed(sv, &cookies).ok_or_else(String::new)
                }
                _ => Err("cancelled".to_owned()),
            };
            let _ = tx.send(Reply::Account(sv, r, signs));
        });
    }

    /// Opens Google's own sign-in page once more, so YouTube stays signed in as on an Android phone; closing it
    /// keeps the cookie sign-in alone.
    fn stay_signed_in(&mut self) {
        let c = self.clients.clone();
        let _ = std::fs::remove_file(&c.answer);
        if !crate::signin::open(crate::google::form(), &c.answer) {
            return;
        }
        self.signing = Some(Service::YouTube);
        self.status = "To stay signed in, sign in to Google once more, or close the page".into();
        self.stop = Arc::default();
        let (stop, tx) = (self.stop.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let r = match crate::signin::wait(&c.answer, &stop) {
                Some(cookies) if !cookies.trim().is_empty() => crate::google::sign_in(&cookies),
                _ => Err("cancelled".to_owned()),
            };
            let _ = tx.send(Reply::Stayed(r));
        });
    }

    pub fn sign_out(&mut self) {
        let sv = self.service;
        if self.signing == Some(sv) {
            self.stop_waiting();
        }
        match sv {
            Service::Spotify => djsugar_spotify::logout(&self.clients.spotify),
            Service::YouTube => {
                self.clients.ytmusic.sign_out();
                crate::google::sign_out();
                self.channels.clear();
            }
            Service::SoundCloud => {
                self.clients.soundcloud.sign_out();
                let _ = std::fs::remove_file(&self.clients.soundcloud_file);
            }
            Service::Tidal => {
                self.clients.tidal.sign_out();
                let _ = std::fs::remove_file(&self.clients.tidal_file);
            }
            Service::Beatport => {
                self.clients.beatport.sign_out();
                let _ = std::fs::remove_file(&self.clients.beatport_file);
            }
            Service::Vk => {
                self.clients.vk.sign_out();
                let _ = std::fs::remove_file(&self.clients.vk_file);
            }
            Service::Mixcloud => {
                self.clients.mixcloud.sign_out();
                let _ = std::fs::remove_file(&self.clients.mixcloud_file);
            }
            Service::Audiomack => {
                self.clients.audiomack.sign_out();
                let _ = std::fs::remove_file(&self.clients.audiomack_file);
            }
            Service::Instagram => {
                self.clients.instagram.sign_out();
                let _ = std::fs::remove_file(&self.clients.instagram_file);
            }
            Service::AmazonMusic => {
                self.clients.amazon.sign_out();
                let _ = std::fs::remove_file(&self.clients.amazon_file);
            }
            Service::AppleMusic => {
                self.clients.apple.sign_out();
                let _ = std::fs::remove_file(&self.clients.apple_file);
            }
            Service::Deezer => {
                self.clients.deezer.sign_out();
                let _ = std::fs::remove_file(&self.clients.deezer_file);
            }
            _ => return,
        }
        self.accounts[sv.at()] = None;
        self.signs += 1;
        self.era += 1;
        self.searching = false;
        self.hits.clear();
        self.more = None;
        self.status = String::new();
        sv.first().clone_into(&mut self.list);
    }

    /// Asks which channels the YouTube account has; the menu to choose one shows when there are several.
    fn ask_channels(&self) {
        if self.accounts[Service::YouTube.at()].is_none() {
            return;
        }
        let (c, tx, signs) = (self.clients.clone(), self.tx.clone(), self.signs);
        std::thread::spawn(move || {
            if let Ok(all) = c.ytmusic.channels() {
                let _ = tx.send(Reply::Channels(all, signs));
            }
        });
    }

    /// Whether the YouTube account is asked as its `n`th channel.
    pub fn chosen(&self, n: usize) -> bool {
        self.channels.get(n).is_some_and(|c| c.page == self.clients.ytmusic.page())
    }

    /// Asks YouTube as the account's `n`th channel from now on, and shows the list again as that one.
    pub fn choose(&mut self, n: usize) {
        let Some(channel) = self.channels.get(n) else { return };
        self.clients.ytmusic.choose(channel);
        self.accounts[Service::YouTube.at()] = Some(channel.name.clone());
        if self.service == Service::YouTube && !self.list.is_empty() {
            // A playlist belongs to the channel it was opened as.
            let list =
                if self.list.starts_with(crate::spotify::LIST) { crate::spotify::LISTS } else { &self.list }.to_owned();
            self.show(&list);
        }
    }

    /// An account the service no longer takes is signed out here too.
    fn dropped(&mut self) {
        let c = self.clients.clone();
        for (sv, signed) in [(Service::YouTube, c.ytmusic.signed_in()), (Service::SoundCloud, c.soundcloud.signed_in())]
        {
            if !signed && self.accounts[sv.at()].take().is_some() {
                self.signs += 1;
                if sv == Service::SoundCloud {
                    let _ = std::fs::remove_file(&c.soundcloud_file);
                } else {
                    self.channels.clear();
                }
                if sv == self.service {
                    self.list.clear();
                    self.hits.clear();
                    self.more = None;
                }
            }
        }
    }

    /// Shows one of the account's lists.
    pub fn show(&mut self, list: &str) {
        // A Mixcloud maker's or tag's list opens with no account.
        let open = self.service == Service::Mixcloud && list.starts_with(crate::spotify::LIST);
        if self.account().is_none() && !open {
            return;
        }
        self.list = list.to_owned();
        self.query.clear();
        self.hits.clear();
        self.more = None;
        self.era += 1;
        self.searching = false;
        self.search();
    }

    /// Opens the playlist among the hits.
    pub fn open(&mut self, hit: usize) {
        if let Some(id) = self.hits.get(hit).map(|h| h.id.clone()) {
            self.show(&id);
        }
    }

    /// What a search asks the service, and whether that is a list of the account: the words, the list shown when
    /// there are none, or for Spotify the list the words stand for.
    fn request(&mut self) -> (String, bool) {
        let q = self.query.trim().to_string();
        let spotify = self.service == Service::Spotify;
        if self.service == Service::Mixcloud && q.is_empty() && self.list.starts_with(crate::spotify::LIST) {
            return (self.list.clone(), true);
        }
        if self.account().is_none() {
            return (if spotify { String::new() } else { q }, false);
        }
        if spotify {
            if !q.is_empty() {
                self.list = crate::spotify::search(&q);
            }
            return (self.list.clone(), true);
        }
        if !q.is_empty() {
            self.list.clear();
            return (q, false);
        }
        (self.list.clone(), true)
    }

    /// What an empty answer says: an account's own list that holds nothing says so, apart from a search.
    fn none_found(&self) -> String {
        let listed = self.account().is_some() && self.query.trim().is_empty();
        let on = self.service.title();
        match self.list.as_str() {
            crate::spotify::LIKED if listed => format!("No liked songs on {on}"),
            crate::spotify::LISTS if listed => format!("No playlists on {on}"),
            l if listed && l.starts_with(crate::spotify::LIST) => "This playlist is empty".into(),
            _ => "Nothing found".into(),
        }
    }

    pub fn search(&mut self) {
        let (q, listed) = self.request();
        if q.is_empty() || (self.searching && !self.all) {
            return;
        }
        if self.all {
            self.search_all(q);
            return;
        }
        self.searching = true;
        let typed = self.query.trim();
        if !typed.is_empty() && self.recent.first().map(String::as_str) != Some(typed) {
            self.recent = remembered(&self.recent, typed);
            self.keep_recent();
        }
        self.status = if self.query.trim().is_empty() {
            String::new()
        } else {
            format!("Searching {} for \"{}\"", self.service.title(), self.query.trim())
        };
        self.scroll = 0.0;
        // Deezer is asked for the same words alongside: one search names the previews of most rows to come.
        if !typed.is_empty() {
            let words = typed.to_owned();
            let _ = std::thread::Builder::new().name("seed".into()).spawn(move || sugar_net::preview::seed(&words));
        }
        let (c, tx, sv, era, signs) = (self.clients.clone(), self.tx.clone(), self.service, self.era, self.signs);
        let nameless = sv == Service::Spotify && self.account() == Some("");
        if nameless {
            let (c, tx) = (c.clone(), tx.clone());
            crate::pool::run("name", move || {
                if let Some(name) = crate::spotify::name(&c.spotify) {
                    let _ = tx.send(Reply::Account(sv, Ok(name), signs));
                }
            });
        }
        if sv == Service::YouTube {
            sugar_net::youtube::warm(&c.youtube.visitor());
        }
        let refused = tx.clone();
        let taken = crate::pool::search("search", move || {
            let _ = tx.send(match c.search_both(sv, &q, listed) {
                Ok(p) => Reply::Page(p, false, era),
                Err(e) => Reply::Failed(None, plain(sv, &e)),
            });
        });
        // Refused, no answer would ever come and the search would read "Searching" for good.
        if !taken {
            let _ = refused.send(Reply::Failed(None, "Too much is being asked of the net; search again".into()));
        }
    }

    /// Asks every service at once: each answer joins the list as it comes, and one failing leaves the rest.
    fn search_all(&mut self, q: String) {
        self.merged = crate::every::Merged::default();
        self.shared = Arc::default();
        (self.card, self.meant) = (None, None);
        self.asked.clone_from(&q);
        let typed = self.query.trim();
        if !typed.is_empty() && self.recent.first().map(String::as_str) != Some(typed) {
            self.recent = remembered(&self.recent, typed);
            self.keep_recent();
        }
        self.hits.clear();
        self.more = None;
        self.thumbs.clear();
        self.round.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.era += 1;
        let era = self.era;
        self.waiting = 0;
        for sv in crate::every::sources(&self.signed_in()) {
            let (c, tx, q) = (self.clients.clone(), self.tx.clone(), q.clone());
            let (m, known) = (self.shared.clone(), self.known.clone());
            let taken = crate::pool::search("search", move || {
                // TIDAL's rows are ranked by what the account streams, asked once and kept.
                if sv == Service::Tidal {
                    c.tidal.tier();
                }
                let page = c.search_both(sv, &q, false).unwrap_or_else(|e| {
                    plain(sv, &e);
                    Page { hits: Vec::new(), more: None }
                });
                let _ = tx.send(merge_part(&c, &m, &q, &known, sv, page, era));
            });
            self.waiting += usize::from(taken);
        }
        self.searching = self.waiting > 0;
    }

    /// Each service's next page, merged into the list as it comes; a page that fails keeps its token for the
    /// next reach of the list's end.
    fn more_all(&mut self) {
        if self.searching {
            return;
        }
        let (q, _) = self.request();
        let era = self.era;
        // Not searching, no search thread holds the rows but one taking in related songs, for a moment.
        let pages = self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).next_pages();
        for (sv, token) in pages {
            let (c, tx, q, kept) = (self.clients.clone(), self.tx.clone(), q.clone(), token.clone());
            let (m, known, asked) = (self.shared.clone(), self.known.clone(), self.asked.clone());
            let taken = crate::pool::search("search", move || {
                let page = c.search(sv, &q, Some(&token), false).unwrap_or_else(|e| {
                    plain(sv, &e);
                    Page { hits: Vec::new(), more: Some(token) }
                });
                let _ = tx.send(merge_part(&c, &m, &asked, &known, sv, page, era));
            });
            if taken {
                self.waiting += 1;
            } else {
                self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).more_from(sv, Some(kept));
            }
        }
        self.searching = self.waiting > 0;
    }

    /// Once a search has its best match, asks for the songs that go with it, once: TIDAL's radio of it when
    /// signed in, else YouTube Music's radio or more of its artist.
    fn ask_kin(&mut self) {
        let Some(top) = self.merged.top_match().filter(|_| self.related_era != self.era) else { return };
        self.related_era = self.era;
        let (c, tx, era) = (self.clients.clone(), self.tx.clone(), self.era);
        let (m, known, asked) = (self.shared.clone(), self.known.clone(), self.asked.clone());
        let (who, what) = (crate::every::first_artist(&top.artist).to_owned(), crate::every::title(top));
        crate::pool::run("related", move || {
            let tidal = c.tidal.signed_in() && crate::services::shown(Service::Tidal);
            let radio = if tidal { Self::tidal_radio(&c, &who, &what) } else { Vec::new() };
            let (sv, hits) =
                if radio.is_empty() { (suggester(), Self::like(&c, &who, &what)) } else { (Service::Tidal, radio) };
            let ranked = {
                let mut m = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                m.add_related(sv, hits);
                make_sense(&mut m, &asked, &known)
            };
            let _ = tx.send(Reply::Ranked(Box::new(ranked), false, era));
        });
    }

    /// Searches for the near name offered.
    pub fn take_meant(&mut self) {
        if let Some(m) = self.meant.take() {
            self.query = m;
            self.search();
        }
    }

    /// Searches for one song of the page before anything is typed.
    pub fn home_search(&mut self, n: usize) {
        if let Some((_, q)) = self.home.get(n) {
            self.query = q.clone();
            self.search();
        }
    }

    /// The service row `n` is played from: its best source when every service is searched.
    pub fn source(&self, n: usize) -> Service {
        if self.all { self.merged.rows.get(n).map_or(self.service, |r| r.from) } else { self.service }
    }

    /// The token of the next page to ask, kept until its page comes: a failed page leaves it for the next
    /// reach of the list's end.
    fn next_token(&mut self) -> Option<String> {
        let token = self.more.clone().filter(|_| !self.searching)?;
        self.searching = true;
        Some(token)
    }

    /// The next page, when the list is scrolled to its end.
    pub fn more(&mut self) {
        if self.all {
            self.more_all();
            return;
        }
        let Some(token) = self.next_token() else { return };
        let (q, listed) = self.request();
        let (c, tx, sv, era) = (self.clients.clone(), self.tx.clone(), self.service, self.era);
        // Refused, no answer would come: the token stays and the next reach of the end asks again.
        self.searching = crate::pool::search("search", move || {
            let _ = tx.send(match c.search(sv, &q, Some(&token), listed) {
                Ok(p) => Reply::Page(p, true, era),
                Err(e) => Reply::Failed(None, plain(sv, &e)),
            });
        });
    }

    /// Gets YouTube ready before a song is asked of it: the player's script and the page that makes its
    /// tokens, a second of the first song's wait otherwise.
    pub fn warm(&self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        // Seconds since the first warming, plus one; nothing while never warmed. No lock on a call every frame.
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
        let last = LAST.load(Ordering::Relaxed);
        let due = last == 0 || now > last + 60;
        if due && LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            sugar_net::youtube::warm(&self.clients.youtube.visitor());
        }
    }

    pub fn suggested_on(&self) -> &'static str {
        self.suggested_for.1.title()
    }

    /// Asks for tracks that go with one: the radio YouTube Music keeps for it, else more of its artist. The track
    /// itself is left out.
    pub fn suggest(&mut self, artist: &str, title: &str) {
        let sv = suggester();
        let had = self.suggested_for.0.strip_prefix(artist).and_then(|r| r.strip_prefix('\n')) == Some(title);
        if self.suggesting || (had && self.suggested_for.1 == sv) {
            return;
        }
        let key = format!("{artist}\n{title}");
        self.suggested_for = (key.clone(), sv);
        self.suggested.clear();
        let names = crate::lyrics::names(artist, title);
        let Some((who, what)) = names.first().cloned() else { return };
        self.suggesting = true;
        let (c, tx) = (self.clients.clone(), self.tx.clone());
        // Refused, it is asked again the next time instead of never.
        self.suggesting = crate::pool::run("suggest", move || {
            let _ = tx.send(Reply::Suggested(key, sv, Self::like(&c, &who, &what)));
        });
        if !self.suggesting {
            self.suggested_for.0.clear();
        }
    }

    /// TIDAL's radio of the track it has as long and by that name; logged with how many it gave.
    fn tidal_radio(c: &Clients, who: &str, what: &str) -> Vec<Hit> {
        let want = Hit { artist: who.to_owned(), title: what.to_owned(), ..Default::default() };
        let asked = c.tidal.search(format!("{who} {what}").trim(), None).and_then(|(found, _)| {
            let seed = found.iter().find(|h| crate::pick::made(h, &want)).or(found.first()).cloned();
            seed.map_or(Ok((String::new(), Vec::new())), |t| c.tidal.radio(&t.id).map(|r| (t.id, r)))
        });
        match asked {
            Ok((id, _)) if id.is_empty() => {
                crate::log::note(
                    "TIDAL found no track by that name to take its radio of; related from YouTube Music's",
                );
                Vec::new()
            }
            Ok((id, hits)) => {
                crate::log::note(&format!("related from TIDAL's radio of {id}: {} songs", hits.len()));
                let (tidal, ids): (_, Vec<String>) = (c.tidal.clone(), hits.iter().map(|h| h.id.clone()).collect());
                crate::pool::run("tempos", move || {
                    let (lacked, got, err) = tidal.fill_tempos(&ids);
                    let err = err.map_or_else(String::new, |e| format!(", first refusal: {e}"));
                    crate::log::note(&format!(
                        "TIDAL: {} of the radio's songs came with a tempo, {lacked} asked, {got} answered{err}",
                        ids.len() - lacked
                    ));
                });
                hits
            }
            // Many tracks have no radio: YouTube Music's is asked instead, nothing gone wrong.
            Err(sugar_net::Error::Status(404)) => {
                crate::log::note("TIDAL has no radio of this track; related from YouTube Music's");
                Vec::new()
            }
            Err(e) => {
                crate::log::note(&format!("TIDAL's radio of a track: {e}"));
                Vec::new()
            }
        }
    }

    /// The tracks that go with one: the radio YouTube Music keeps for it, else more of its artist; waits on the net.
    fn like(c: &Clients, who: &str, what: &str) -> Vec<Hit> {
        let sv = suggester();
        // Signed in to TIDAL, its radio of the track goes first: its songs play from TIDAL by their own IDs.
        let tidal = c.tidal.signed_in() && crate::services::allows(Service::Tidal, crate::services::can::RADIO);
        let mut hits = if tidal { Self::tidal_radio(c, who, what) } else { Vec::new() };
        if let (true, Service::Mod(n)) = (hits.is_empty(), sv)
            && let Some(m) = crate::mods::service::at(n).filter(|m| m.ready())
        {
            hits = m.radio(who, what).unwrap_or_else(|e| {
                crate::log::note(&format!("radio of a track on {}: {e}", m.name));
                Vec::new()
            });
        }
        let radio = (hits.is_empty() && crate::services::shown(Service::YouTube))
            .then(|| c.ytmusic.song(format!("{who} {what}").trim(), 0).map(|id| ytmusic::radio(&id)))
            .flatten();
        hits = match radio {
            None => hits,
            Some(Ok(hits)) => hits,
            Some(Err(e)) => {
                crate::log::note(&format!("radio of a track: {e}"));
                Vec::new()
            }
        };
        if hits.is_empty() && crate::services::shown(sv) {
            let found = c.search(sv, if who.is_empty() { what } else { who }, None, false);
            if let Err(e) = &found {
                crate::log::note(&format!("related on {}: {e}", sv.title()));
            }
            hits = found.map(|p| p.hits).unwrap_or_default();
        }
        let low = what.to_lowercase();
        hits.retain(|h| !h.title.to_lowercase().contains(&low) && h.seconds < 1200);
        hits.truncate(SUGGESTED);
        hits
    }

    /// Asks for songs like those of the player's line, each as `artist\ntitle`, the newest first: two at most at
    /// once, those overtaken before their turn dropped. Returns how many asks were started.
    pub fn ask_related(&mut self, wanted: &[String]) -> usize {
        let (start, dropped) = self.asks.want(wanted);
        if dropped > 0 {
            crate::log::note(&format!("related songs: {dropped} asks overtaken by newer ones before they began"));
        }
        for key in &start {
            let (artist, title) = key.split_once('\n').unwrap_or(("", key));
            let Some((who, what)) = crate::lyrics::names(artist, title).first().cloned() else {
                self.related_came(key.clone(), Vec::new());
                continue;
            };
            if self.ask_net {
                let (c, tx, key) = (self.clients.clone(), self.tx.clone(), key.clone());
                crate::pool::run("related", move || drop(tx.send(Reply::Related(key, Self::like(&c, &who, &what)))));
            }
        }
        start.len()
    }

    /// Asks the related songs of `key` for the related panel, kept wanted through the line's own asks.
    pub fn ask_pinned(&mut self, key: String) -> usize {
        self.asks.pin(key);
        let waiting = self.asks.waiting();
        self.ask_related(&waiting)
    }

    /// An answer to [`Self::ask_related`], in whatever order they come.
    pub fn related_came(&mut self, key: String, hits: Vec<Hit>) {
        let took = self.asks.done(&key);
        self.related_got.push((key, hits, took));
    }

    /// Fetches a song's music video into a folder: its own YouTube video's, or, that having only a still to show
    /// or the song none, the one found for its artist and title; with what SponsorBlock's viewers marked in it,
    /// and for a found one the onsets of its sound to match the song with (fetched, read and deleted again).
    pub fn video_fetcher(&self) -> crate::video::Fetch {
        Self::video_fetch(self.clients.clone())
    }

    /// Says whether music videos are shown: while they are, those of the songs lined up are looked for ahead.
    pub fn videos_shown(&self, on: bool) {
        self.clients.videos_on.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    fn video_fetch(c: Arc<Clients>) -> crate::video::Fetch {
        use crate::video::hunt::{self, Net};
        Arc::new(move |ask: &crate::video::Ask| {
            let shown = || c.videos.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let known = |id: &str| shown().get(id).cloned();
            let keep = |id: &str, video: Option<&str>| {
                let mut shown = shown();
                shown.insert(id.to_owned(), video.map(str::to_owned));
                if let Some(v) = video {
                    shown.insert(v.to_owned(), Some(v.to_owned()));
                }
            };
            // YouTube hidden, no video is hunted: Spotify's canvas where it is in use, else the song's pictures.
            if !crate::services::allows(Service::YouTube, crate::services::can::VIDEO) {
                return crate::spotify::account().and_then(|_| crate::video::canvas::fetch(ask));
            }
            let own = ask.id.as_deref().unwrap_or("");
            // A catalogue's song, with no video of its own, is the likeliest to show its canvas: looked up beside
            // the hunt, not after it gives up.
            if own.is_empty() && crate::spotify::account().is_some() {
                crate::video::canvas::ahead(ask);
            }
            // Asked behind the songs' own asks: a song's sound never waits for a video.
            let yt = c.youtube.behind();
            let tube = Tube { yt: yt.clone(), c: c.clone() };
            let track =
                Hit { title: ask.title.clone(), artist: ask.artist.clone(), seconds: ask.secs, ..Hit::default() };
            let key = hunt::key(&track, own);
            // No real music video for the song: Spotify's canvas of it is looked for, else its pictures show.
            // A canvas had before the hunt ends is shown at once, past the choice below.
            let mut early = None;
            let decided = (|| {
                // A video already picked for the song by its name (an official one) beats a later hunt from
                // one of its uploads, which may settle on a fan's.
                let named =
                    (!own.is_empty()).then(|| hunt::kept(&hunt::key(&track, ""))).flatten().filter(Option::is_some);
                let id = match named
                    .or_else(|| known(if own.is_empty() { &key } else { own }))
                    .or_else(|| hunt::kept(&key))
                {
                    Some(video) => {
                        let shown = video.as_deref().unwrap_or("none, its pictures");
                        crate::log::note(&format!("video {key}: shown as decided earlier: {shown}"));
                        video?
                    }
                    None if own.is_empty() => {
                        let hunting = std::thread::spawn({
                            let (tube, track, key) = (tube.clone(), track.clone(), key.clone());
                            move || {
                                // Searches already ask again on a new connection and each rung once more: a hunt
                                // left unsure is not kept, so the next play of the song hunts again, not this one
                                // at once (on a dead network that doubled a minute of stalled searches).
                                let found = hunt::hunt(&tube, &track, "");
                                if found.sure {
                                    hunt::keep(&key, found.id.as_deref());
                                }
                                found
                            }
                        });
                        // Spotify's canvas is shown the moment it is had, not after the hunt (61 s on refusals): a
                        // video the hunt finds later takes its place.
                        if let Some(later) = ask.later.clone()
                            && crate::spotify::account().is_some()
                            && let Some(canvas) = crate::video::canvas::fetch(ask)
                        {
                            let (c, yt, ask) = (c.clone(), yt.clone(), ask.clone());
                            std::thread::spawn(move || {
                                let found = hunting.join().ok().and_then(|f| f.id);
                                let video = found.and_then(|id| Self::video_got(&c, &yt, &ask, "", id));
                                if let Some(v) = video {
                                    crate::log::note(&format!(
                                        "video {}: found after its canvas, shown in its place",
                                        v.id
                                    ));
                                    let _ = later.send(Some(v));
                                }
                            });
                            early = Some(canvas);
                            return None;
                        }
                        hunting.join().ok()?.id?
                    }
                    None => {
                        // The hunt starts beside the check of the song's own: a still then waits for no search.
                        let hunting = std::thread::spawn({
                            let (tube, track, own) = (tube.clone(), track.clone(), own.to_owned());
                            move || hunt::hunt(&tube, &track, &own)
                        });
                        match tube.moves(own).0 {
                            Ok(false) => {
                                crate::log::note(&format!(
                                    "video {own}: the song's own has only a still to show; the hunt beside it decides"
                                ));
                                let found = hunting.join().ok()?;
                                if found.sure {
                                    keep(own, found.id.as_deref());
                                    hunt::keep(&key, found.id.as_deref());
                                }
                                found.id?
                            }
                            Ok(true) => {
                                crate::log::note(&format!(
                                    "video {own}: the song's own moves and is shown; the hunt beside it goes unused"
                                ));
                                keep(own, Some(own));
                                hunt::keep(&key, Some(own));
                                own.to_owned()
                            }
                            Err(e) => {
                                crate::log::note(&format!(
                                    "video {own}: whether it moves is not known: {e}; shown as it is"
                                ));
                                own.to_owned()
                            }
                        }
                    }
                };
                Some(id)
            })();
            if early.is_some() {
                return early;
            }
            use crate::video::canvas::{self, Shown};
            let id = match canvas::choose(decided, ask.off.load(std::sync::atomic::Ordering::Relaxed)) {
                Shown::Video(id) => id,
                Shown::Canvas => return canvas::fetch(ask),
                Shown::Still => return None,
            };
            Self::video_got(&c, &yt, ask, own, id)
        })
    }

    /// The video `id` streamed for the song `ask` is of, its sound read to match where it is another's than the
    /// song's own (`own`).
    fn video_got(
        c: &Arc<Clients>,
        yt: &sugar_net::youtube::YouTube,
        ask: &crate::video::Ask,
        own: &str,
        id: String,
    ) -> Option<crate::video::Got> {
        let other = id != own;
        // Skipped past while it was looked for: nothing is asked of YouTube's player for it.
        if ask.off.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        c.youtube.sign(&c.ytmusic.cookies());
        let marked = std::thread::spawn({
            let id = id.clone();
            move || sugar_net::sponsorblock::segments(&id).unwrap_or_default()
        });
        // Streamed as it plays, not downloaded first: only its start is fetched until it is shown.
        use crate::video::stream::{Listed, PIECE, Renewing, Stream};
        use sugar_net::youtube::Picture;
        // A playlist kept needs no client asked: the sharper picture is had as fast as the quick one, so it starts
        // there.
        const SHARP_FIRST: u32 = 720;
        let lines = if yt.has_kept_list(&id) { ask.lines.max(SHARP_FIRST) } else { ask.lines };
        let picture = match yt.stream_video(&id, lines, ask.smooth, true) {
            Ok(p) => p,
            Err(e) => {
                crate::log::note(&format!("video {id}: {e}"));
                return None;
            }
        };
        // Links refused midway are asked for afresh, and read on from where they were.
        let again = {
            let (yt, id, lines, smooth) = (yt.clone(), id.clone(), ask.lines, ask.smooth);
            move || yt.stream_video(&id, lines, smooth, false).map_err(|e| e.to_string())
        };
        let stream = match picture {
            Picture::File(remote) => {
                let start = (remote.size / 20).max(PIECE);
                let renewing = Renewing::new(remote, move || match again()? {
                    Picture::File(r) => Ok(r),
                    Picture::Pieces(_) => Err("it comes in pieces now".into()),
                });
                Stream::new(Box::new(renewing), PIECE, start)
            }
            Picture::Pieces(pieces) => {
                let listed = Listed::new(pieces, move || match again()? {
                    Picture::Pieces(p) => Ok(p),
                    Picture::File(_) => Err("it comes as one file now".into()),
                });
                Stream::new(Box::new(listed), PIECE, 1)
            }
        };
        let stream = match stream {
            Ok(s) => Arc::new(s),
            Err(e) => {
                crate::log::note(&format!("video {id}: no stream: {e}"));
                return None;
            }
        };
        if ask.off.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let file = std::path::PathBuf::from(stream.url());
        let kept = || {
            let held = c.onsets.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id).cloned();
            held.or_else(|| crate::video::sync::kept_onsets(&id))
        };
        let kept = kept();
        if other && kept.is_some() {
            crate::log::note(&format!("video {id}: its sound's onsets kept from earlier, no sound fetched"));
        }
        // Not kept, its sound is read for its onsets after it is handed over: it is shown meanwhile.
        let later = (other && kept.is_none()).then(|| {
            let cell = Arc::new(std::sync::OnceLock::<Option<Vec<f32>>>::new());
            let (c, yt, id, dir, off, cell2) =
                (c.clone(), yt.clone(), id.clone(), ask.dir.clone(), ask.off.clone(), cell.clone());
            std::thread::spawn(move || {
                let going = |_: u64, _: u64| !off.load(std::sync::atomic::Ordering::Relaxed);
                let base = dir;
                let o = {
                    // A folder of its own: the video of a song skipped past may still be fetching its sound.
                    static TAKES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                    let take = TAKES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (at, dir) = (std::time::Instant::now(), base.join(format!("sound-{take}")));
                    // Out of the pieces its picture comes in where it can be: no client is asked a second time.
                    let sound = match yt.sound_by_kept_list(&id, &dir, &going) {
                        Err(e) if going(0, 1) => {
                            crate::log::note(&format!("video {id}: no sound out of its pieces ({e}), fetched alone"));
                            yt.fetch(&id, &dir, &going)
                        }
                        got => got,
                    };
                    let heard = sound
                        .map_err(|e| e.to_string())
                        .and_then(|f| sugar_decode::file(&f).map_err(|e| format!("its sound could not be read: {e}")));
                    let _ = std::fs::remove_dir_all(&dir);
                    match heard {
                        Ok(t) => {
                            let per = crate::state::DETAIL_FRAMES as f64 / f64::from(t.rate.max(1));
                            let bands = crate::state::bands(&t, crate::state::DETAIL_FRAMES);
                            let o = crate::video::sync::onsets(&bands, per);
                            crate::log::note(&format!(
                                "video {id}: its sound fetched and read into {} onsets in {} ms",
                                o.len(),
                                at.elapsed().as_millis()
                            ));
                            c.onsets
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert(id.clone(), o.clone());
                            crate::video::sync::keep_onsets(&id, &o);
                            Some(o)
                        }
                        Err(e) => {
                            crate::log::note(&format!(
                                "video {id}: no sound to match it to the song after {} ms: {e}",
                                at.elapsed().as_millis()
                            ));
                            None
                        }
                    }
                };
                let _ = cell2.set(o);
            });
            cell
        });
        let secs = crate::video::length(&file);
        Some(crate::video::Got {
            file,
            id,
            secs,
            marked: marked.join().unwrap_or_default(),
            other,
            onsets: kept.filter(|_| other),
            onsets_later: later,
            stream: Some(stream),
            canvas: false,
        })
    }

    /// What searches a service for the player, on whichever thread asks.
    pub fn searcher(&self) -> Search {
        let c = self.clients.clone();
        Arc::new(move |sv, q, more| c.search(sv, q, more, false))
    }

    /// What fetches a service's track for Prepare, on whichever thread asks.
    pub fn fetcher(&self) -> Fetch {
        let c = self.clients.clone();
        Arc::new(move |sv, h, dir, progress| c.fetch(sv, h, dir, progress))
    }

    /// The folder fetched tracks are kept in.
    pub fn cache_dir(&self) -> &std::path::Path {
        &self.cache
    }

    /// Where a track is got for, in words.
    fn place(deck: usize) -> String {
        match deck {
            Self::TO_MIX => "Automix".into(),
            Self::TO_SIDE => "the Sidelist".into(),
            Self::TO_LIBRARY => "the library".into(),
            d => format!("deck {}", crate::sugar::NAMES[d.min(3)]),
        }
    }

    pub fn fetch_suggested(&mut self, n: usize, deck: usize) {
        if let Some(h) = self.suggested.get(n).cloned() {
            self.fetch_hit(&h, self.suggested_for.1, deck);
        }
    }

    pub fn fetch(&mut self, hit: usize, deck: usize) {
        if let Some(h) = self.hits.get(hit).cloned() {
            self.fetch_hit(&h, self.source(hit), deck);
        }
    }

    /// Gets the next tracks lined up into the cache while one plays, one after another, so that going on to them
    /// is at once: their match, their sound and, while music videos are shown, which video is theirs.
    pub fn prepare(&mut self, next: &[Hit], sv: Service) {
        self.prepare_as(next, sv, false);
    }

    /// As [`Self::prepare`] for the song the player plays next, got whole while the one before it plays: the
    /// player waits on it, so the pacing never lets it go.
    pub fn prepare_next(&mut self, next: &Hit, sv: Service) {
        self.prepare_as(std::slice::from_ref(next), sv, true);
    }

    fn prepare_as(&mut self, next: &[Hit], sv: Service, wanted: bool) {
        // Those let go by the pacing or held for heat are asked again; the song played next always is.
        for id in std::mem::take(&mut *NOT_NOW.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
            self.prepared.remove(&id);
        }
        if wanted {
            self.prepared.remove(&next[0].id);
        }
        // The line changed: the words of the song that was next stop being timed ahead.
        if let Some(first) = next.first().filter(|_| !wanted) {
            crate::lyrics::next_is(&first.id);
        }
        let todo: Vec<Hit> = ahead(next, &self.prepared, &self.cache).into_iter().cloned().collect();
        // Those kept from before need no getting: only their videos are looked for.
        let videos = self.clients.videos_on.load(std::sync::atomic::Ordering::Relaxed);
        let fresh = |h: &&Hit| videos && !self.prepared.contains(&h.id);
        let had: Vec<(Hit, PathBuf)> = (next.iter().take(AHEAD).filter(fresh))
            .filter_map(|h| Some((h.clone(), kept(&self.cache, &h.id)?)))
            .collect();
        // Those kept from before the best stream was taken are fetched again while they wait their turn.
        let thinner: Vec<String> = (next.iter().take(AHEAD))
            .filter(|h| !self.bettered.contains(&h.id) && kept(&self.cache, &h.id).is_some())
            .map(|h| h.id.clone())
            .collect();
        if todo.is_empty() && had.is_empty() && thinner.is_empty() {
            return;
        }
        self.bettered.extend(thinner.iter().cloned());
        self.prepared.extend(todo.iter().chain(had.iter().map(|h| &h.0)).map(|h| h.id.clone()));
        let (c, dir) = (self.clients.clone(), self.cache.clone());
        let first = next.first().filter(|_| !wanted).cloned();
        std::thread::spawn(move || {
            if !wanted {
                std::thread::sleep(AHEAD_AFTER);
            }
            let video = Self::video_fetch(c.clone());
            // Every song's sound first: a video looked for takes seconds no song should wait.
            let mut got = had;
            for (place, h) in todo.into_iter().enumerate() {
                // A deck already getting this song gets it for both: a second ask only slows the first.
                if sugar_net::growing::under_way(&dir, &h.id) {
                    continue;
                }
                // Hot, songs only lined up wait: the governor holds them, a song played next is still got.
                if !wanted && djsugar_engine::background::held_for_heat() {
                    not_now(&h.id);
                    continue;
                }
                let began = std::time::Instant::now();
                let picture = picture_beside(&h, sv);
                let fetched = if wanted {
                    c.fetch(sv, &h, &dir, &|_, _| true)
                } else {
                    sugar_net::youtube::ahead(|| c.fetch(sv, &h, &dir, &|_, _| true))
                };
                match fetched {
                    Ok(file) => {
                        crate::stamp::keep(&file, &crate::stamp::Stamp::of(sv.name(), &h, &file));
                        crate::log::note(&got_ahead_line(&h.id, &file, place, began.elapsed().as_millis()));
                        if !has_picture(&file)
                            && let Some(bytes) = picture.join().ok().flatten()
                        {
                            keep_picture(&file, &bytes);
                        }
                        got_ahead(&h.id, std::time::Instant::now());
                        got.push((h, file));
                    }
                    // Let go by the pacing: not now, it is asked again when the line is walked next.
                    Err(e) if sugar_net::youtube::let_go(&e) => {
                        not_now(&h.id);
                        crate::log::note(&format!("{} not got ahead now: the pacing is full; asked again later", h.id))
                    }
                    Err(e) => crate::log::note(&format!("could not get {} ahead: {e}", h.id)),
                }
            }
            for id in &thinner {
                sugar_net::youtube::ahead(|| c.youtube.better(id, &dir));
            }
            // A song kept with no picture of its own beside it has one looked for now, not when it is played.
            for (h, file) in got.iter().filter(|(_, f)| !has_picture(f)) {
                if let Some(bytes) = picture_beside(h, sv).join().ok().flatten() {
                    keep_picture(file, &bytes);
                }
            }
            for (h, file) in &got {
                look_ahead(&c, &video, file, h);
            }
            // Only the song lined up next has its words timed ahead, once its sound is here.
            if let Some(h) = first
                && let Some(file) = kept(&dir, &h.id)
            {
                crate::lyrics::ahead(&file, &h.artist, &h.title, f64::from(h.seconds));
            }
        });
    }

    /// Songs kept as YouTube's AAC from before the opus was always taken get their opus in the background, a few
    /// each launch and one at a time behind any load, so a song loaded by hand is opus from its first play and is
    /// not worked out twice when its opus comes mid-song.
    fn better_kept(&self) {
        if cfg!(test) {
            return;
        }
        let (c, dir) = (self.clients.clone(), self.cache.clone());
        std::thread::spawn(move || {
            std::thread::sleep(BETTER_KEPT_AFTER);
            let Ok(entries) = std::fs::read_dir(&dir) else { return };
            let ids: Vec<String> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|e| e == "m4a" || e == "aac"))
                .filter(|p| !p.with_extension("webm").is_file() && !p.with_extension("best").is_file())
                .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .take(BETTER_KEPT)
                .collect();
            if ids.is_empty() {
                return;
            }
            crate::log::note(&format!("{} kept AAC songs get their opus in the background", ids.len()));
            for id in ids {
                // Never while a deck waits on a load: `better` itself stands behind every load.
                sugar_net::youtube::ahead(|| c.youtube.better(&id, &dir));
            }
        });
    }

    /// Where a track got for a list goes instead of a deck: Automix's list, or the Sidelist.
    pub const TO_MIX: usize = 100;
    pub const TO_SIDE: usize = 101;
    /// Got into the library only, as a mix's songs are.
    pub const TO_LIBRARY: usize = 102;
    /// How many of a mix's songs come down at once.
    const MIX_AT_ONCE: usize = 2;

    /// Reads the tracklist of the Mixcloud mix among the hits, finds each song on TIDAL, then Deezer, then
    /// YouTube, and gets them into the library and onto a playlist named after the mix.
    pub fn mix_songs(&mut self, hit: usize) {
        let Some(h) = self.hits.get(hit).filter(|_| self.service == Service::Mixcloud).cloned() else { return };
        if h.id.starts_with(crate::spotify::LIST) || !self.ask_net {
            return;
        }
        self.status = format!("Reading the songs in \"{}\"", h.title);
        let (c, tx) = (self.clients.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let list = match c.mixcloud.tracklist(&h.id) {
                Ok(l) => l,
                Err(e) => {
                    let _ = tx.send(Reply::Failed(None, format!("The songs in \"{}\": {e}", h.title)));
                    return;
                }
            };
            let name = if list.name.is_empty() { h.title.clone() } else { list.name.clone() };
            crate::log::note(&format!(
                "mixcloud {}: {} songs from {}",
                h.id,
                list.tracks.len(),
                if list.from_notes { "the notes" } else { "its tracklist" }
            ));
            let found: Vec<(Service, Hit)> = list.tracks.iter().filter_map(|t| find_song(&c, t)).collect();
            let missed = list.tracks.len() - found.len();
            let _ = tx.send(Reply::MixSongs(name, found, missed));
        });
    }

    /// Starts the next of a mix's songs waiting, a few at a time.
    fn pump_mix(&mut self) {
        while self.fetching.iter().filter(|f| f.1 == Self::TO_LIBRARY).count() < Self::MIX_AT_ONCE {
            let Some((h, sv)) = self.mix_queue.pop_front() else { return };
            self.fetch_hit(&h, sv, Self::TO_LIBRARY);
        }
    }

    /// Matches the saved song at `file` again: in the background, replacing it only by a sure, other match, or
    /// by any other good one when the DJ said it is `forced` wrong; that one then goes to `deck`.
    pub fn rematch(&self, file: &std::path::Path, wanted: Hit, forced: bool, deck: usize) {
        let (c, tx, dir, file) = (self.clients.clone(), self.tx.clone(), self.cache.clone(), file.to_path_buf());
        if !self.ask_net {
            return;
        }
        std::thread::spawn(move || {
            let had = crate::stamp::read(&file);
            let tidal = file.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.starts_with("tidal"));
            let named = had.as_ref().and_then(|h| Service::named(&h.provider));
            let sv = named.unwrap_or(if tidal { Service::Tidal } else { Service::YouTube });
            let had_id = had.as_ref().map(|h| h.id.clone()).unwrap_or_default();
            let q = format!("{} {}", wanted.artist, wanted.title);
            let found = c.search(sv, q.trim(), None, false).map(|p| p.hits).unwrap_or_default();
            // Unforced, a saved file is replaced only when it looks wrong against the catalogue's own listing.
            let listed = found.iter().find(|h| h.id == had_id);
            let wrong = forced || listed.is_some_and(|l| crate::stamp::looks_wrong(&file, l));
            let pick = crate::stamp::better(&found, &wanted, &had_id, forced).filter(|_| wrong).cloned();
            let Some(hit) = pick else {
                crate::log::note(&format!("{}: match checked again on {}, kept", file.display(), sv.name()));
                if let Some(h) = had.filter(|_| !forced) {
                    crate::stamp::keep(&file, &crate::stamp::Stamp { matcher: crate::stamp::MATCHER, ..h });
                }
                return;
            };
            match c.fetch(sv, &hit, &dir, &|_, _| true) {
                Ok(new) => {
                    let put = crate::stamp::replace(&file, &new);
                    crate::stamp::keep(&put, &crate::stamp::Stamp::of(sv.name(), &hit, &put));
                    crate::log::note(&format!(
                        "{}: matched again as {} {}, replaced",
                        file.display(),
                        sv.name(),
                        hit.id
                    ));
                    if forced {
                        let _ = tx.send(Reply::Ready(hit.id, put, deck, sv));
                    } else {
                        crate::stamp::replaced(&file, &put);
                    }
                }
                Err(e) => {
                    crate::log::note(&format!("{}: a better match {} would not come: {e}", file.display(), hit.id))
                }
            }
        });
    }

    /// Whether the song `id` is being fetched: asked of this hub, or a fetch of it called off whose paths still run.
    pub fn coming(&self, id: &str) -> bool {
        self.fetching.iter().any(|x| x.0 == id) || sugar_net::growing::under_way(&self.cache, id)
    }

    pub fn fetch_hit(&mut self, h: &Hit, sv: Service, deck: usize) {
        if self.fetching.iter().any(|(id, ..)| *id == h.id) {
            crate::log::note(&format!("\"{}\" is being fetched already; that fetch brings it", h.title));
            return;
        }
        if h.id.starts_with(crate::spotify::LIST) {
            return;
        }
        if !crate::services::shown(sv) {
            self.status = format!("\"{}\" is from an {}, shown again in Settings", h.title, crate::services::UNKNOWN);
            return;
        }
        // The newest pick for a deck wins: a slower earlier one must not land on top of it.
        while let Some(n) = self.fetching.iter().position(|x| x.1 == deck && deck < Self::TO_MIX) {
            self.stop(n);
        }
        let (id, art, wanted) = (h.id.clone(), h.art.clone(), h.clone());
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.stops.push((id.clone(), stop.clone()));
        let kind = if tidal_own(sv, &id) { "TIDAL" } else { sv.title() };
        crate::log::note(&format!("get {kind} {id} for deck {deck}"));
        self.fetching.push((id.clone(), deck, 0.0));
        self.origins.push((id.clone(), sv));
        self.names.push((id.clone(), h.title.clone(), h.artist.clone()));
        self.status = format!("Getting \"{}\" for {}", h.title, Self::place(deck));
        if !self.ask_net {
            return;
        }
        let (c, tx, dir) = (self.clients.clone(), self.tx.clone(), self.cache.clone());
        std::thread::spawn(move || {
            let began = std::time::Instant::now();
            // One fetch a song: a try of it still under way (one called off whose paths still run) is waited
            // for, and what it brought is taken, rather than a second fetch started beside it.
            if !wait_turn(&dir, &id, &stop, TURN_WAIT) {
                crate::log::note(&format!("{id}: called off while the fetch under way of it was waited for"));
                return;
            }
            // The picture and what viewers marked are asked for while the audio comes, not after it.
            let youtube = sv == Service::YouTube;
            // A song kept on the phone is handed on at once: its picture, kept beside it, is not asked again, and
            // what viewers marked comes for the next time rather than holding up the sound.
            let had = youtube.then(|| kept(&dir, &id)).flatten();
            // A kept picture too small or a wide frame is looked for again, once: the `.tried` mark says it was.
            let had_art = had.as_deref().is_some_and(has_picture);
            if let Some(f) = &had {
                crate::log::note(&format!(
                    "{id}: kept on the phone as {}, its picture {}",
                    f.file_name().and_then(|n| n.to_str()).unwrap_or_default(),
                    if had_art { "kept too" } else { "looked for again" }
                ));
            }
            let picture = (!had_art).then(|| {
                let (id, art, artist, title) = (id.clone(), art.clone(), wanted.artist.clone(), wanted.title.clone());
                std::thread::spawn(move || find_picture(&id, &art, &artist, &title, youtube))
            });
            let marked = (youtube && crate::skips::enabled()).then(|| {
                let id = id.clone();
                std::thread::spawn(move || sugar_net::sponsorblock::segments(&id))
            });
            // A deck's song plays from its first pieces: once its front is in, the deck is handed the file still
            // coming, and what follows only tells how the download ended.
            let fetched = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let early = (deck < Self::TO_MIX).then(|| {
                let (fetched, stop, tx, dir, id) = (fetched.clone(), stop.clone(), tx.clone(), dir.clone(), id.clone());
                let secs = f64::from(wanted.seconds);
                std::thread::spawn(move || {
                    use std::sync::atomic::Ordering::Acquire;
                    while !fetched.load(Acquire) && !stop.load(Acquire) {
                        if let Some(g) = under_way(&dir, sv, &id)
                            && g.ready() >= FRONT.min(g.total)
                        {
                            crate::log::note(&format!(
                                "{id}: front in at {} ms (download began at {} ms); playing while it comes",
                                began.elapsed().as_millis(),
                                began.elapsed().saturating_sub(g.began.elapsed()).as_millis()
                            ));
                            expect(&g.to, secs, began);
                            let _ = tx.send(Reply::Ready(id, g.to.clone(), deck, sv));
                            return true;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                    false
                })
            });
            // A deck reading a try that stops short waits on the song as a whole: another try may bring it.
            let song = sugar_net::growing::fetching(&dir, &id);
            let r = fetch_watched(&c, sv, &wanted, &dir, &stop, &tx, &id, began);
            if let Ok(p) = &r {
                crate::stamp::keep(p, &crate::stamp::Stamp::of(sv.name(), &wanted, p));
            }
            song.0.ended(r.as_ref().ok().cloned());
            fetched.store(true, std::sync::atomic::Ordering::Release);
            let early = early.is_some_and(|e| e.join().unwrap_or(false));
            if let Ok(path) = &r {
                // The sound does not wait on the picture nor on what viewers marked: what is not there within a
                // moment is kept once it comes, for the next time.
                let until = std::time::Instant::now() + if had.is_some() { std::time::Duration::ZERO } else { LATE };
                let marks_in = || marked.as_ref().is_none_or(std::thread::JoinHandle::is_finished);
                while !(picture.as_ref().is_none_or(std::thread::JoinHandle::is_finished) && marks_in())
                    && std::time::Instant::now() < until
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                let (path, id, own) = (path.clone(), id.clone(), dir.join(format!("{id}.jpg")));
                let keep = move || {
                    // The picture got for the song's ID is kept beside the file that came, and beside the ID's
                    // own name too: a deck that began on the video's file still coming looks for it there when
                    // the sound came from another source instead.
                    let bytes = picture.and_then(|p| p.join().ok().flatten()).or_else(|| known_picture(&id));
                    if let Some(bytes) = bytes {
                        keep_picture(&path, &bytes);
                        if own != path.with_extension("jpg") {
                            keep_picture(&own, &bytes);
                        }
                    }
                    // Asked once a track; a failed ask is made again the next time it is got. Not kept for a
                    // song that came from another service instead: the video's marks are not in its sound.
                    if let Some(Ok(answer)) = marked.map(std::thread::JoinHandle::join)
                        && crate::lyrics::video(&path) == Some(id.as_str())
                    {
                        crate::skips::keep(&path, &id, answer);
                    }
                };
                if std::time::Instant::now() < until {
                    keep();
                } else {
                    std::thread::spawn(keep);
                }
            }
            let took = began.elapsed().as_millis();
            match &r {
                Ok(_) if early => crate::log::note(&format!("got all of {id} in {took} ms, playing since its front")),
                Ok(_) => {
                    crate::log::note(&format!("got {id} in {took} ms (time to sound)"));
                    if let Some(line) = from_ahead_line(&id, std::time::Instant::now()) {
                        crate::log::note(&line);
                    }
                }
                Err(e) => crate::log::note(&format!("no {id} after {took} ms: {e}")),
            }
            if early {
                if let Err(e) = &r
                    && !stop.load(std::sync::atomic::Ordering::Relaxed)
                {
                    let _ = tx.send(Reply::Failed(Some(id), format!("\"{}\" stopped coming: {e}", wanted.title)));
                }
                return;
            }
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                // A fetch of the same song waiting on this one takes the file instead.
                if let Ok(path) = &r
                    && !waited_on(&id)
                {
                    let _ = std::fs::remove_file(path);
                }
                return;
            }
            let _ = tx.send(match r {
                Ok(path) => Reply::Ready(id, path, deck, sv),
                Err(_) if sv == Service::Spotify => {
                    Reply::Failed(Some(id), format!("Could not get \"{}\"", wanted.title))
                }
                Err(e) => Reply::Failed(Some(id), e.to_string()),
            });
        });
    }

    /// Fetches the pictures of the hits that have none yet, top of the list first, a few at a time.
    fn prefetch(&self) {
        let want = unpictured(&self.hits, &self.thumbs);
        pictures(want, self.round.clone(), self.tx.clone(), Reply::Thumb);
    }

    /// Asks every service for `q` apart from the search page: its rows go to `apart` alone.
    pub fn search_apart(&mut self, q: &str) {
        use std::sync::atomic::Ordering;
        let a = &mut self.apart;
        let round = a.round.fetch_add(1, Ordering::AcqRel) + 1;
        (a.asked, a.waiting) = (q.to_owned(), 0);
        a.merged = Arc::default();
        a.hits.clear();
        a.from.clear();
        a.thumbs.clear();
        for sv in crate::every::sources(&self.signed_in()) {
            let (c, tx, q, m) = (self.clients.clone(), self.tx.clone(), q.to_owned(), self.apart.merged.clone());
            let taken = crate::pool::search("search", move || {
                let hits = c.search_both(sv, &q, false).map(|p| p.hits).unwrap_or_default();
                let tidal = c.tidal.tier_known().unwrap_or(sugar_net::tidal::Tier::Lossless);
                let _ = tx.send(Reply::Apart(merge_apart(&m, &q, sv, hits, tidal), round));
            });
            self.apart.waiting += usize::from(taken);
        }
        self.apart.searching = self.apart.waiting > 0;
    }

    /// The search kept apart as ranked after one more service answered: taken in, its pictures asked for.
    fn apart_part(&mut self, rows: Vec<(Hit, Service)>) {
        let a = &mut self.apart;
        a.waiting = a.waiting.saturating_sub(1);
        a.searching = a.waiting > 0;
        (a.hits, a.from) = rows.into_iter().unzip();
        let want = unpictured(&a.hits, &a.thumbs);
        pictures(want, a.round.clone(), self.tx.clone(), Reply::ApartThumb);
    }

    /// Gets the top rows of a catalogue's results ready to play before a tap (of every service's, each from its
    /// source as they come): each one's match on YouTube and its file's link, behind any song a deck waits for.
    /// A tap then starts on the file at once. Nothing is downloaded; a new search stops it.
    fn resolve_ahead(&mut self) {
        use std::sync::atomic::Ordering;
        let tidal = self.clients.tidal.signed_in();
        if !self.all && self.service == Service::Tidal && tidal {
            return;
        }
        // Which rows are kept already is asked of the disk, and the rows merged are held by the search threads:
        // both on the thread that gets them ready, not the screen's.
        let (all, sv, shared) = (self.all, self.service, self.shared.clone());
        let hits: Vec<Hit> = if all { Vec::new() } else { self.hits.iter().take(RESOLVE).cloned().collect() };
        let (c, dir, now) = (self.clients.clone(), self.cache.clone(), self.round.clone());
        let round = now.load(Ordering::Acquire);
        std::thread::spawn(move || {
            let todo: Vec<(Hit, Service)> = if all {
                let due = |(h, sv): &(Hit, Service)| {
                    !(tidal && *sv == Service::Tidal) && !to_resolve(*sv, std::slice::from_ref(h), &dir).is_empty()
                };
                let fresh = shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner).unreadied(RESOLVE);
                fresh.into_iter().filter(due).collect()
            } else {
                to_resolve(sv, &hits, &dir).into_iter().map(|h| (h.clone(), sv)).collect()
            };
            if todo.is_empty() || now.load(Ordering::Acquire) != round {
                return;
            }
            c.youtube.sign(&c.ytmusic.cookies());
            for (h, sv) in todo {
                if now.load(Ordering::Acquire) != round {
                    return;
                }
                get_ready(&c, &h, &dir, sv);
            }
        });
    }

    /// Gets row `hit` ready to play the moment a finger lands on it, before it lifts: its match, link and front.
    /// Two at most at once; a song already kept or coming is left alone.
    pub fn ready_on_touch(&self, hit: usize) {
        self.ready_one(self.hits.get(hit).cloned(), self.source(hit));
    }

    /// [`Self::ready_on_touch`] for a row of the related songs.
    pub fn ready_suggested_on_touch(&self, n: usize) {
        self.ready_one(self.suggested.get(n).cloned(), self.suggested_for.1);
    }

    fn ready_one(&self, h: Option<Hit>, sv: Service) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static GETTING: AtomicUsize = AtomicUsize::new(0);
        let Some(h) = h.filter(|h| !to_resolve(sv, std::slice::from_ref(h), &self.cache).is_empty()) else { return };
        if djsugar_engine::background::heat() >= djsugar_engine::background::HOT {
            return;
        }
        if GETTING.fetch_add(1, Ordering::AcqRel) >= TOUCH_READY {
            GETTING.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        let (c, dir) = (self.clients.clone(), self.cache.clone());
        std::thread::spawn(move || {
            c.youtube.sign(&c.ytmusic.cookies());
            get_ready(&c, &h, &dir, sv);
            GETTING.fetch_sub(1, Ordering::AcqRel);
        });
    }

    /// Which of the rows in sight now are due to be got ready, by their places: those of a search once it has
    /// settled, those of a list once they have stayed in sight a moment.
    pub fn due(&mut self, rows: &[crate::ahead::Row], now: std::time::Instant) -> Vec<usize> {
        self.sight.look(rows, now)
    }

    /// Gets the songs wanted ready, in order, each its match, link and front: two at once, within the session's
    /// budget, asked behind any song a deck waits for. Those wanted before and no longer are let go unless
    /// begun already.
    pub fn ready_ahead(&self, rows: Vec<(Hit, Service)>) {
        let tidal = self.clients.tidal.signed_in();
        let worth = |(h, sv): &(Hit, Service)| readies(*sv, h, &self.cache, tidal);
        let wanted = rows.into_iter().filter(worth).map(|r| (format!("{}:{}", r.1.name(), r.0.id), r)).collect();
        let mut q = self.ahead.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        q.want(wanted);
        // Tests ask nothing of the net; a hot phone or a deck's song coming gets nothing ahead.
        if cfg!(test) || !gets_ahead() {
            return;
        }
        while let Some((_, (h, sv))) = q.take() {
            let (c, dir, queue) = (self.clients.clone(), self.cache.clone(), self.ahead.clone());
            let spawned = std::thread::Builder::new().name("ahead".into()).spawn(move || {
                c.youtube.sign(&c.ytmusic.cookies());
                // Its match too is asked as one got ahead, behind any song a deck waits for.
                let bytes = sugar_net::youtube::ahead(|| get_ready(&c, &h, &dir, sv)) + ASKED_BYTES;
                let mut q = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                q.finished(bytes);
                if q.spent() >= crate::ahead::BUDGET && q.spent() < crate::ahead::BUDGET + bytes {
                    crate::log::note("ahead of a tap: the session's 30 MB are spent, no more fronts are got");
                }
            });
            if spawned.is_err() {
                q.finished(0);
            }
        }
    }

    /// Gets the songs of the player's line ready in order, one at a time behind any song a deck waits for: each
    /// its match and a link lasting till its turn, the first few their fronts too, within the session's budget.
    /// A changed line is walked again from its top; the walk goes on every half hour to keep the links fresh.
    pub fn line_ahead(&self, songs: Vec<(Hit, Service)>) {
        let tidal = self.clients.tidal.signed_in();
        let songs: Vec<_> = songs.into_iter().filter(|(h, sv)| readies(*sv, h, &self.cache, tidal)).collect();
        let (lock, changed) = &*self.line;
        // The next few songs' Spotify canvases are fetched to disk now, so each shows the instant its song plays.
        if !cfg!(test)
            && self.clients.videos_on.load(std::sync::atomic::Ordering::Relaxed)
            && crate::spotify::account().is_some()
        {
            for (h, _) in songs.iter().take(3) {
                crate::video::canvas::ahead(&crate::video::Ask {
                    id: None,
                    artist: h.artist.clone(),
                    title: h.title.clone(),
                    secs: h.seconds,
                    dir: crate::video::dir(),
                    lines: crate::video::QUICK,
                    smooth: false,
                    off: Arc::default(),
                    later: None,
                });
            }
        }
        let mut line = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        line.songs = songs;
        line.version += 1;
        changed.notify_all();
        if line.walking || line.songs.is_empty() || cfg!(test) {
            return;
        }
        line.walking = true;
        let (c, dir, shared, queue) = (self.clients.clone(), self.cache.clone(), self.line.clone(), self.ahead.clone());
        let spawned = std::thread::Builder::new().name("line ahead".into()).spawn(move || {
            c.youtube.sign(&c.ytmusic.cookies());
            let (lock, changed) = &*shared;
            let mut walk = crate::ahead::Walk::default();
            // Each front is got once: the walks again keep links fresh, they do not spend more.
            let mut fronted = std::collections::HashSet::new();
            loop {
                // Nothing is got ahead on a hot phone or while a deck's song is coming; matches go a few seconds apart.
                while !gets_ahead() {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
                let next = {
                    let mut line = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    loop {
                        if line.songs.is_empty() {
                            line.walking = false;
                            return;
                        }
                        if let Some((i, front)) = walk.next(line.version, line.songs.len()) {
                            break (line.songs[i].clone(), front);
                        }
                        let version = line.version;
                        let waited = changed.wait_timeout_while(line, LINE_AGAIN, |l| l.version == version);
                        let (l, timed) = waited.unwrap_or_else(std::sync::PoisonError::into_inner);
                        line = l;
                        if timed.timed_out() {
                            walk.again();
                        }
                    }
                };
                let ((h, sv), front) = next;
                // Signed in to TIDAL, the next few are fetched whole from it; the rest need nothing ahead.
                if c.tidal_plays(sv) {
                    if front && fronted.insert(h.id.clone()) {
                        c.tidal_ahead(sv, &h, &dir);
                    }
                    continue;
                }
                // A source's own link lasts minutes to an hour: only the first few's, with their fronts, are got.
                if own_link(sv) {
                    let left = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).left();
                    if front && left && fronted.insert(h.id.clone()) {
                        let got = sugar_net::youtube::ahead(|| own_ahead(&c, sv, &h.id, &dir));
                        queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).spend(got);
                    }
                    continue;
                }
                // Past the next few, a song gets its match only: its link would run out before its turn anyway.
                if !front {
                    if sv != Service::YouTube {
                        let _ = sugar_net::youtube::ahead(|| {
                            crate::spotify::match_of(&c.youtube, &h, &dir, sv.name(), &c.songs())
                        });
                        std::thread::sleep(LINE_MATCH_GAP);
                    }
                    continue;
                }
                let Some(v) = sugar_net::youtube::ahead(|| linked(&c, &h, &dir, sv, LINE_LASTS)) else { continue };
                let left = queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).left();
                if front && left && fronted.insert(v.clone()) {
                    let got = sugar_net::youtube::ahead(|| c.youtube.front_ahead(&v, &dir)).unwrap_or(0);
                    queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).spend(got);
                }
            }
        });
        if spawned.is_err() {
            line.walking = false;
        }
    }

    /// Switches service; the query stays and is searched there.
    pub fn switch(&mut self, sv: Service) {
        if sv == self.service && !self.all {
            return;
        }
        self.all = false;
        self.service = sv;
        sv.first().clone_into(&mut self.list);
        self.hits.clear();
        self.more = None;
        self.searching = false;
        self.era += 1;
        self.search();
    }

    /// Searches every service at once; the query stays and is searched there.
    pub fn switch_all(&mut self) {
        if self.all {
            return;
        }
        self.all = true;
        self.list.clear();
        self.hits.clear();
        self.more = None;
        self.searching = false;
        self.search();
    }

    /// Replies since the last frame; finished downloads come back as (file, title, artist, deck, service).
    pub fn poll(&mut self) -> Vec<(PathBuf, String, String, usize, &'static str)> {
        let mut ready = Vec::new();
        if crate::google::lost() {
            self.status = "Google ended the lasting sign-in; the YouTube sign-in serves. Sign in again to stay".into();
        }
        while let Ok(r) = self.rx.try_recv() {
            match r {
                Reply::Page(_, _, era) | Reply::Ranked(.., era) if era != self.era => {}
                Reply::Ranked(r, answered, _) => {
                    let Ranked { merged, intent, card, meant, hits } = *r;
                    (self.merged, self.intent, self.card, self.meant, self.hits) = (merged, intent, card, meant, hits);
                    if answered {
                        self.waiting = self.waiting.saturating_sub(1);
                        self.searching = self.waiting > 0;
                        let none = self.hits.is_empty() && !self.searching;
                        self.status = if none { "Nothing found".into() } else { String::new() };
                        self.prefetch();
                        self.resolve_ahead();
                    }
                    self.ask_kin();
                }
                Reply::Said(sv, said) if self.signing == Some(sv) => self.status = said,
                Reply::Said(..) => {}
                Reply::Account(sv, r, signs) => {
                    let fresh = self.signing == Some(sv);
                    if fresh {
                        self.signing = None;
                    }
                    match r {
                        Ok(_) if signs != self.signs => {}
                        Ok(name) => {
                            if fresh {
                                crate::log::note(&format!("{}: signed in as {name:?}", sv.name().to_lowercase()));
                            }
                            // A name not known before counts as another account: the lists are asked afresh.
                            let had = self.accounts[sv.at()].replace(name.clone());
                            if fresh && had.is_some_and(|h| h != name) {
                                crate::log::note(&format!("{} signed in as another account", sv.name()));
                                self.switched.push(sv);
                            }
                            if fresh && sv == Service::YouTube {
                                self.ask_channels();
                            }
                            if fresh && sv == Service::Instagram {
                                crate::log::note("Instagram signed in, so the playing song's lyrics are asked again");
                                self.instagram_again = true;
                            }
                            if fresh && sv == self.service {
                                self.status = String::new();
                                self.show(crate::spotify::LIKED);
                            }
                            if fresh && sv == Service::YouTube && crate::signin::HERE && !crate::google::kept() {
                                self.stay_signed_in();
                            }
                        }
                        Err(why) if why == "cancelled" => {
                            crate::log::note(&format!("{}: sign-in given up", sv.name().to_lowercase()));
                            self.status = String::new();
                        }
                        Err(why) => {
                            crate::log::note(&format!("{}: sign-in did not finish: {why}", sv.name().to_lowercase()));
                            self.status = "Sign-in did not finish. Try again".into();
                        }
                    }
                }
                Reply::Stayed(r) => {
                    if self.signing == Some(Service::YouTube) {
                        self.signing = None;
                    }
                    self.status = match r {
                        Ok(_) => "Signed in to stay: YouTube keeps you signed in".into(),
                        Err(why) if why == "cancelled" => String::new(),
                        Err(why) => {
                            crate::log::note(&format!("google: the lasting sign-in did not finish: {why}"));
                            "Staying signed in did not work; the YouTube sign-in still serves".into()
                        }
                    };
                }
                Reply::Channels(all, signs) => {
                    if signs == self.signs {
                        self.channels = if all.len() > 1 { all } else { Vec::new() };
                    }
                }
                Reply::Page(p, append, _) => {
                    self.searching = false;
                    self.status = if p.hits.is_empty() && !append { self.none_found() } else { String::new() };
                    if append {
                        let seen: std::collections::HashSet<String> = self.hits.iter().map(|h| h.id.clone()).collect();
                        self.hits.extend(p.hits.into_iter().filter(|h| !seen.contains(&h.id)));
                    } else {
                        self.hits = p.hits;
                        self.thumbs.clear();
                        self.round.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                    self.more = p.more;
                    self.prefetch();
                    if !append {
                        self.resolve_ahead();
                    }
                }
                Reply::Slow(id, why) => {
                    if self.fetching.iter().any(|x| x.0 == id) {
                        self.status = why;
                    }
                }
                Reply::Progress(id, f) => {
                    if let Some(x) = self.fetching.iter_mut().find(|x| x.0 == id) {
                        x.2 = f;
                    }
                }
                Reply::Ready(id, path, deck, sv) => {
                    // Called off after it was sent.
                    if !self.fetching.iter().any(|x| x.0 == id) {
                        continue;
                    }
                    self.stops.retain(|s| s.0 != id);
                    self.fetching.retain(|x| x.0 != id);
                    let (title, artist) = self.named(&id);
                    self.names.retain(|n| n.0 != id);
                    self.status = format!("Loaded \"{title}\" to {}", Self::place(deck));
                    ready.push((path, title, artist, deck, sv.title()));
                }
                Reply::Related(key, hits) => self.related_came(key, hits),
                Reply::MixSongs(name, found, missed) => {
                    let name: String = name.chars().take(crate::state::NAME_MAX).collect();
                    self.status = match (found.len(), missed) {
                        (0, 0) => format!("\"{name}\" has no tracklist"),
                        (0, _) => format!("None of the {missed} songs in \"{name}\" were found"),
                        (n, 0) => format!("Getting the {n} songs in \"{name}\""),
                        (n, m) => format!("Getting {n} songs in \"{name}\"; {m} were not found"),
                    };
                    if !found.is_empty() {
                        let keys = found.iter().map(|(sv, h)| crate::state::net_key(*sv, &h.id)).collect();
                        self.mix_lists.push((name, keys));
                        self.mix_queue.extend(found.into_iter().map(|(sv, h)| (h, sv)));
                    }
                }
                Reply::Suggested(key, sv, hits) => {
                    self.suggesting = false;
                    if self.suggested_for == (key, sv) {
                        self.suggested = hits;
                    }
                }
                Reply::Apart(rows, round) => {
                    if round == self.apart.round.load(std::sync::atomic::Ordering::Acquire) {
                        self.apart_part(rows);
                    }
                }
                Reply::ApartThumb(id, art, round) => {
                    if round == self.apart.round.load(std::sync::atomic::Ordering::Acquire) {
                        self.apart.thumbs.insert(id, art);
                    }
                }
                Reply::Thumb(id, art, round) => {
                    if round == self.round.load(std::sync::atomic::Ordering::Acquire) {
                        self.thumbs.insert(id, art);
                    }
                }
                Reply::Failed(id, why) => {
                    self.searching = id.is_some() && self.searching;
                    if let Some(id) = id {
                        self.stops.retain(|s| s.0 != id);
                        self.fetching.retain(|x| x.0 != id);
                        self.names.retain(|n| n.0 != id);
                        if why.contains("Nothing found") && !self.unfound.contains(&id) {
                            self.unfound.push(id);
                        }
                    }
                    self.status = why;
                    self.dropped();
                }
            }
        }
        self.pump_mix();
        ready
    }
}

/// Bytes of a download's front that are in before a deck is handed it: a WebM's headers and its first cluster,
/// near a second of opus. Its reader waits for any more it needs, so handing it sooner costs nothing.
const FRONT: u64 = 24 * 1024;

/// What the catalog says of songs handed to a deck while they still come: their length in seconds, and when
/// they were asked for.
static EXPECTED: std::sync::Mutex<Vec<(std::path::PathBuf, f64, std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());

fn expect(path: &std::path::Path, secs: f64, asked: std::time::Instant) {
    let mut all = EXPECTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|e| e.0 != path && e.2.elapsed() < std::time::Duration::from_secs(3600));
    all.push((path.to_owned(), secs, asked));
}

/// The catalog's length of a song still coming to `path`, and when it was asked for.
pub fn expected(path: &std::path::Path) -> Option<(f64, std::time::Instant)> {
    EXPECTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().find(|e| e.0 == path).map(|e| (e.1, e.2))
}

/// A cover this many pixels on a side is sharp across a phone; smaller, others are looked for.
const GOOD: u32 = 600;
/// A source's finds, and when none is right and the name is in another script, its finds asked again in Latin
/// spelling too: a source may know the song only so.
fn again_in_latin<E>(
    found: std::result::Result<Vec<Hit>, E>,
    words: &str,
    want: &Hit,
    ask: impl FnOnce(&str) -> std::result::Result<Vec<Hit>, E>,
) -> std::result::Result<Vec<Hit>, E> {
    let right = |hits: &[Hit]| hits.iter().any(|h| crate::pick::judge(h, want).is_ok());
    match found {
        Ok(hits) if !sugar_net::latin::non_latin(words) || right(&hits) => Ok(hits),
        Err(e) if !sugar_net::latin::non_latin(words) => Err(e),
        first => {
            let latin = sugar_net::latin::latin(words);
            crate::log::note(&format!("other sources: asked again as \"{latin}\""));
            match (first, ask(&latin)) {
                (Ok(mut hits), Ok(more)) => {
                    let new: Vec<Hit> = more.into_iter().filter(|m| !hits.iter().any(|h| h.id == m.id)).collect();
                    hits.extend(new);
                    Ok(hits)
                }
                (Ok(hits), Err(_)) => Ok(hits),
                (Err(_), again) => again,
            }
        }
    }
}

/// How long the other sources are heard out for a track none of its own had, and once one has it, how long
/// the slower ones are waited for.
const ELSEWHERE_ALL: std::time::Duration = std::time::Duration::from_secs(10);
const ELSEWHERE_MORE: std::time::Duration = std::time::Duration::from_millis(1500);
/// Fewer finds than this from the label's site count as little.
const LITTLE: usize = 3;
/// The label's songs named like `q`. The site finds words in a song's title only, so "artist title" finds
/// nothing: then the words after the first one or two are asked, and only songs whose artist and title hold
/// every word asked are kept.
pub(crate) fn panik_search(p: &sugar_net::panik::Panik, q: &str, more: Option<&str>) -> Result<Page> {
    let (mut hits, next) = p.search(q, more)?;
    // The site matches spellings exactly: a Latin name that finds little is asked once more in the letters its
    // spellings share, and only the songs that read the same are kept.
    if more.is_none()
        && hits.len() < LITTLE
        && let Some(loose) = sugar_net::panik::loose(q)
    {
        let had = hits.len();
        for h in panik_loose(q, |more| p.search(&loose, more))? {
            if !hits.iter().any(|x| x.id == h.id) {
                hits.push(h);
            }
        }
        crate::log::note(&format!("Panik: \"{q}\" asked again as \"{loose}\", {} more songs.", hits.len() - had));
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    if !hits.is_empty() || more.is_some() || words.len() < 2 {
        return Ok(Page { hits, more: next });
    }
    for skip in 1..words.len().min(3) {
        let (found, _) = p.search(&words[skip..].join(" "), None)?;
        let kept = panik_named(q, found);
        if !kept.is_empty() {
            return Ok(Page { hits: kept, more: None });
        }
    }
    Ok(Page { hits: Vec::new(), more: None })
}

/// The songs like `q` in the pages `ask` gives, one after another while each brings some, up to three pages.
fn panik_loose(q: &str, mut ask: impl FnMut(Option<&str>) -> Result<(Vec<Hit>, Option<String>)>) -> Result<Vec<Hit>> {
    let (mut kept, mut next) = (Vec::new(), None::<String>);
    for page in 0..3 {
        if page > 0 && next.is_none() {
            break;
        }
        let (found, more) = ask(next.as_deref())?;
        let alike = sugar_net::panik::alike(q, found);
        if alike.is_empty() {
            break;
        }
        kept.extend(alike);
        next = more;
    }
    Ok(kept)
}

/// The songs among `hits` whose artist and title together hold every word of `q`, spelled as the library folds.
fn panik_named(q: &str, hits: Vec<Hit>) -> Vec<Hit> {
    let words: Vec<String> = q.split_whitespace().map(crate::library::fold).collect();
    let named = |h: &Hit| {
        let name = crate::library::fold(&format!("{} {}", h.artist, h.title));
        words.iter().all(|w| name.contains(w.as_str()))
    };
    hits.into_iter().filter(named).collect()
}

/// Right finds downloaded at most before the track is given up on.
const ELSEWHERE_TRIES: usize = 4;
/// The sources that keep their own sound, nearest first: a tie in how sure a find is goes to the nearer. The label's
/// own file comes first: when Panik has the song as surely as anyone, it is the record itself, not an upload of it.
const OWN: [Service; 11] = [
    Service::Panik,
    Service::YouTube,
    Service::Instagram,
    Service::SoundCloud,
    Service::Audiomack,
    Service::Vk,
    Service::Audius,
    Service::Bandcamp,
    Service::HearThis,
    Service::Mixcloud,
    Service::Archive,
];
/// How long a fetched sound waits for its picture and marked parts before it is handed on without them.
const LATE: std::time::Duration = std::time::Duration::from_millis(300);
/// How long after launch kept AAC songs start getting their opus, and how many each launch.
const BETTER_KEPT_AFTER: std::time::Duration = std::time::Duration::from_secs(90);
const BETTER_KEPT: usize = 3;
/// How many of the tracks lined up are got ahead, and how long after the playing one began.
const AHEAD: usize = 2;
const AHEAD_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// The tracks lined up to get ahead: the first few neither got ahead already nor kept from before.
fn ahead<'a>(next: &'a [Hit], done: &std::collections::HashSet<String>, dir: &std::path::Path) -> Vec<&'a Hit> {
    next.iter()
        .filter(|h| !done.contains(&h.id) && !h.id.starts_with(crate::spotify::LIST) && kept(dir, &h.id).is_none())
        .take(AHEAD)
        .collect()
}

/// How many of the top rows of a catalogue's results are got ready to play before a tap.
const RESOLVE: usize = 3;

/// The rows of a catalogue's results to get ready before a tap: of the top few, those not kept already. Only
/// catalogues whose sound is a match on YouTube; lists are not songs.
fn to_resolve<'a>(sv: Service, hits: &'a [Hit], dir: &std::path::Path) -> Vec<&'a Hit> {
    if !matches!(sv, Service::Deezer | Service::AppleMusic | Service::Tidal | Service::Beatport) {
        return Vec::new();
    }
    let song = |h: &&Hit| !h.id.starts_with(crate::spotify::LIST) && kept(dir, &h.id).is_none();
    hits.iter().take(RESOLVE).filter(song).collect()
}

/// Songs got ready on a finger's touch at once.
const TOUCH_READY: usize = 2;

/// Bytes counted against the budget for the asks of a song got ahead besides its front: its match and its link.
const ASKED_BYTES: u64 = 50_000;

/// Whether a row's song is one to get ready before a tap: a YouTube video, or a catalogue's track played by its
/// match there, not kept already. Tidal signed in plays its own files.
fn readies(sv: Service, h: &Hit, dir: &std::path::Path, tidal: bool) -> bool {
    let matched =
        matches!(sv, Service::Deezer | Service::AppleMusic | Service::Beatport) || (sv == Service::Tidal && !tidal);
    (sv == Service::YouTube || matched || own_link(sv))
        && !h.id.starts_with(crate::spotify::LIST)
        && kept(dir, &h.id).is_none()
}

/// Whether a source's own file link and front are got ahead of a tap by the source itself.
fn own_link(sv: Service) -> bool {
    matches!(
        sv,
        Service::SoundCloud
            | Service::Audius
            | Service::Archive
            | Service::HearThis
            | Service::Mixcloud
            | Service::Instagram
    )
}

/// Gets a source's own track's link and front ahead of a tap: the bytes got, said in the log.
fn own_ahead(c: &Arc<Clients>, sv: Service, id: &str, dir: &std::path::Path) -> u64 {
    let began = std::time::Instant::now();
    let got = match sv {
        Service::SoundCloud => c.soundcloud.ahead(id, dir),
        Service::Audius => c.audius.ahead(id, dir),
        Service::Archive => c.archive.ahead(id, dir),
        Service::HearThis => c.hearthis.ahead(id, dir),
        Service::Mixcloud => c.mixcloud.ahead(id, dir),
        Service::Instagram => c.instagram.ahead(id, dir),
        _ => Ok(0),
    };
    match got {
        Ok(front) => {
            crate::log::note(&format!(
                "{} {id}: ready before a tap, its link and {} kB of its front got in {} ms",
                sv.name(),
                front / 1000,
                began.elapsed().as_millis()
            ));
            front
        }
        Err(e) => {
            crate::log::note(&format!("{} {id}: its link not got ahead: {e}", sv.name()));
            0
        }
    }
}

/// The YouTube video a track plays from, its link got and lasting `margin` more: a catalogue's by its match.
/// None for a song kept or coming already, or one not found.
fn linked(
    c: &Arc<Clients>,
    h: &Hit,
    dir: &std::path::Path,
    sv: Service,
    margin: std::time::Duration,
) -> Option<String> {
    let video = if sv == Service::YouTube {
        h.id.clone()
    } else {
        match crate::spotify::match_of(&c.youtube, h, dir, sv.name(), &c.songs()) {
            Ok(v) => v,
            Err(e) => {
                crate::log::note(&format!("{} {}: no match got ahead: {e}", sv.name(), h.id));
                return None;
            }
        }
    };
    let v = crate::spotify::on_youtube(&video)?;
    if kept(dir, v).is_some() || sugar_net::growing::under_way(dir, v) {
        return None;
    }
    // What the clients taught the last run is read before the first link got ahead, not after it.
    sugar_net::youtube::keep_learned_in(dir);
    match sugar_net::youtube::ahead(|| c.youtube.resolve_lasting(v, margin)) {
        Ok(()) => Some(v.to_owned()),
        Err(e) => {
            crate::log::note(&format!("{} {}: its link not got ahead: {e}", sv.name(), h.id));
            None
        }
    }
}

/// Gets a track ready before a tap: a catalogue's its match on YouTube, then its file's link and its front; the
/// bytes of its front got.
fn get_ready(c: &Arc<Clients>, h: &Hit, dir: &std::path::Path, sv: Service) -> u64 {
    if own_link(sv) {
        return own_ahead(c, sv, &h.id, dir);
    }
    let began = std::time::Instant::now();
    let Some(v) = linked(c, h, dir, sv, std::time::Duration::ZERO) else { return 0 };
    // Its front too, a quarter megabyte: the tap then sounds before anything is asked.
    let front = match c.youtube.front_ahead(&v, dir) {
        Ok(front) => front,
        Err(e) => {
            crate::log::note(&format!("{} {}: matched and linked ahead, no front: {e}", sv.name(), h.id));
            return 0;
        }
    };
    crate::log::note(&format!(
        "{} {}: ready before a tap, matched, its link and {} kB of its front got in {} ms",
        sv.name(),
        h.id,
        front / 1000,
        began.elapsed().as_millis()
    ));
    front
}

/// How long the link of a song lined up must still last; those that would run out sooner are asked afresh.
const LINE_LASTS: std::time::Duration = std::time::Duration::from_secs(2 * 3600);
/// How long apart the line's songs past the next few are matched.
const LINE_MATCH_GAP: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether songs are got ahead now: not while the heat governor holds background work, nor while a deck's song is still coming.
fn gets_ahead() -> bool {
    !djsugar_engine::background::held_for_heat() && !sugar_net::youtube::loading()
}

/// How often the line is walked again for links coming near their end.
const LINE_AGAIN: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The player's line as last told, and its version, and whether a walk down it is under way.
#[derive(Debug, Default)]
struct Line {
    songs: Vec<(Hit, Service)>,
    version: u64,
    walking: bool,
}

/// The best picture for a song: its own asked large, then the record's square cover from Deezer and Apple by the
/// judged name, and only then a video's frames; each tried and why it was not taken is logged.
fn find_picture(id: &str, art: &str, artist: &str, title: &str, youtube: bool) -> Option<Vec<u8>> {
    // A song asked again, or got from another source after its first fetch was called off, keeps the picture
    // already had for its ID.
    if let Some(b) = known_picture(id) {
        crate::log::note(&format!("picture for \"{title}\": the one had already for {id}"));
        return Some(b);
    }
    let got = look_picture(id, art, artist, title, youtube);
    if let Some(b) = &got {
        know_picture(id, b);
    }
    got
}

/// The pictures had this session, by song ID, newest last.
static PICTURES: std::sync::Mutex<Vec<(String, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());
/// Pictures kept in memory at most.
const PICTURES_KEPT: usize = 16;

fn know_picture(id: &str, bytes: &[u8]) {
    if id.is_empty() {
        return;
    }
    let mut all = PICTURES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|(i, _)| i != id);
    all.push((id.to_owned(), bytes.to_vec()));
    let n = all.len();
    all.drain(..n.saturating_sub(PICTURES_KEPT));
}

/// The picture had already this session for the song `id`.
fn known_picture(id: &str) -> Option<Vec<u8>> {
    PICTURES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(i, _)| i == id)
        .map(|p| p.1.clone())
}

fn look_picture(id: &str, art: &str, artist: &str, title: &str, youtube: bool) -> Option<Vec<u8>> {
    let large = ["maxresdefault", "hq720"].map(|size| sugar_net::youtube::art(id, size));
    let small = ["sddefault", "hqdefault"].map(|size| sugar_net::youtube::art(id, size));
    // A 16:9 frame is often the cover shown small inside a blurred copy of itself: a square one is worth more.
    let at = std::time::Instant::now();
    let mut best: Option<(u32, Vec<u8>, String)> = None;
    let take = |urls: &[String], best: &mut Option<(u32, Vec<u8>, String)>| {
        for u in urls.iter().filter(|u| !u.is_empty()) {
            if best.as_ref().is_some_and(|b| b.0 >= GOOD) {
                return;
            }
            match sugar_net::http::picture(u) {
                Ok(b) if worth(&b) > best.as_ref().map_or(0, |b| b.0) => {
                    *best = Some((worth(&b), b, u.clone()));
                }
                Ok(b) => crate::log::note(&format!(
                    "picture for \"{title}\" from {u} passed over: {} bytes, {}",
                    b.len(),
                    image_size(&b).map_or("not read".to_owned(), |(w, h)| format!("{w}x{h}"))
                )),
                Err(e) => crate::log::note(&format!("picture for \"{title}\" not had from {u}: {e}")),
            }
        }
    };
    take(&once_each(vec![sugar_net::catalog::larger(art), art.to_owned()]), &mut best);
    if best.as_ref().is_none_or(|b| b.0 < GOOD) {
        take(&sugar_net::catalog::covers(artist, title), &mut best);
    }
    if youtube {
        take(&large, &mut best);
    }
    // A video with no large frame has only the smaller, barred ones: one is better than none.
    if youtube && best.is_none() {
        take(&small, &mut best);
    }
    match &best {
        Some((_, b, u)) => crate::log::note(&format!(
            "picture for \"{title}\": {} from {u} in {} ms",
            image_size(b).map_or("of unknown size".to_owned(), |(w, h)| format!("{w}x{h}")),
            at.elapsed().as_millis()
        )),
        None => crate::log::note(&format!("no picture found for \"{title}\"")),
    }
    best.map(|b| b.1)
}

/// Whether the song kept at `path` has its picture beside it, or a small one was looked for again already.
fn has_picture(path: &std::path::Path) -> bool {
    path.with_extension("tried").is_file() || std::fs::read(path.with_extension("jpg")).is_ok_and(|b| worth(&b) >= GOOD)
}

/// A song got ahead has its picture looked for while its sound comes, kept beside it once both are in.
fn picture_beside(h: &Hit, sv: Service) -> std::thread::JoinHandle<Option<Vec<u8>>> {
    let (id, art, artist, title) = (h.id.clone(), h.art.clone(), h.artist.clone(), h.title.clone());
    std::thread::spawn(move || find_picture(&id, &art, &artist, &title, sv == Service::YouTube))
}

/// Keeps `bytes` as the picture beside the song at `path` when it is better than the one kept; a song whose picture
/// was looked for again is marked, so it is not looked for each time.
fn keep_picture(path: &std::path::Path, bytes: &[u8]) {
    let to = path.with_extension("jpg");
    let was = std::fs::read(&to).map_or(0, |b| worth(&b));
    if worth(bytes) > was {
        let _ = std::fs::write(to, bytes);
    }
    if was > 0 {
        let _ = std::fs::write(path.with_extension("tried"), b"");
    }
}

/// The sound of the track `id` kept in `dir` already: its opus before its AAC, should both be there.
pub(crate) fn kept(dir: &std::path::Path, id: &str) -> Option<PathBuf> {
    let named = |ext: &&str| dir.join(format!("{id}.{ext}"));
    ["webm", "m4a", "aac", "mp3", "opus", "ogg", "flac"].iter().map(named).find(|f| f.is_file())
}

/// What was worked out for a song whose kept file `was` (moved to `moved`) gave way to `to`, its opus most often,
/// is carried over so it is not worked out again; said in one line.
pub fn carry_kept(was: &std::path::Path, moved: &std::path::Path, to: &std::path::Path) {
    let said = djsugar_engine::cache::carry(was, moved, to);
    let what = if said.is_empty() { "nothing worked out for it yet to carry".to_owned() } else { said.join(", ") };
    let name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::log::note(&format!(
        "{} now comes from {} in place of {}: {what}; its top is measured again from the new file",
        crate::video::id_of(to).unwrap_or_default(),
        name(to),
        name(was)
    ));
}

/// Songs of the line not got ahead now (the pacing full, or the phone hot): asked again when it is walked next.
static NOT_NOW: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn not_now(id: &str) {
    let mut ids = NOT_NOW.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !ids.iter().any(|i| i == id) {
        ids.push(id.to_owned());
    }
}

/// Songs got ahead of their turn this session, and when, for the line when one starts.
static GOT_AHEAD: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

fn got_ahead(id: &str, at: std::time::Instant) {
    let mut got = GOT_AHEAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    got.retain(|(g, _)| g != id);
    if got.len() >= 32 {
        got.remove(0);
    }
    got.push((id.to_owned(), at));
}

/// What a file's sound is, by its name.
fn kind_of(file: &std::path::Path) -> &'static str {
    match file.extension().and_then(|e| e.to_str()) {
        Some("webm" | "opus") => "opus at 48 kHz",
        Some("m4a") => match sugar_net::tidal::sound_in(file) {
            Some("flac") => "lossless FLAC in MP4",
            Some("alac") => "lossless ALAC",
            _ => "AAC at 44.1 kHz",
        },
        Some("aac") => "AAC at 44.1 kHz",
        Some("flac") => "lossless FLAC",
        Some("mp3") => "MP3",
        _ => "another kind",
    }
}

/// The line for a song got ahead: what, from which client, how long it took and where it stands in the line.
fn got_ahead_line(id: &str, file: &std::path::Path, place: usize, ms: u128) -> String {
    // A file of another service's is named so, as TIDAL's "tidal<id>.flac": only YouTube's clients are kept by ID.
    let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let from = sugar_net::youtube::source_of(id).unwrap_or_else(|| match stem {
        _ if stem.starts_with("tidal") => "TIDAL".into(),
        _ => format!("its file {stem}"),
    });
    format!(
        "got {id} ahead in {ms} ms, {}, from {from}, number {} in line after the one playing",
        kind_of(file),
        place + 1
    )
}

/// The line when a song got ahead starts, at `now`; None for one not got ahead this session.
fn from_ahead_line(id: &str, now: std::time::Instant) -> Option<String> {
    let mut got = GOT_AHEAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let i = got.iter().position(|(g, _)| g == id)?;
    let (_, at) = got.remove(i);
    Some(format!("{id} starts from a file got ahead {} s before its turn", now.duration_since(at).as_secs()))
}

/// What a video hunt asks: YouTube's search, behind the songs' own asks, and a video's three small frames.
#[derive(Clone)]
struct Tube {
    yt: sugar_net::youtube::YouTube,
    c: Arc<Clients>,
}

impl crate::video::hunt::Net for Tube {
    fn search(&self, words: &str) -> (std::result::Result<Vec<Hit>, String>, u64) {
        let at = std::time::Instant::now();
        if !crate::services::allows(Service::YouTube, crate::services::can::VIDEO) {
            return (Err(crate::services::UNKNOWN.into()), 0);
        }
        let hits = self.yt.search(words, None).map(|p| p.hits).map_err(|e| e.to_string());
        (hits, at.elapsed().as_millis() as u64)
    }

    fn counterpart(&self, own: &str) -> (std::result::Result<ytmusic::Counterpart, String>, u64) {
        let at = std::time::Instant::now();
        (ytmusic::counterpart(own).map_err(|e| e.to_string()), at.elapsed().as_millis() as u64)
    }

    fn uploads(&self, artist: &str) -> (std::result::Result<Vec<Hit>, String>, u64) {
        let at = std::time::Instant::now();
        (ytmusic::videos_of(artist).map_err(|e| e.to_string()), at.elapsed().as_millis() as u64)
    }

    fn moves(&self, id: &str) -> (std::result::Result<bool, String>, u64) {
        let at = std::time::Instant::now();
        let moving = || self.c.moving.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(&m) = moving().get(id) {
            let what = if m { "moves" } else { "a still" };
            crate::log::note(&format!("video {id}: {what}, as its frames showed earlier this session"));
            return (Ok(m), 0);
        }
        let read = || -> std::result::Result<f32, String> {
            let files = sugar_net::youtube::frames(id).map_err(|e| e.to_string())?;
            let greys: Option<Vec<Vec<f32>>> = files.iter().map(|f| crate::pick::grey(f)).collect();
            Ok(greys.and_then(|g| crate::pick::change(&g)).ok_or("its frames could not be read")?)
        };
        let change = match read() {
            Ok(c) => c,
            Err(e) => return (Err(e), at.elapsed().as_millis() as u64),
        };
        let m = change >= crate::pick::STILL;
        let ms = at.elapsed().as_millis() as u64;
        crate::log::note(&format!(
            "video {id}: {} by its three frames, which differ by {change:.1} at most (under {:.1} is a still), in \
             {ms} ms",
            if m { "moves" } else { "a still" },
            crate::pick::STILL,
        ));
        moving().insert(id.to_owned(), m);
        (Ok(m), ms)
    }
}

/// Looks for the music video of a song lined up, its sound in `file`, while videos are shown: which video it
/// is, the playlist it comes by and its sound's onsets are kept, so it shows soon after the song comes.
fn look_ahead(c: &Clients, fetch: &crate::video::Fetch, file: &std::path::Path, hit: &Hit) {
    if !c.videos_on.load(std::sync::atomic::Ordering::Relaxed) || !first_look(&hit.id) {
        return;
    }
    let at = std::time::Instant::now();
    let ask = crate::video::Ask {
        id: crate::video::id_of(file),
        artist: hit.artist.clone(),
        title: hit.title.clone(),
        secs: hit.seconds,
        dir: crate::video::dir(),
        lines: crate::video::QUICK,
        smooth: false,
        off: Arc::default(),
        later: None,
    };
    let found = fetch(&ask).map_or_else(|| "none".to_owned(), |g| g.id);
    let ms = at.elapsed().as_millis();
    crate::log::note(&format!("video for {}: looked for ahead of its song in {ms} ms: {found}", hit.id));
}

/// The songs whose video was looked for ahead this session: each line walk asked again for every song lined up
/// (the log's 49 looks for 19 songs, 1.1 to 4.6 s each), though the first look's find is kept.
static LOOKED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Whether song `id`'s video is looked for ahead now: the first time this session only.
fn first_look(id: &str) -> bool {
    let mut all = LOOKED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if all.iter().any(|i| i == id) {
        return false;
    }
    all.push(id.to_owned());
    true
}

/// The width and height of a JPEG or PNG from its header alone; others by their shorter side, taken as square.
pub(crate) fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    let be = |at: usize, n: usize| b.get(at..at + n).map(|s| s.iter().fold(0u32, |v, &x| v << 8 | u32::from(x)));
    if b.starts_with(b"\x89PNG") {
        return Some((be(16, 4)?, be(20, 4)?));
    }
    if b.starts_with(&[0xff, 0xd8]) {
        let mut at = 2;
        while at + 9 < b.len() {
            if b[at] != 0xff {
                return None;
            }
            let kind = b[at + 1];
            // Start-of-frame markers, except those that are not frames: DHT, JPG and DAC.
            if (0xc0..=0xcf).contains(&kind) && !matches!(kind, 0xc4 | 0xc8 | 0xcc) {
                return Some((be(at + 7, 2)?, be(at + 5, 2)?));
            }
            at += 2 + be(at + 2, 2)? as usize;
        }
        return None;
    }
    djsugar_engine::cover::side(b).map(|s| (s, s))
}

/// The picture's addresses without a repeat: a larger form that is the address itself is asked once, not twice.
fn once_each(mut urls: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    urls.retain(|u| seen.insert(u.clone()));
    urls
}

/// What a picture is worth as a cover: its shorter side when it is about square, a third of that when it is
/// a wide video frame, whose middle square is often the cover inside a blurred copy of itself.
pub(crate) fn worth(b: &[u8]) -> u32 {
    match image_size(b) {
        Some((w, h)) if u64::from(w.max(h)) * 100 <= u64::from(w.min(h)) * 115 => w.min(h),
        Some((w, h)) => w.min(h) / 3,
        None => 0,
    }
}

/// Spotify's sign-in page. On a phone it is shown over the app, which reads the way back to the app from it:
/// in the browser the app may be closed by the system before the page sends it back, and the sign-in is lost.
#[cfg(target_os = "android")]
fn spotify_page(url: &str, answer: &std::path::Path) {
    let _ = std::fs::remove_file(answer);
    if !crate::signin::follow(url, "http://127.0.0.1:5588/login", answer) {
        crate::open::open(url);
        return;
    }
    let answer = answer.to_path_buf();
    std::thread::spawn(move || match crate::signin::wait(&answer, &std::sync::atomic::AtomicBool::new(false)) {
        Some(to) if !to.is_empty() => djsugar_spotify::login_redirect(&to),
        _ => djsugar_spotify::cancel_login(),
    });
}

#[cfg(not(target_os = "android"))]
fn spotify_page(url: &str, _: &std::path::Path) {
    crate::open::open(url);
}

/// Whether a file a fallback source gave runs as long as the track. Where the file's length cannot be read
/// from its headers, the length the source gave must fit instead; with neither known it is refused.
fn right_file(file: &std::path::Path, found: &Hit, hit: &Hit) -> bool {
    if hit.seconds == 0 {
        return true;
    }
    match sugar_decode::seconds(file) {
        Some(s) => (s - f64::from(hit.seconds)).abs() <= f64::from(crate::pick::SAME_LENGTH),
        None => found.seconds > 0 && found.seconds.abs_diff(hit.seconds) <= crate::pick::SAME_LENGTH,
    }
}

/// Whether the playing page offers the Instagram sign-in: once a session at most, for a while.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ask {
    Never,
    Wanted,
    Shown(std::time::Instant),
    Done,
}

static INSTAGRAM_ASK: std::sync::Mutex<Ask> = std::sync::Mutex::new(Ask::Never);

/// How long the playing page offers the Instagram sign-in once it first shows it.
const ASK_FOR: std::time::Duration = std::time::Duration::from_secs(20);

/// The owner's notice that Instagram wants the account confirmed: once a launch at most, for a while.
static CONFIRM_ASK: std::sync::Mutex<Ask> = std::sync::Mutex::new(Ask::Never);

/// What the playing page is to offer of Instagram's sign-in now, if anything: the notice that Instagram wants the
/// account confirmed before the offer to sign in. The first time either is asked starts its while.
pub fn ask_instagram() -> Option<&'static str> {
    if sugar_net::instagram::wants_confirming() {
        sugar_net::instagram::confirm_asked();
        crate::log::note("the playing page asks the owner to confirm the Instagram account");
        *CONFIRM_ASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Ask::Wanted;
    }
    if shown(&CONFIRM_ASK) {
        return Some("Instagram wants you to confirm your account");
    }
    shown(&INSTAGRAM_ASK).then_some("Instagram may have this song: sign in")
}

fn shown(ask: &std::sync::Mutex<Ask>) -> bool {
    let mut ask = ask.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match *ask {
        Ask::Wanted => *ask = Ask::Shown(std::time::Instant::now()),
        Ask::Shown(at) if at.elapsed() > ASK_FOR => *ask = Ask::Done,
        _ => {}
    }
    matches!(*ask, Ask::Shown(_))
}

/// Makes the offer wanted, as a song gone without its own source does.
#[cfg(test)]
pub fn want_instagram() {
    *INSTAGRAM_ASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Ask::Wanted;
}

/// Makes the notice wanted, as Instagram refusing the account after its refresh does.
#[cfg(test)]
pub fn want_confirming() {
    *CONFIRM_ASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Ask::Wanted;
}

/// The offer or notice was taken or is over: neither is made again this session.
pub fn instagram_asked() {
    for ask in [&INSTAGRAM_ASK, &CONFIRM_ASK] {
        *ask.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Ask::Done;
    }
}

/// Says once a launch that a source wants the owner signed in, as it then answers nothing while asked.
fn signed_out_note(sv: Service, why: &sugar_net::Error) {
    static SAID: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let sign_in = matches!(why, sugar_net::Error::Refused(w) if w.to_lowercase().contains("sign in"));
    let mut said = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if sign_in && *said & (1 << sv.at()) == 0 {
        *said |= 1 << sv.at();
        crate::log::note(&format!("{} is not signed in, so it is asked for no song until it is", sv.name()));
    }
}

/// Whether a downloaded sound is the track: it runs as long, to the few seconds, as the track should. Taken
/// as right when either length is unknown.
fn right(file: &std::path::Path, hit: &Hit) -> bool {
    hit.seconds == 0 || sugar_decode::seconds(file).is_none_or(|s| (s - f64::from(hit.seconds)).abs() <= 4.0)
}

/// The TIDAL tracks whose files are being given what TIDAL says of them, each held while it is.
static TAGGING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

struct Tagging(String);

impl Tagging {
    /// Holds `id` for its tags, none when another ask already does.
    fn claim(id: &str) -> Option<Self> {
        let mut held = TAGGING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if held.iter().any(|t| t == id) {
            return None;
        }
        held.push(id.to_owned());
        Some(Self(id.to_owned()))
    }
}

impl Drop for Tagging {
    fn drop(&mut self) {
        TAGGING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|t| *t != self.0);
    }
}

/// Where the file a track was found as elsewhere is remembered.
fn elsewhere_note(sv: Service, hit: &Hit, dir: &std::path::Path) -> PathBuf {
    let stem = format!("{}-{}", sv.name().to_ascii_lowercase().replace(' ', ""), hit.id);
    // Notes from before TIDAL's match checked title and artist may point at another song: dropped, asked again.
    let _ = std::fs::remove_file(dir.join(format!("{stem}.elsewhere.txt")));
    dir.join(format!("{stem}.elsewhere2.txt"))
}

/// Drops a wrong sound, and the match that led to it, so neither is played or chosen again.
fn forget(file: &std::path::Path, sv: Service, hit: &Hit, dir: &std::path::Path) {
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(elsewhere_note(sv, hit, dir));
    let _ = std::fs::remove_file(dir.join(format!(
        "{}-{}.match.txt",
        sv.name().to_ascii_lowercase().replace(' ', ""),
        hit.id
    )));
}

/// The download under way of a track's sound: its own file, or for a track a catalogue names, the file of its
/// match, written under the match's name (the video's id), as [`crate::spotify::matched`] remembers it.
fn under_way(dir: &std::path::Path, sv: Service, id: &str) -> Option<Arc<sugar_net::growing::Growing>> {
    sugar_net::growing::named(dir, &own_stem(sv, id))
        .or_else(|| streamed_stem(sv, id).and_then(|s| sugar_net::growing::named(dir, &s)))
        .or_else(|| crate::spotify::matched_stem(dir, sv.name(), id).and_then(|v| sugar_net::growing::named(dir, &v)))
}

/// The files another source's sound of a song is fetched to, by service and ID: TIDAL's of a catalogue's song.
static STREAMED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Whether the song `id` lined up as YouTube's is TIDAL's own track, as its radio lines them up: all digits.
fn tidal_own(sv: Service, id: &str) -> bool {
    sv == Service::YouTube && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

/// The source a song is said to be of in the log: TIDAL for its radio's tracks lined up as YouTube's.
fn kind_name(sv: Service, id: &str) -> &'static str {
    if tidal_own(sv, id) { "TIDAL" } else { sv.name() }
}

/// Says the song `id` of `sv` is fetched to the file named `stem`.
fn streamed_as(sv: Service, id: &str, stem: &str) {
    let key = format!("{} {id}", sv.name());
    let mut all = STREAMED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|(k, _)| *k != key);
    if all.len() >= 256 {
        all.remove(0);
    }
    all.push((key, stem.to_owned()));
}

fn streamed_stem(sv: Service, id: &str) -> Option<String> {
    let key = format!("{} {id}", sv.name());
    let all = STREAMED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    all.iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone())
}

/// The name, without its ending, under which a source writes a track's file while it downloads.
fn own_stem(sv: Service, id: &str) -> String {
    let before = match sv {
        Service::Audiomack => "am-",
        Service::Instagram => "ig-",
        Service::Archive => "ia-",
        Service::Panik => "panik-",
        Service::Vk => "vk-",
        _ => "",
    };
    format!("{before}{id}")
}

/// The most pages of one list followed, so a service that keeps answering never holds a worker for good.
const LIST_PAGES: usize = 1000;

/// A whole list, page after page until the service says there is no more: an empty page that still names a
/// next one is gone on from, a failed page is asked once more, and a token given twice ends it. Logs once how
/// it ended. `None` only when not even the first page came.
fn every_page(
    name: &str,
    mut ask: impl FnMut(Option<&str>) -> Result<Page>,
    sink: &mut dyn FnMut(Vec<Hit>) -> bool,
) -> Option<Vec<Hit>> {
    let start = std::time::Instant::now();
    let (mut hits, mut more, mut pages): (Vec<Hit>, Option<String>, usize) = (Vec::new(), None, 0);
    let mut seen = std::collections::HashSet::new();
    let mut tokens = std::collections::HashSet::new();
    let why = loop {
        let page = match ask(more.as_deref()).or_else(|_| ask(more.as_deref())) {
            Ok(p) => p,
            Err(e) if pages == 0 => {
                crate::log::note(&format!("list {name}: the first page failed: {e}"));
                return None;
            }
            // Not the whole list: the rows shown stay, and the list kept from the last look is not cut to them.
            Err(e) => {
                let ms = start.elapsed().as_millis();
                crate::log::note(&format!(
                    "list {name}: {} rows, page {} failed twice in {ms} ms: {e}",
                    hits.len(),
                    pages + 1
                ));
                return None;
            }
        };
        pages += 1;
        let new: Vec<Hit> = page.hits.into_iter().filter(|h| seen.insert(h.id.clone())).collect();
        hits.extend(new.iter().cloned());
        // The first page is handed on even when empty, so the page's old rows give way to this answer.
        if (pages == 1 || !new.is_empty()) && !sink(new) {
            break "the page was left".into();
        }
        match page.more {
            None => {
                let ms = start.elapsed().as_millis();
                crate::log::note(&format!("list {name}: all {} rows here after {pages} pages in {ms} ms", hits.len()));
                return Some(hits);
            }
            Some(t) if !tokens.insert(t.clone()) => break "the service gave the same next page twice".into(),
            Some(_) if pages >= LIST_PAGES => break format!("{LIST_PAGES} pages is the most followed"),
            Some(t) => more = Some(t),
        }
    };
    let ms = start.elapsed().as_millis();
    crate::log::note(&format!("list {name}: {} rows, stopped after {pages} pages in {ms} ms: {why}", hits.len()));
    Some(hits)
}

#[cfg(test)]
mod tests {
    /// The log's video for 524473460 looked for ahead 12 times in a session: once.
    #[test]
    fn a_songs_video_is_looked_for_ahead_once_a_session() {
        assert!(super::first_look("look-once-1"));
        assert!(!super::first_look("look-once-1"));
        assert!(super::first_look("look-once-2"));
    }

    /// A song asked again while a fetch of it is under way waits for that one: one fetch an ID.
    #[test]
    fn one_fetch_per_id_a_second_ask_waits_for_the_first() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = std::path::Path::new("/one-fetch-per-id-test");
        let stop = AtomicBool::new(false);
        assert!(super::wait_turn(dir, "YbZb5aXthv0", &stop, std::time::Duration::from_secs(5)), "none under way");
        let first = sugar_net::growing::fetching(dir, "YbZb5aXthv0");
        let ends = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(first);
        });
        let at = std::time::Instant::now();
        assert!(super::wait_turn(dir, "YbZb5aXthv0", &stop, std::time::Duration::from_secs(5)));
        assert!(at.elapsed() >= std::time::Duration::from_millis(100), "waited for the first fetch to end");
        assert!(!super::waited_on("YbZb5aXthv0"));
        ends.join().unwrap();
        // Called off while it waits, it starts nothing.
        let _held = sugar_net::growing::fetching(dir, "other-id");
        stop.store(true, Ordering::Relaxed);
        assert!(!super::wait_turn(dir, "other-id", &stop, std::time::Duration::from_secs(5)));
    }

    /// A fetch called off waits for the paths it started and takes the file one brought.
    #[test]
    fn a_called_off_fetch_takes_what_its_paths_still_bring() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send((false, Err(sugar_net::Error::Stopped))).unwrap();
        tx.send((true, Ok(std::path::PathBuf::from("/c/am.m4a")))).unwrap();
        let r = super::settle(&rx, 2, Err(sugar_net::Error::Stopped));
        assert_eq!(r.ok(), Some(std::path::PathBuf::from("/c/am.m4a")));
    }

    /// The picture got for a YouTube ID stays the song's when its sound comes from another source or it is asked
    /// again: it is not lost, nor looked for on the net again.
    #[test]
    fn picture_kept_across_a_source_swap() {
        // A 720x720 JPEG's header, as the video's picture was.
        let mut jpg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 17, 8];
        jpg.extend(720u16.to_be_bytes());
        jpg.extend(720u16.to_be_bytes());
        jpg.extend([3, 0, 0, 0, 0]);
        super::know_picture("umi-zoomi-test", &jpg);
        assert_eq!(super::find_picture("umi-zoomi-test", "", "GRINDO", "UMI ZOOMI", true), Some(jpg.clone()));
        let dir = std::env::temp_dir().join(format!("djsugar-pic-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (came, own) = (dir.join("am-9.m4a"), dir.join("umi-zoomi-test.jpg"));
        let bytes = super::known_picture("umi-zoomi-test").unwrap();
        super::keep_picture(&came, &bytes);
        super::keep_picture(&own, &bytes);
        assert_eq!(std::fs::read(came.with_extension("jpg")).unwrap(), jpg);
        assert_eq!(std::fs::read(&own).unwrap(), jpg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_load_with_nothing_in_for_8_s_is_asked_again_once() {
        let s = std::time::Duration::from_secs;
        assert!(!super::stalled(s(7), false));
        assert!(super::stalled(s(8), false));
        assert!(!super::stalled(s(30), true), "asked again once a load");
    }

    /// A catalogue's track plays from the front of its match's download, found by the match the matcher keeps.
    #[test]
    fn a_catalogue_track_plays_from_the_front_of_its_match() {
        use std::sync::Arc;
        let dir = std::env::temp_dir().join(format!("djsugar-match-front-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (sv, id, video) = (super::Service::AppleMusic, "6845236404", "_JSr8AZD4HE");
        assert!(super::under_way(&dir, sv, id).is_none(), "nothing under way yet");
        std::fs::write(dir.join(format!("applemusic-{id}.judged.txt")), video).unwrap();
        let g = sugar_net::growing::Growing::new(dir.join("v.part"), dir.join(format!("{video}.m4a")), 100, 100);
        let _guard = sugar_net::growing::start(Arc::new(g));
        let found = super::under_way(&dir, sv, id).map(|g| g.to.clone());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found, Some(dir.join(format!("{video}.m4a"))));
    }

    #[test]
    fn another_source_is_asked_again_in_latin_when_the_native_name_finds_nothing_right() {
        let hit = |id: &str, title: &str, artist: &str| Hit {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            seconds: 220,
            ..Hit::default()
        };
        let want = hit("t", "Искала", "Земфира");
        let wrong = hit("x", "Другая", "Кто-то");
        let mut asked = None;
        let got = super::again_in_latin(Ok::<_, ()>(vec![wrong.clone()]), "Земфира Искала", &want, |w| {
            asked = Some(w.to_owned());
            Ok(vec![hit("v", "Iskala", "Zemfira"), wrong.clone()])
        });
        assert_eq!(asked.as_deref(), Some("Zemfira Iskala"));
        let got = got.unwrap();
        assert_eq!(got.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["x", "v"]);
        assert!(crate::pick::judge(&got[1], &want).is_ok(), "judged in Latin on both sides");
        let latin = super::again_in_latin(Ok::<_, ()>(vec![]), "Zemfira Iskala", &want, |_| panic!("asked again"));
        assert!(latin.unwrap().is_empty(), "a Latin name is not asked twice");
        let right = vec![hit("r", "Искала", "Земфира")];
        let kept =
            super::again_in_latin(Ok::<_, ()>(right), "Земфира Искала", &want, |_| panic!("asked again"));
        assert_eq!(kept.unwrap().len(), 1, "a right native find is not asked again");
    }

    fn rows(page: usize, n: usize) -> Vec<Hit> {
        (0..n).map(|i| Hit { id: format!("{page}-{i}"), ..Hit::default() }).collect()
    }

    #[test]
    fn an_account_list_is_followed_to_its_last_page() {
        // Seven pages of 100, the third empty but going on, the fifth failing once.
        let mut failed = false;
        let got = every_page(
            "made up",
            |more| {
                let n: usize = more.map_or(0, |t| t.parse().unwrap());
                if n == 4 && !failed {
                    failed = true;
                    return Err(sugar_net::Error::Status(503));
                }
                let hits = if n == 2 { Vec::new() } else { rows(n, 100) };
                Ok(Page { hits, more: (n < 6).then(|| (n + 1).to_string()) })
            },
            &mut |_| true,
        )
        .unwrap();
        assert_eq!(got.len(), 600);
        assert!(got.iter().any(|h| h.id == "6-99"));
    }

    #[test]
    fn an_account_list_hands_each_page_on_as_it_comes_and_stops_when_left() {
        let page = |more: Option<&str>| {
            let n: usize = more.map_or(0, |t| t.parse().unwrap());
            Ok(Page { hits: rows(n, 100), more: (n < 6).then(|| (n + 1).to_string()) })
        };
        let mut sizes = Vec::new();
        every_page("made up", page, &mut |rows| {
            sizes.push(rows.len());
            true
        });
        assert_eq!(sizes, [100; 7], "seven pages, each handed on by itself");
        let asked = std::cell::Cell::new(0);
        let got = every_page(
            "left",
            |more| {
                asked.set(asked.get() + 1);
                page(more)
            },
            &mut |_| asked.get() < 2,
        );
        assert_eq!((asked.get(), got.map(|g| g.len())), (2, Some(200)), "no page is asked after the list is left");
    }

    #[test]
    fn the_search_kept_apart_leaves_the_search_page_as_it_was() {
        let hit = |id: &str| Hit { id: id.into(), title: id.into(), ..Default::default() };
        let ids = |h: &[Hit]| h.iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        let mut hub = Hub::new(std::env::temp_dir().join("djsugar-no-cache"));
        hub.hits = vec![hit("shown")];
        hub.apart.asked = "lanterns".into();
        let tier = sugar_net::tidal::Tier::Lossless;
        let sung = merge_apart(&hub.apart.merged, "lanterns", Service::Deezer, vec![hit("sung")], tier);
        hub.tx.send(Reply::Apart(sung, 0)).unwrap();
        hub.tx.send(Reply::Apart(vec![(hit("old"), Service::Deezer)], 7)).unwrap();
        hub.poll();
        assert_eq!(ids(&hub.hits), ["shown"], "the search page keeps its rows");
        assert_eq!(ids(&hub.apart.hits), ["sung"], "the old round's answer is dropped");
        assert_eq!(hub.apart.from, [Service::Deezer], "each row keeps the service it plays from");
    }

    #[test]
    fn instagram_sign_in_first_says_to_use_a_spare_account() {
        let mut hub = Hub::new(std::env::temp_dir().join("djsugar-no-cache"));
        hub.service = Service::Instagram;
        hub.sign_in();
        assert_eq!((hub.status.as_str(), hub.signing), (INSTAGRAM_SPARE, None), "the page waits for a second tap");
    }

    #[test]
    fn a_sign_in_as_another_account_is_told_once() {
        let mut hub = Hub::new(std::env::temp_dir().join("djsugar-no-cache"));
        hub.accounts[Service::Instagram.at()] = Some("ann".into());
        hub.signing = Some(Service::Instagram);
        hub.tx.send(Reply::Account(Service::Instagram, Ok("bob".into()), hub.signs)).unwrap();
        hub.poll();
        assert_eq!(hub.switched, [Service::Instagram]);
        assert!(std::mem::take(&mut hub.instagram_again), "signed in, the playing song's lyrics are asked again");
        hub.switched.clear();
        hub.signing = Some(Service::Instagram);
        hub.tx.send(Reply::Account(Service::Instagram, Ok("bob".into()), hub.signs)).unwrap();
        hub.poll();
        assert!(hub.switched.is_empty(), "the same account keeps its lists");
    }

    #[test]
    fn the_notice_to_confirm_instagram_shows_once_and_goes_with_a_tap() {
        want_confirming();
        assert_eq!(ask_instagram(), Some("Instagram wants you to confirm your account"));
        assert_eq!(ask_instagram(), Some("Instagram wants you to confirm your account"), "it stays a while");
        instagram_asked();
        assert_eq!(ask_instagram(), None, "tapped, it is not shown again this launch");
    }

    #[test]
    fn a_failed_next_page_keeps_its_token_for_the_next_reach() {
        let mut hub = Hub::new(std::env::temp_dir().join("djsugar-no-cache"));
        hub.more = Some("page 2".into());
        assert_eq!(hub.next_token().as_deref(), Some("page 2"));
        assert_eq!(hub.next_token(), None, "one ask at a time");
        hub.tx.send(Reply::Failed(None, "down".into())).unwrap();
        hub.poll();
        assert_eq!(hub.next_token().as_deref(), Some("page 2"));
    }

    #[test]
    fn an_account_list_ends_when_a_token_comes_twice_or_no_first_page() {
        let got =
            every_page("loop", |_| Ok(Page { hits: rows(0, 3), more: Some("same".into()) }), &mut |_| true).unwrap();
        assert_eq!(got.len(), 3);
        assert!(every_page("down", |_| Err(sugar_net::Error::Status(500)), &mut |_| true).is_none());
        let broke = |more: Option<&str>| match more {
            None => Ok(Page { hits: rows(0, 100), more: Some("2".into()) }),
            Some(_) => Err(sugar_net::Error::Status(500)),
        };
        assert!(every_page("broke", broke, &mut |_| true).is_none(), "a list cut short is not given as whole");
    }

    use super::*;

    #[test]
    fn a_deck_finds_a_prefixed_download_by_its_own_name() {
        assert_eq!(own_stem(Service::Audiomack, "104575524"), "am-104575524");
        assert_eq!(own_stem(Service::YouTube, "JP2kVv1hABw"), "JP2kVv1hABw");
    }

    #[test]
    fn a_picture_address_is_asked_once() {
        let u = "https://f4.bcbits.com/img/1_3.jpg".to_owned();
        assert_eq!(once_each(vec![u.clone(), u.clone()]), vec![u.clone()]);
        let big = "https://f4.bcbits.com/img/1_10.jpg".to_owned();
        assert_eq!(once_each(vec![big.clone(), u.clone()]), vec![big, u]);
    }

    #[test]
    fn the_next_few_lined_up_are_got_ahead_once() {
        let hit = |id: &str| sugar_net::Hit { id: id.into(), ..sugar_net::Hit::default() };
        let dir = std::env::temp_dir().join(format!("ahead-{}", std::process::id()));
        let ids = |v: Vec<&sugar_net::Hit>| v.iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        let next = [hit("a"), hit(&format!("{}x", crate::spotify::LIST)), hit("c"), hit("d")];
        let mut done = std::collections::HashSet::new();
        assert_eq!(ids(super::ahead(&next, &done, &dir)), ["a", "c"]);
        done.insert("a".to_owned());
        assert_eq!(ids(super::ahead(&next, &done, &dir)), ["c", "d"]);
        done.insert("c".to_owned());
        done.insert("d".to_owned());
        assert!(super::ahead(&next, &done, &dir).is_empty());
    }

    #[test]
    fn a_catalogues_top_rows_are_got_ready_before_a_tap() {
        let hit = |id: &str| sugar_net::Hit { id: id.into(), ..sugar_net::Hit::default() };
        let dir = std::env::temp_dir().join(format!("resolve-ahead-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.m4a"), b"x").unwrap();
        let hits = [hit("a"), hit("b"), hit("c"), hit("d"), hit("e")];
        let ids = |v: Vec<&sugar_net::Hit>| v.iter().map(|h| h.id.clone()).collect::<Vec<_>>();
        // Only the top rows, those kept already passed over: a search never sets off more than a few asks.
        assert_eq!(ids(super::to_resolve(super::Service::Deezer, &hits, &dir)), ["a", "c"]);
        assert_eq!(ids(super::to_resolve(super::Service::AppleMusic, &hits, &dir)), ["a", "c"]);
        // A service with its own sound has nothing to match.
        assert!(super::to_resolve(super::Service::YouTube, &hits, &dir).is_empty());
        assert!(super::to_resolve(super::Service::SoundCloud, &hits, &dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn songs_kept_from_before_are_passed_over_for_the_next_not_kept() {
        let hit = |id: &str| sugar_net::Hit { id: id.into(), ..sugar_net::Hit::default() };
        let dir = std::env::temp_dir().join(format!("kept-ahead-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.webm"), b"x").unwrap();
        std::fs::write(dir.join("b.m4a"), b"x").unwrap();
        let next = [hit("a"), hit("b"), hit("vip"), hit("e"), hit("f")];
        let got = super::ahead(&next, &std::collections::HashSet::new(), &dir);
        assert_eq!(got.iter().map(|h| &*h.id).collect::<Vec<_>>(), ["vip", "e"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    use super::{RECENT, remembered};

    #[test]
    fn a_search_moves_to_the_front_once_and_the_oldest_falls_off() {
        let kept = remembered(&["house".into(), "Techno".into()], "techno");
        assert_eq!(kept, ["techno", "house"]);
        let many: Vec<String> = (0..RECENT).map(|n| n.to_string()).collect();
        let kept = remembered(&many, "new");
        assert_eq!(kept.len(), RECENT);
        assert_eq!(kept[0], "new");
        assert!(!kept.contains(&(RECENT - 1).to_string()));
    }

    #[test]
    fn a_square_cover_is_worth_more_than_a_wide_frame_of_it() {
        let png = |w: u32, h: u32| {
            let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            b.extend(w.to_be_bytes());
            b.extend(h.to_be_bytes());
            b
        };
        let jpeg = |w: u16, h: u16| {
            let mut b = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 17, 8];
            b.extend(h.to_be_bytes());
            b.extend(w.to_be_bytes());
            b.extend([3, 0, 0, 0, 0]);
            b
        };
        assert_eq!(super::image_size(&jpeg(1280, 720)), Some((1280, 720)));
        assert_eq!(super::image_size(&png(600, 600)), Some((600, 600)));
        assert!(super::worth(&png(500, 500)) > super::worth(&jpeg(1280, 720)), "a cover beats a 16:9 frame");
        assert!(super::worth(&jpeg(1000, 1000)) > super::worth(&png(600, 600)), "the larger square wins");
        assert!(super::worth(&jpeg(320, 180)) < super::worth(&png(300, 300)));
        // A header from the net may claim any size: a long strip must not pass for a square by wrapping round.
        assert_eq!(super::worth(&png(42_949_673, 999)), 333);
    }
}

#[cfg(test)]
mod panik_tests {
    use super::*;

    #[test]
    fn a_loose_search_follows_the_pages_that_bring_songs_up_to_three() {
        let hit =
            |n: usize, a: &str| Hit { id: n.to_string(), title: "T".into(), artist: a.into(), ..Default::default() };
        let mut asked = Vec::new();
        let pages = |asked: &mut Vec<Option<String>>, more: Option<&str>, other: usize| {
            asked.push(more.map(str::to_owned));
            let n: usize = more.and_then(|m| m.parse().ok()).unwrap_or(1);
            let who = if n == other { "Someone Else" } else { "Konstantinos Argyros" };
            Ok((vec![hit(n, who), hit(n * 10, "Nobody")], Some((n + 1).to_string())))
        };
        let kept = panik_loose("Argyros", |m| pages(&mut asked, m, 0)).unwrap();
        assert_eq!(kept.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        assert_eq!(asked.len(), 3, "three pages at most");
        asked.clear();
        let kept = panik_loose("Argyros", |m| pages(&mut asked, m, 2)).unwrap();
        assert_eq!(kept.len(), 1, "a page with none of theirs ends it");
        assert_eq!(asked.len(), 2);
    }

    #[test]
    fn an_artist_and_title_search_keeps_the_label_songs_that_hold_every_word() {
        // What the site gave for "Mi Milas", cut to three songs.
        let hit = |t: &str, a: &str| Hit { title: t.into(), artist: a.into(), ..Default::default() };
        let found = vec![hit("Mi Milas", "Anastasia"), hit("Mi Milas", "Other Singer"), hit("To Dikio", "Anastasia")];
        let kept = panik_named("Anastasia Mi Milas", found);
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].artist.as_str(), kept[0].title.as_str()), ("Anastasia", "Mi Milas"));
    }

    #[test]
    #[ignore = "asks the label's site"]
    fn the_label_answers_its_artists_in_either_spelling_and_nothing_for_others() {
        let p = sugar_net::panik::Panik;
        for q in [
            "Josephine",
            "Anastasia Mi Milas",
            "Konstantinos Argiros",
            "Konstantinos Argyros",
            "Argyros",
            "Κωνσταντίνος Αργυρός",
            "Aphex Twin",
        ] {
            let at = std::time::Instant::now();
            let page = panik_search(&p, q, None).unwrap();
            let first = page.hits.first().map(|h| format!("{} - {}", h.artist, h.title)).unwrap_or_default();
            eprintln!("{q}: {} songs in {} ms, first {first}", page.hits.len(), at.elapsed().as_millis());
        }
    }
}

#[cfg(test)]
mod spelled {
    use super::*;

    #[test]
    fn a_search_in_latin_letters_adds_only_rows_not_found_natively() {
        let hit = |id: &str| Hit { id: id.into(), ..Default::default() };
        let ids = |hits: Vec<Hit>| hits.into_iter().map(|h| h.id).collect::<Vec<_>>();
        assert_eq!(ids(merged(vec![hit("a"), hit("b")], vec![hit("b"), hit("c")])), ["a", "b", "c"]);
    }

    #[test]
    fn a_song_got_ahead_plays_its_opus_and_says_so_once_when_it_starts() {
        let dir = std::env::temp_dir().join(format!("kept-opus-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("song_______.m4a"), b"a").unwrap();
        std::fs::write(dir.join("song_______.webm"), b"o").unwrap();
        let got = super::kept(&dir, "song_______");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got.unwrap().extension().unwrap(), "webm");
        let at = std::time::Instant::now();
        super::got_ahead("ahead_one__", at);
        let line = super::from_ahead_line("ahead_one__", at + std::time::Duration::from_secs(95)).unwrap();
        assert_eq!(line, "ahead_one__ starts from a file got ahead 95 s before its turn");
        assert!(super::from_ahead_line("ahead_one__", at).is_none());
        let line = super::got_ahead_line("ahead_two__", std::path::Path::new("x/ahead_two__.webm"), 1, 900);
        assert!(line.starts_with("got ahead_two__ ahead in 900 ms, opus at 48 kHz, from "), "{line}");
        assert!(line.ends_with("number 2 in line after the one playing"), "{line}");
    }
}
