//! Songs from every source as Prepare plans with them: one reference whatever a song comes from, a search over all
//! sources, whether each can play now, its map, and a stand-in; each [`Source`] is built in or added by a plugin.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use super::chem::{self, Curve, Traits};
use super::set::{Pick, Set, Song};
use crate::library::fold;
use djsugar_engine::songmap::SongMap;
use sugar_net::Hit;

/// The source key of the songs on this device.
pub const LOCAL: &str = "local";

/// How a set's song names one not on this device: `src:<source>:<id>`, a local song by its file alone.
const MARK: &str = "src:";

/// A song as a set or mix keeps it, whatever it comes from: the source, the song's stable id there, and what it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackRef {
    pub source: String,
    /// The file for a local song; the service's own id for any other.
    pub id: String,
    pub artist: String,
    pub title: String,
    /// The length the source gave, 0 when unknown.
    pub seconds: u32,
    pub art: String,
    /// The recording's code, when the source gives one: the same song told across sources.
    pub isrc: Option<String>,
}

impl TrackRef {
    pub fn local(path: &str, artist: &str, title: &str) -> Self {
        TrackRef {
            source: LOCAL.into(),
            id: path.into(),
            artist: artist.into(),
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn of_hit(source: &str, h: &Hit) -> Self {
        TrackRef {
            source: source.into(),
            id: h.id.clone(),
            artist: h.artist.clone(),
            title: h.title.clone(),
            seconds: h.seconds,
            art: h.art.clone(),
            isrc: h.isrc.clone(),
        }
    }

    /// The search result the source fetches this song by.
    pub fn hit(&self) -> Hit {
        Hit {
            id: self.id.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            seconds: self.seconds,
            art: self.art.clone(),
            isrc: self.isrc.clone(),
        }
    }

    pub fn is_local(&self) -> bool {
        self.source == LOCAL
    }

    /// The name a set's song keeps: the file of a local song, `src:<source>:<id>` of any other.
    pub fn path(&self) -> String {
        if self.is_local() { self.id.clone() } else { format!("{MARK}{}:{}", self.source, self.id) }
    }

    /// The song a set keeps for this one.
    pub fn song(&self) -> Song {
        Song::new(&self.path(), &self.artist, &self.title)
    }

    /// The reference a set's song stands for.
    pub fn of_song(song: &Song) -> Self {
        let (source, id) = song
            .path
            .strip_prefix(MARK)
            .and_then(|r| r.split_once(':'))
            .map_or((LOCAL, song.path.as_str()), |(s, i)| (s, i));
        TrackRef {
            source: source.into(),
            id: id.into(),
            artist: song.artist.clone(),
            title: song.title.clone(),
            ..Self::default()
        }
    }

    /// Whether `other` is the same recording, from any source.
    pub fn same_song(&self, other: &TrackRef) -> bool {
        match (&self.isrc, &other.isrc) {
            (Some(a), Some(b)) => a == b,
            _ => fold(&self.artist) == fold(&other.artist) && fold(&self.title) == fold(&other.title),
        }
    }
}

/// What a source lets the app keep of its songs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// The whole file may be kept on the device, for a gig without a connection.
    Offline,
    /// The sound is got only to play; the song's map is made then and kept.
    WhilePlayed,
}

/// Whether a set's song can play now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Availability {
    /// Its file is on this device.
    Here(PathBuf),
    /// Its source can stream or fetch it now.
    Online,
    /// Its source needs a connection this device lacks.
    Offline,
    /// Its source wants the DJ signed in.
    SignedOut,
    /// Its file is gone, or no source by its key is installed.
    Missing,
}

impl Availability {
    pub fn playable(&self) -> bool {
        matches!(self, Availability::Here(_) | Availability::Online)
    }
}

/// A place songs come from: local files, a service, or a plugin.
pub trait Source: Send + Sync {
    /// The key a [`TrackRef`] keeps; stable across versions.
    fn key(&self) -> &str;
    /// The name the DJ reads.
    fn label(&self) -> &str;
    fn keep(&self) -> Keep;
    /// Whether it answers without a connection.
    fn local(&self) -> bool {
        false
    }
    /// Whether it can be asked now: signed in where it needs that.
    fn ready(&self) -> bool {
        true
    }
    fn search(&self, words: &str) -> Result<Vec<TrackRef>, String>;
    /// The song's file on this device, if there is one.
    fn kept(&self, t: &TrackRef) -> Option<PathBuf>;
    /// Gets the song's file onto this device; `going` says false to stop.
    fn fetch(&self, t: &TrackRef, going: &(dyn Fn() -> bool + Sync)) -> Result<PathBuf, String>;
}

/// The songs of the library.
#[derive(Debug)]
pub struct Local {
    songs: Vec<TrackRef>,
}

impl Local {
    pub fn new(entries: &[crate::library::Entry]) -> Self {
        let songs =
            entries.iter().filter_map(|e| Some(TrackRef::local(e.path()?.to_str()?, &e.artist, &e.title))).collect();
        Local { songs }
    }
}

/// Whether every word of `words` is in the song's artist or title.
fn matches(t: &TrackRef, words: &[String]) -> bool {
    let all = fold(&format!("{} {}", t.artist, t.title));
    words.iter().all(|w| all.contains(w.as_str()))
}

impl Source for Local {
    fn key(&self) -> &str {
        LOCAL
    }
    fn label(&self) -> &str {
        "This device"
    }
    fn keep(&self) -> Keep {
        Keep::Offline
    }
    fn local(&self) -> bool {
        true
    }
    fn search(&self, words: &str) -> Result<Vec<TrackRef>, String> {
        let words: Vec<String> = words.split_whitespace().map(fold).filter(|w| !w.is_empty()).collect();
        Ok(self.songs.iter().filter(|t| matches(t, &words)).take(SEARCH_MAX).cloned().collect())
    }
    fn kept(&self, t: &TrackRef) -> Option<PathBuf> {
        Some(PathBuf::from(&t.id)).filter(|p| p.is_file())
    }
    fn fetch(&self, t: &TrackRef, _: &(dyn Fn() -> bool + Sync)) -> Result<PathBuf, String> {
        self.kept(t).ok_or_else(|| format!("{} is no longer on this device", t.id))
    }
}

/// The most songs one source gives a search.
const SEARCH_MAX: usize = 50;

/// One of the app's online services, through the hub's own search and fetch.
pub struct Online {
    service: crate::hub::Service,
    key: String,
    search: crate::hub::Search,
    fetch: crate::hub::Fetch,
    cache: PathBuf,
}

impl Online {
    pub fn new(
        service: crate::hub::Service,
        search: crate::hub::Search,
        fetch: crate::hub::Fetch,
        cache: PathBuf,
    ) -> Self {
        Online { service, key: service_key(service), search, fetch, cache }
    }
}

impl std::fmt::Debug for Online {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Online").field("key", &self.key).field("cache", &self.cache).finish_non_exhaustive()
    }
}

/// A service's key in a [`TrackRef`].
pub fn service_key(sv: crate::hub::Service) -> String {
    sv.name().to_ascii_lowercase().replace(' ', "-")
}

impl Source for Online {
    fn key(&self) -> &str {
        &self.key
    }
    fn label(&self) -> &str {
        self.service.label()
    }
    fn ready(&self) -> bool {
        crate::services::shown(self.service)
    }
    fn keep(&self) -> Keep {
        use crate::hub::Service as S;
        // These play a match of the song, not the service's own sound: nothing of theirs is kept for a gig.
        match self.service {
            S::Spotify | S::AppleMusic | S::Deezer | S::Beatport | S::AmazonMusic => Keep::WhilePlayed,
            _ => Keep::Offline,
        }
    }
    fn search(&self, words: &str) -> Result<Vec<TrackRef>, String> {
        let page = (self.search)(self.service, words, None).map_err(|e| e.to_string())?;
        Ok(page.hits.iter().take(SEARCH_MAX).map(|h| TrackRef::of_hit(&self.key, h)).collect())
    }
    fn kept(&self, t: &TrackRef) -> Option<PathBuf> {
        crate::hub::kept(&self.cache, &t.id)
    }
    fn fetch(&self, t: &TrackRef, going: &(dyn Fn() -> bool + Sync)) -> Result<PathBuf, String> {
        let progress = |_: u64, _: u64| going();
        (self.fetch)(self.service, &t.hit(), &self.cache, &progress).map_err(|e| e.to_string())
    }
}

/// Every source Prepare plans with; a plugin's is added beside the built-in ones.
#[derive(Clone, Default)]
pub struct Sources {
    all: Vec<Arc<dyn Source>>,
}

impl Sources {
    /// The library and each of the hub's services.
    pub fn built_in(entries: &[crate::library::Entry], hub: &crate::hub::Hub) -> Self {
        let mut s = Sources::default();
        s.add(Arc::new(Local::new(entries)));
        for sv in crate::hub::Service::ALL {
            s.add(Arc::new(Online::new(sv, hub.searcher(), hub.fetcher(), hub.cache_dir().to_path_buf())));
        }
        for m in crate::mods::service::installed() {
            s.add(Arc::new(crate::mods::service::ModSource::new(m, hub.cache_dir().to_path_buf())));
        }
        s
    }

    /// Adds a source, in place of one by the same key.
    pub fn add(&mut self, source: Arc<dyn Source>) {
        self.all.retain(|s| s.key() != source.key());
        self.all.push(source);
    }

    pub fn get(&self, key: &str) -> Option<&Arc<dyn Source>> {
        self.all.iter().find(|s| s.key() == key)
    }

    /// The sources a search asks now: each without a connection, and the rest when there is one.
    pub fn askable(&self, net: bool) -> Vec<Arc<dyn Source>> {
        self.all.iter().filter(|s| s.ready() && (net || s.local())).cloned().collect()
    }

    /// Searches every source that can be asked, each on its own thread; the answers come as they arrive.
    pub fn search(&self, words: &str, net: bool) -> Finder {
        let (tx, rx) = mpsc::channel();
        let asked = self.askable(net);
        let left = Arc::new(AtomicUsize::new(asked.len()));
        for s in asked {
            let (tx, words, left) = (tx.clone(), words.to_owned(), left.clone());
            let _ = std::thread::Builder::new().name("prepare-search".into()).spawn(move || {
                let _ = tx.send((s.key().to_owned(), s.search(&words)));
                left.fetch_sub(1, Ordering::Release);
            });
        }
        Finder { rx, left }
    }

    /// Whether `t` can play now; `net` says whether the device has a connection.
    pub fn availability(&self, t: &TrackRef, net: bool) -> Availability {
        let Some(s) = self.get(&t.source) else { return Availability::Missing };
        if let Some(f) = s.kept(t) {
            return Availability::Here(f);
        }
        match (s.local(), s.ready(), net) {
            (true, ..) => Availability::Missing,
            (_, false, _) => Availability::SignedOut,
            (_, _, false) => Availability::Offline,
            _ => Availability::Online,
        }
    }

    /// The song's map once its file is here and mapped; a file here not mapped yet is asked for.
    pub fn map(&self, t: &TrackRef) -> Option<Arc<SongMap>> {
        let file = self.get(&t.source)?.kept(t)?;
        let m = super::map::get(&file);
        if m.is_none() {
            super::map::also(std::iter::once(file.as_path()));
        }
        m
    }

    /// The song as the chemistry pool takes it, once mapped; its set song names it by [`TrackRef::path`].
    pub fn pick(&self, t: &TrackRef) -> Option<Pick> {
        let map = self.map(t)?;
        let seconds = if t.seconds > 0 { f64::from(t.seconds) } else { map.duration };
        Some(Pick { song: t.song(), traits: Traits::of(&map, &t.artist, None), map: Some(map), seconds })
    }

    /// Each song of `set` that cannot play now, with stand-ins from `pool` by chemistry, the best first.
    pub fn check(&self, set: &Set, pool: &[Pick], net: bool) -> Vec<Gap> {
        let refs: Vec<TrackRef> = set.songs.iter().map(TrackRef::of_song).collect();
        let playable = |p: &Pick| self.availability(&TrackRef::of_song(&p.song), net).playable();
        let ok: Vec<bool> = pool.iter().map(playable).collect();
        let usable: Vec<usize> = (0..pool.len()).filter(|&i| ok[i]).collect();
        (0..refs.len())
            .filter_map(|at| {
                let why = self.availability(&refs[at], net);
                (!why.playable()).then(|| Gap { at, substitutes: substitutes(set, at, pool, &usable), why })
            })
            .collect()
    }

    /// Gets every song of `songs` that its source lets keep onto this device, one after another, and maps each.
    pub fn keep_offline(&self, songs: Vec<TrackRef>) -> Keeping {
        let k = Keeping::default();
        let todo: Vec<(Arc<dyn Source>, TrackRef)> = songs
            .into_iter()
            .filter_map(|t| Some((self.get(&t.source)?.clone(), t)))
            .filter(|(s, t)| s.keep() == Keep::Offline && !s.local() && s.kept(t).is_none())
            .collect();
        k.total.store(todo.len(), Ordering::Relaxed);
        let k2 = k.clone();
        let _ = std::thread::Builder::new().name("prepare-keep".into()).spawn(move || {
            let going = || !k2.stop.load(Ordering::Relaxed);
            for (s, t) in todo {
                if !going() {
                    break;
                }
                match s.fetch(&t, &going) {
                    Ok(f) if f.is_file() => super::map::also(std::iter::once(f.as_path())),
                    Ok(_) => {}
                    Err(e) => {
                        k2.failed.fetch_add(1, Ordering::Relaxed);
                        crate::log::note(&format!("not kept for offline: {} - {} ({e})", t.artist, t.title));
                    }
                }
                k2.done.fetch_add(1, Ordering::Relaxed);
            }
        });
        k
    }
}

impl std::fmt::Debug for Sources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.all.iter().map(|s| s.key())).finish()
    }
}

/// A search under way over every source.
#[derive(Debug)]
pub struct Finder {
    rx: mpsc::Receiver<(String, Result<Vec<TrackRef>, String>)>,
    left: Arc<AtomicUsize>,
}

impl Finder {
    /// The answers come since the last ask, each by its source's key.
    pub fn take(&self) -> Vec<(String, Result<Vec<TrackRef>, String>)> {
        self.rx.try_iter().collect()
    }

    /// Whether every source answered.
    pub fn done(&self) -> bool {
        self.left.load(Ordering::Acquire) == 0
    }
}

/// A set's song that cannot play now.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub at: usize,
    pub why: Availability,
    /// Places in the pool and how well each stands in, 0 to 1 or above 1 for the same song from elsewhere.
    pub substitutes: Vec<(usize, f32)>,
}

/// The most stand-ins a gap offers.
const STAND_INS: usize = 3;

/// The pool's songs that best stand in at `at`: the same song from another source first, then by how well each
/// follows the song before and leads to the one after.
fn substitutes(set: &Set, at: usize, pool: &[Pick], usable: &[usize]) -> Vec<(usize, f32)> {
    let gone = TrackRef::of_song(&set.songs[at]);
    let traits_at = |i: usize| super::set::find(set.songs.get(i)?, pool).map(|p| &pool[p].traits);
    let before = at.checked_sub(1).and_then(traits_at);
    let after = traits_at(at + 1);
    let own = super::set::find(&set.songs[at], pool).map(|p| &pool[p].traits);
    let in_set = |p: &Pick| set.songs.iter().any(|s| s.path == p.song.path);
    let mut scored: Vec<(usize, f32)> = usable
        .iter()
        .filter(|&&i| !in_set(&pool[i]))
        .map(|&i| (i, fit(&gone, &pool[i], own, before, after, set, at)))
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(STAND_INS);
    scored
}

fn fit(
    gone: &TrackRef,
    p: &Pick,
    own: Option<&Traits>,
    before: Option<&Traits>,
    after: Option<&Traits>,
    set: &Set,
    at: usize,
) -> f32 {
    if gone.same_song(&TrackRef::of_song(&p.song)) {
        return 2.0;
    }
    let c = &p.traits;
    let mut parts = Vec::new();
    if let Some(b) = before {
        parts.push(chem::quick(b, c, set.curve(at - 1)));
    }
    if let Some(a) = after {
        parts.push(chem::quick(c, a, set.curve(at)));
    }
    if let Some(o) = own {
        parts.push(chem::quick(o, c, Curve::Hold));
    }
    if parts.is_empty() { 0.0 } else { parts.iter().sum::<f32>() / parts.len() as f32 }
}

/// Songs being kept for offline: how many, how far, and a stop.
#[derive(Clone, Debug, Default)]
pub struct Keeping {
    total: Arc<AtomicUsize>,
    done: Arc<AtomicUsize>,
    failed: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Keeping {
    /// Songs done, songs that would not come, and songs asked.
    pub fn progress(&self) -> (usize, usize, usize) {
        let get = |a: &AtomicUsize| a.load(Ordering::Relaxed);
        (get(&self.done), get(&self.failed), get(&self.total))
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::chem::tests::traits;
    use std::sync::Mutex;

    /// A source as a plugin would add one: songs by id, some of them kept.
    struct Fake {
        key: &'static str,
        keep: Keep,
        songs: Vec<TrackRef>,
        kept: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(key: &'static str, keep: Keep, kept: &[&str]) -> Arc<Self> {
            let songs = (0..3).map(|i| TrackRef { source: key.into(), id: format!("{key}{i}"), ..TrackRef::default() });
            let kept = Mutex::new(kept.iter().map(|k| (*k).to_owned()).collect());
            Arc::new(Fake { key, keep, songs: songs.collect(), kept })
        }
    }

    impl Source for Fake {
        fn key(&self) -> &str {
            self.key
        }
        fn label(&self) -> &str {
            self.key
        }
        fn keep(&self) -> Keep {
            self.keep
        }
        fn search(&self, _: &str) -> Result<Vec<TrackRef>, String> {
            Ok(self.songs.clone())
        }
        fn kept(&self, t: &TrackRef) -> Option<PathBuf> {
            self.kept.lock().unwrap().contains(&t.id).then(|| PathBuf::from(format!("/kept/{}", t.id)))
        }
        fn fetch(&self, t: &TrackRef, _: &(dyn Fn() -> bool + Sync)) -> Result<PathBuf, String> {
            self.kept.lock().unwrap().push(t.id.clone());
            Ok(PathBuf::from(format!("/kept/{}", t.id)))
        }
    }

    fn online(key: &str, id: &str, artist: &str, title: &str) -> TrackRef {
        TrackRef {
            source: key.into(),
            id: id.into(),
            artist: artist.into(),
            title: title.into(),
            ..TrackRef::default()
        }
    }

    fn pick(t: &TrackRef, bpm: f32, key: u8) -> Pick {
        Pick { song: t.song(), traits: traits(bpm, key, false, 0.5), map: None, seconds: 200.0 }
    }

    #[test]
    fn a_set_song_names_a_local_file_by_its_path_and_any_other_by_source_and_id() {
        let local = TrackRef::local("/music/a.mp3", "A", "Song");
        assert_eq!(local.path(), "/music/a.mp3");
        assert_eq!(TrackRef::of_song(&local.song()), local);
        let far = online("youtube", "ab:c", "B", "Tune");
        assert_eq!(far.path(), "src:youtube:ab:c");
        assert_eq!(TrackRef::of_song(&far.song()), far, "an id with a colon in it comes back whole");
    }

    #[test]
    fn a_song_is_here_online_offline_or_missing_by_its_source_and_the_connection() {
        let mut s = Sources::default();
        s.add(Fake::new("fake", Keep::Offline, &["k"]));
        let kept = online("fake", "k", "", "");
        assert_eq!(s.availability(&kept, false), Availability::Here("/kept/k".into()));
        assert_eq!(s.availability(&online("fake", "x", "", ""), true), Availability::Online);
        assert_eq!(s.availability(&online("fake", "x", "", ""), false), Availability::Offline);
        assert_eq!(s.availability(&online("gone", "x", "", ""), true), Availability::Missing, "no such source");
    }

    #[test]
    fn a_search_without_a_connection_asks_only_sources_on_the_device() {
        let mut s = Sources::default();
        s.add(Fake::new("fake", Keep::Offline, &[]));
        assert!(s.askable(false).is_empty());
        let f = s.search("anything", true);
        while !f.done() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let got = f.take();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1.as_ref().map(Vec::len), Ok(3));
    }

    #[test]
    fn a_missing_song_is_offered_the_same_song_from_elsewhere_then_the_best_fit_by_chemistry() {
        let mut s = Sources::default();
        s.add(Fake::new("fake", Keep::Offline, &["a", "b", "same", "near", "far"]));
        let (a, gone, b) =
            (online("fake", "a", "x", "a"), online("off", "g", "Y", "Gone"), online("fake", "b", "z", "b"));
        let mut set = Set::new("Friday");
        set.songs = vec![a.song(), gone.song(), b.song()];
        let pool = vec![
            pick(&a, 124.0, 0),
            pick(&b, 124.0, 0),
            pick(&online("fake", "far", "w", "far"), 90.0, 6),
            pick(&online("fake", "near", "v", "near"), 124.0, 0),
            pick(&online("fake", "same", "y", "gone"), 140.0, 6),
        ];
        let gaps = s.check(&set, &pool, false);
        assert_eq!(gaps.len(), 1);
        assert_eq!((gaps[0].at, &gaps[0].why), (1, &Availability::Missing));
        let order: Vec<usize> = gaps[0].substitutes.iter().map(|x| x.0).collect();
        assert_eq!(order, vec![4, 3, 2], "the same song first, then the one that fits its neighbours");
    }

    #[test]
    fn keeping_for_a_gig_fetches_only_songs_the_source_lets_keep() {
        let mut s = Sources::default();
        let (keeps, plays) =
            (Fake::new("keeps", Keep::Offline, &["keeps0"]), Fake::new("plays", Keep::WhilePlayed, &[]));
        s.add(keeps.clone());
        s.add(plays.clone());
        let songs =
            vec![online("keeps", "keeps0", "", ""), online("keeps", "keeps1", "", ""), online("plays", "p", "", "")];
        let k = s.keep_offline(songs);
        while k.progress().0 < k.progress().2 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(k.progress(), (1, 0, 1), "one fetched: one was kept already, one may not be");
        assert!(keeps.kept.lock().unwrap().contains(&"keeps1".to_owned()));
        assert!(plays.kept.lock().unwrap().is_empty());
    }
}
