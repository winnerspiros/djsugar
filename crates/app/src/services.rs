//! Every streaming service as a module: what it gives, how it is signed in to, which hosts it asks, and whether
//! the DJ has hidden it. A hidden service is gone from the whole app: its tabs, rows, sound, videos, lyrics, tags,
//! suggestions, Flow and Prepare, and its background asks.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::hub::Service;

/// What a service can give, as bits of [`Spec::gives`].
pub mod can {
    pub const SEARCH: u32 = 1;
    /// Its own whole songs.
    pub const AUDIO: u32 = 1 << 1;
    /// Songs named by it, played from their match on another service.
    pub const MATCHED: u32 = 1 << 2;
    pub const VIDEO: u32 = 1 << 3;
    /// Songs like another, for suggestions and the player's radio.
    pub const RADIO: u32 = 1 << 4;
    pub const CHARTS: u32 = 1 << 5;
    pub const LYRICS: u32 = 1 << 6;
    /// An account's liked songs and playlists.
    pub const LISTS: u32 = 1 << 7;
    /// Whole DJ mixes with their tracklists.
    pub const MIXES: u32 = 1 << 8;
    pub const ART: u32 = 1 << 9;
}

/// How a service is signed in to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Login {
    /// It has no account to sign in to.
    None,
    /// It works without one; signing in adds the account's lists or better sound.
    Optional,
    /// Nothing of its own works without one.
    Required,
}

/// One service as a module.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub service: Service,
    /// The saved name, which never changes.
    pub key: &'static str,
    pub gives: u32,
    pub login: Login,
    /// The hosts its asks go to; a name also covers its subdomains.
    pub hosts: &'static [&'static str],
    /// Where a licence or a credit must be shown beside its songs.
    pub terms: &'static str,
}

use can::*;

pub const SPECS: [Spec; Service::ALL.len()] = [
    Spec {
        service: Service::YouTube,
        key: "youtube",
        gives: SEARCH | AUDIO | VIDEO | RADIO | CHARTS | LYRICS | LISTS | ART,
        login: Login::Optional,
        hosts: &[
            "youtube.com",
            "youtu.be",
            "googlevideo.com",
            "ytimg.com",
            "youtubei.googleapis.com",
            "jnn-pa.googleapis.com",
            "sponsor.ajay.app",
            "api.piped.private.coffee",
            "pipedapi.ducks.party",
        ],
        terms: "",
    },
    Spec {
        service: Service::SoundCloud,
        key: "soundcloud",
        gives: SEARCH | AUDIO | LISTS | ART,
        login: Login::Optional,
        hosts: &["soundcloud.com", "sndcdn.com"],
        terms: "",
    },
    Spec {
        service: Service::Spotify,
        key: "spotify",
        gives: SEARCH | MATCHED | VIDEO | CHARTS | LYRICS | LISTS | ART,
        login: Login::Required,
        hosts: &["spotify.com", "spotifycdn.com", "scdn.co"],
        terms: "",
    },
    Spec {
        service: Service::AppleMusic,
        key: "applemusic",
        gives: SEARCH | MATCHED | CHARTS | LISTS | ART,
        login: Login::Optional,
        hosts: &["music.apple.com", "itunes.apple.com", "mzstatic.com", "rss.marketingtools.apple.com"],
        terms: "",
    },
    Spec {
        service: Service::Deezer,
        key: "deezer",
        gives: SEARCH | MATCHED | CHARTS | LYRICS | LISTS | ART,
        login: Login::Optional,
        hosts: &["deezer.com", "dzcdn.net"],
        terms: "",
    },
    Spec {
        service: Service::Tidal,
        key: "tidal",
        gives: SEARCH | AUDIO | RADIO | CHARTS | LYRICS | LISTS | ART,
        login: Login::Optional,
        hosts: &["tidal.com"],
        terms: "",
    },
    Spec {
        service: Service::Beatport,
        key: "beatport",
        gives: SEARCH | MATCHED | LISTS | ART,
        login: Login::Optional,
        hosts: &["beatport.com"],
        terms: "",
    },
    Spec {
        service: Service::AmazonMusic,
        key: "amazonmusic",
        gives: SEARCH | MATCHED | LISTS | ART,
        login: Login::Optional,
        hosts: &["music.amazon.com"],
        terms: "",
    },
    Spec {
        service: Service::Vk,
        key: "vk",
        gives: SEARCH | AUDIO | CHARTS | LISTS | ART,
        login: Login::Optional,
        hosts: &["vk.com", "userapi.com", "vkuser.net"],
        terms: "",
    },
    Spec {
        service: Service::Instagram,
        key: "instagram",
        gives: SEARCH | AUDIO | LYRICS | LISTS | ART,
        login: Login::Required,
        hosts: &["instagram.com", "cdninstagram.com"],
        terms: "",
    },
    Spec {
        service: Service::Audiomack,
        key: "audiomack",
        gives: SEARCH | AUDIO | LISTS | ART,
        login: Login::Optional,
        hosts: &["audiomack.com"],
        terms: "",
    },
    Spec {
        service: Service::Panik,
        key: "panik",
        gives: SEARCH | AUDIO | ART,
        login: Login::None,
        hosts: &["panikmusic.gr", "panik.cast-control.eu", "elsewhere.gr"],
        terms: "",
    },
    Spec {
        service: Service::Mixcloud,
        key: "mixcloud",
        gives: SEARCH | AUDIO | MIXES | LISTS | ART,
        login: Login::Optional,
        hosts: &["mixcloud.com"],
        terms: "",
    },
    Spec {
        service: Service::Bandcamp,
        key: "bandcamp",
        gives: SEARCH | AUDIO | ART,
        login: Login::None,
        hosts: &["bandcamp.com", "bcbits.com"],
        terms: "",
    },
    Spec {
        service: Service::Audius,
        key: "audius",
        gives: SEARCH | AUDIO | ART,
        login: Login::None,
        hosts: &["audius.co"],
        terms: "",
    },
    Spec {
        service: Service::HearThis,
        key: "hearthis",
        gives: SEARCH | AUDIO | MIXES | ART,
        login: Login::None,
        hosts: &["hearthis.at"],
        terms: "",
    },
    Spec {
        service: Service::Archive,
        key: "archive",
        gives: SEARCH | AUDIO | ART,
        login: Login::None,
        hosts: &["archive.org"],
        terms: "Each recording's own licence, shown on its page",
    },
];

/// The words for each bit of [`can`], in the order a settings row lists them.
const GIVES: [(u32, &str); 10] = [
    (AUDIO, "Audio"),
    (MATCHED, "Matched audio"),
    (VIDEO, "Video"),
    (MIXES, "Mixes"),
    (RADIO, "Suggestions"),
    (CHARTS, "Charts"),
    (LYRICS, "Lyrics"),
    (LISTS, "Your lists"),
    (SEARCH, "Search"),
    (ART, "Artwork"),
];

/// Hidden services by their place in [`Service::ALL`].
static HIDDEN: AtomicU32 = AtomicU32::new(0);
static FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// A built-in service's bit in [`HIDDEN`]; a mod has none.
fn bit(sv: Service) -> u32 {
    Service::ALL.iter().position(|&s| s == sv).map_or(0, |n| 1 << n)
}

/// A built-in service's module; a mod's is its `.djsmod`, read by [`gives`] and [`key`].
pub fn spec(sv: Service) -> &'static Spec {
    SPECS.iter().find(|s| s.service == sv).unwrap_or(&SPECS[0])
}

/// The saved name of a service, built in or a mod's.
pub fn key(sv: Service) -> String {
    match sv {
        Service::Mod(n) => crate::mods::service::slotted(n).map(|(k, _, _)| k).unwrap_or_default(),
        _ => spec(sv).key.to_owned(),
    }
}

/// What a service gives, as bits of [`can`].
pub fn gives(sv: Service) -> u32 {
    match sv {
        Service::Mod(n) => crate::mods::service::at(n).map_or(0, |m| m.gives),
        _ => spec(sv).gives,
    }
}

/// Whether the service is in use: not hidden in Settings, and for a mod still installed.
pub fn shown(sv: Service) -> bool {
    match sv {
        Service::Mod(n) => crate::mods::service::at(n).is_some_and(|m| key_shown(&m.key())),
        _ => HIDDEN.load(Ordering::Relaxed) & bit(sv) == 0,
    }
}

/// Whether the service may be used for `what`, one of [`can`]: it gives it and is not hidden.
pub fn allows(sv: Service, what: u32) -> bool {
    gives(sv) & what != 0 && shown(sv)
}

/// The services in use, in the hub's order, then the mods that can be asked.
pub fn in_use() -> impl Iterator<Item = Service> {
    let mods = crate::mods::service::installed().into_iter().filter(|m| m.ready()).map(|m| m.service());
    Service::ALL.into_iter().filter(|&sv| shown(sv)).chain(mods)
}

/// Where songs like another come from: the first service in use that keeps a radio, None to fall back on the
/// songs on the phone that sound alike.
pub fn suggester() -> Option<Service> {
    in_use().find(|&sv| gives(sv) & RADIO != 0)
}

/// What a hidden service's songs show as where its name would be; their data is kept for when it is shown again.
pub const UNKNOWN: &str = "Unknown service";

/// The error a hidden service's ask ends with, never reaching the network.
pub fn refusal() -> sugar_net::Error {
    sugar_net::Error::Refused(UNKNOWN.to_owned())
}

/// What a settings row says the service gives.
pub fn gives_line(sv: Service) -> String {
    gives_words(spec(sv).gives, spec(sv).terms)
}

/// What `gives`, bits of [`can`], says in words, with the `terms` its songs come under.
pub fn gives_words(gives: u32, terms: &str) -> String {
    let named: Vec<&str> = GIVES.iter().filter(|(b, _)| gives & b != 0).map(|(_, n)| *n).collect();
    if terms.is_empty() { named.join(", ") } else { format!("{}. {terms}", named.join(", ")) }
}

/// Hides or shows a service, at once and for later runs.
pub fn set_hidden(sv: Service, hidden: bool) {
    if let Service::Mod(_) = sv {
        set_mod_hidden(&key(sv), hidden);
        return;
    }
    if hidden {
        HIDDEN.fetch_or(bit(sv), Ordering::Relaxed);
    } else {
        HIDDEN.fetch_and(!bit(sv), Ordering::Relaxed);
    }
    tell_gate(sv);
    if let Some(f) = FILE.get() {
        let _ = std::fs::write(f, saved());
    }
    crate::log::note(&format!("services: {} {}", spec(sv).key, if shown(sv) { "shown" } else { "hidden" }));
}

fn tell_gate(sv: Service) {
    sugar_net::gate::set(spec(sv).key, !shown(sv));
}

/// Hidden service mods, by key.
static MODS_HIDDEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn mods_hidden() -> std::sync::MutexGuard<'static, Vec<String>> {
    MODS_HIDDEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the service by `key`, built in or a mod's, is in use.
pub fn key_shown(key: &str) -> bool {
    match SPECS.iter().find(|s| s.key == key) {
        Some(s) => shown(s.service),
        None => !mods_hidden().iter().any(|k| k == key),
    }
}

/// Hides or shows a service mod, at once and for later runs.
pub fn set_mod_hidden(key: &str, hidden: bool) {
    {
        let mut all = mods_hidden();
        all.retain(|k| k != key);
        if hidden {
            all.push(key.to_owned());
        }
    }
    sugar_net::gate::set(key, hidden);
    if let Some(f) = FILE.get() {
        let _ = std::fs::write(f, saved());
    }
}

/// The saved form: the key of each hidden service, built in or a mod's, one a line.
fn saved() -> String {
    let built: String = SPECS.iter().filter(|s| !shown(s.service)).map(|s| format!("{}\n", s.key)).collect();
    built + &mods_hidden().iter().map(|k| format!("{k}\n")).collect::<String>()
}

fn read(text: &str) -> u32 {
    let keys: Vec<&str> = text.lines().map(str::trim).collect();
    *mods_hidden() = keys.iter().filter(|k| k.starts_with("mod-")).map(|k| (*k).to_owned()).collect();
    SPECS.iter().filter(|s| keys.contains(&s.key)).fold(0, |set, s| set | bit(s.service))
}

/// Reads which services are hidden from `file` and tells the network gate every service's hosts and the mods';
/// done once a run, before any service is asked, however many hubs are made.
pub fn start(file: &Path) {
    if FILE.set(file.to_path_buf()).is_err() {
        return;
    }
    let gate: Vec<sugar_net::gate::Hosts> = SPECS
        .iter()
        .map(|s| sugar_net::gate::Hosts { key: s.key.into(), hosts: s.hosts.iter().map(|h| (*h).into()).collect() })
        .collect();
    sugar_net::gate::know(&gate);
    HIDDEN.store(read(&std::fs::read_to_string(file).unwrap_or_default()), Ordering::Relaxed);
    Service::ALL.into_iter().for_each(tell_gate);
    if let Some(dir) = crate::mods::folders::Folder::Mods.path() {
        crate::mods::service::load(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_service_has_one_spec_in_the_hubs_order() {
        let order: Vec<Service> = SPECS.iter().map(|s| s.service).collect();
        assert_eq!(order, Service::ALL.to_vec());
        let mut keys: Vec<&str> = SPECS.iter().map(|s| s.key).collect();
        keys.dedup();
        assert_eq!(keys.len(), SPECS.len());
    }

    #[test]
    fn no_two_services_claim_the_same_host() {
        let all: Vec<&str> = SPECS.iter().flat_map(|s| s.hosts.iter().copied()).collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let under = |x: &str, y: &str| x == y || x.ends_with(&format!(".{y}"));
                assert!(!under(a, b) && !under(b, a), "{a} and {b}");
            }
        }
    }

    #[test]
    fn the_saved_list_reads_back_as_written() {
        assert_eq!(read("youtube\nnosuch\ndeezer\n"), bit(Service::YouTube) | bit(Service::Deezer));
    }

    /// Set in the process [`hiding_every_service_sends_none_of_them_a_single_request`] starts.
    const PROBE: &str = "DJSUGAR_SERVICES_PROBE";

    #[test]
    fn hiding_every_service_sends_none_of_them_a_single_request() {
        let me = std::env::current_exe().expect("the test binary");
        let name = "services::tests::every_feature_with_every_service_hidden";
        let out = std::process::Command::new(me)
            .args([name, "--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .env(PROBE, "1")
            .output()
            .expect("the probe runs");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    #[ignore = "run alone, in its own process, by the test above"]
    fn every_feature_with_every_service_hidden() {
        if std::env::var_os(PROBE).is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("djsugar-services-{}", std::process::id()));
        let cache = dir.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let keys: String = SPECS.iter().map(|s| format!("{}\n", s.key)).collect();
        std::fs::write(dir.join("services"), keys).unwrap();
        sugar_net::gate::seal(true);
        let mut hub = crate::hub::Hub::new(cache.clone());
        assert_eq!(in_use().count(), 0);
        let hit =
            sugar_net::Hit { id: "abc".into(), title: "Song".into(), artist: "Artist".into(), ..Default::default() };
        let (search, fetch) = (hub.searcher(), hub.fetcher());
        for sv in Service::ALL {
            assert!(search(sv, "song", None).is_err());
            assert!(fetch(sv, &hit, &cache, &|_, _| true).is_err());
            hub.fetch_hit(&hit, sv, 0);
        }
        assert!(hub.fetching.is_empty());
        crate::log::keep_at(dir.join("log.txt"));
        crate::log::set(true);
        hub.suggest("Artist", "Song");
        hub.ask_related(&["Artist\nSong".to_owned()]);
        assert!(hub.chart_sources().is_empty());
        assert!(crate::spotify::account().is_none());
        assert!(crate::potoken::mint("abc", "", true).is_err());
        let _ = crate::lyrics::find(&cache.join("song.mp3"), "Artist", "Song", 200.0, true);
        let ask = crate::flow::meta::Ask {
            artist: "Artist".into(),
            title: "Song".into(),
            seconds: 200.0,
            ..Default::default()
        };
        let _ = crate::flow::meta::fetch(&ask, &cache, Some("{}"));
        let found = crate::video::hunt::hunt(&Unasked, &hit, "abc");
        assert!(found.id.is_none() && found.asks == 0);
        let _ = sugar_net::youtube::YouTube::new("US", "").search("song", None);
        let _ = sugar_net::ytmusic::radio("abc");
        let _ = sugar_net::catalog::search(sugar_net::catalog::Which::Deezer, "song", None);
        let _ = sugar_net::catalog::search(sugar_net::catalog::Which::Apple, "song", None);
        std::thread::sleep(std::time::Duration::from_secs(3));
        for s in &SPECS {
            assert_eq!(sugar_net::gate::counted(s.key).0, 0, "{} was asked", s.key);
        }
        let log = std::fs::read_to_string(dir.join("log.txt")).unwrap_or_default();
        // The seal refuses the lyrics sites too, which are no service: only a service's refusal is noise.
        let theirs = |l: &str| SPECS.iter().flat_map(|s| s.hosts).any(|h| l.contains(h));
        let quiet = |l: &&str| !(l.contains("hidden service") && theirs(l)) && !l.contains(UNKNOWN);
        assert!(log.lines().all(|l| quiet(&l)), "a hidden service was asked and its refusal logged:\n{log}");
        for key in ["youtube", "deezer", "applemusic"] {
            assert!(sugar_net::gate::counted(key).1 > 0, "{key} was never even tried");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A video hunt's net that must never be asked.
    struct Unasked;

    impl crate::video::hunt::Net for Unasked {
        fn search(&self, _: &str) -> (Result<Vec<sugar_net::Hit>, String>, u64) {
            unreachable!("a hidden YouTube was searched for a video")
        }
        fn moves(&self, _: &str) -> (Result<bool, String>, u64) {
            unreachable!("a hidden YouTube was asked whether a video moves")
        }
        fn counterpart(&self, _: &str) -> (Result<sugar_net::ytmusic::Counterpart, String>, u64) {
            unreachable!("a hidden YouTube was asked for a counterpart")
        }
        fn uploads(&self, _: &str) -> (Result<Vec<sugar_net::Hit>, String>, u64) {
            unreachable!("a hidden YouTube was asked for uploads")
        }
    }

    #[test]
    fn a_settings_row_names_what_a_service_gives() {
        assert_eq!(gives_line(Service::Bandcamp), "Audio, Search, Artwork");
    }
}
