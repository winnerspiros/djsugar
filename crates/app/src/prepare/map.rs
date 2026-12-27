//! Every song's map, kept on disk beside its analysis and in memory once read, and the background pass that maps
//! the library one song at a time under the heat rules.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use djsugar_engine::songmap::{self, SongMap};

/// From this heat level up the pass waits: maps are for later, and at heat 2 during play they took a third to
/// two thirds of a core on the owner's phone; started at heat 1 they took it to 2 within a minute.
const HOLD_HEAT: u8 = 1;
/// How long the first song must play steadily before any map is made: at launch they took a third of the CPU
/// while the first song loaded.
const PLAYED_FIRST: std::time::Duration = std::time::Duration::from_secs(30);

/// The rest before each song mapped while music plays.
const PLAYING_REST: std::time::Duration = std::time::Duration::from_secs(60);

/// What the phone is doing, as far as the pass's rule needs it.
#[derive(Clone, Copy, Default)]
struct Now {
    loading: bool,
    mix: bool,
    heat: u8,
    playing: bool,
    away: bool,
    charging: bool,
    /// The first song has not yet played a few seconds steadily: the sound is still settling in.
    early: bool,
}

/// How the pass may run now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule {
    /// Not at all, for this reason.
    Stop(&'static str),
    /// On the little cores only, a minute's rest before each song, with this reason.
    Small(&'static str),
    /// On the background cores.
    Free,
}

/// The pass's rule: stops when warm, while a deck loads or a mix plays, and with the app off the screen unless
/// charging; keeps to the little cores while music plays. Before, it held only for loading, a mix and heat.
fn rule(n: Now) -> Rule {
    if n.heat >= HOLD_HEAT {
        Rule::Stop("the phone is warm")
    } else if n.loading {
        Rule::Stop("a deck is loading")
    } else if n.mix {
        Rule::Stop("a mix is under way")
    } else if n.early {
        Rule::Stop("the first song has not yet played 30 s steadily")
    } else if n.away && !n.charging {
        Rule::Stop("the app is off the screen and the phone is not charging")
    } else if n.playing {
        Rule::Small("music is playing")
    } else {
        Rule::Free
    }
}

/// Whether the first song has played [`PLAYED_FIRST`] steadily; it stays so. Always so off a phone.
fn played_first() -> bool {
    static PLAYED: AtomicBool = AtomicBool::new(false);
    if !cfg!(target_os = "android") || PLAYED.load(Ordering::Relaxed) {
        return true;
    }
    let played = djsugar_engine::background::music_for().is_some_and(|p| p >= PLAYED_FIRST);
    PLAYED.store(played, Ordering::Relaxed);
    played
}

fn rule_now() -> Rule {
    use djsugar_engine::background as bg;
    rule(Now {
        loading: crate::estimate::loading(),
        mix: bg::mix_under_way(),
        heat: if bg::held_for_heat() { bg::HOT } else { bg::heat() },
        playing: bg::playing(),
        away: bg::away(),
        charging: bg::charging(),
        early: !played_first(),
    })
}

/// Says when the rule changes, at most once a minute: a change in between is said when the minute is up.
struct Said {
    last: Option<Rule>,
    at: Option<std::time::Instant>,
}

impl Said {
    /// The line to log for `r` at `now`, if one is due.
    fn line(&mut self, r: Rule, now: std::time::Instant) -> Option<String> {
        if self.last == Some(r) || self.at.is_some_and(|t| now.duration_since(t).as_secs() < 60) {
            return None;
        }
        let first = self.last.is_none();
        self.last = Some(r);
        if first && r == Rule::Free {
            return None;
        }
        self.at = Some(now);
        Some(match r {
            Rule::Stop(why) => format!("song maps stop: {why}"),
            Rule::Small(why) => format!("song maps go on, one a minute on the little cores: {why}"),
            Rule::Free => "song maps go on at full pace".to_string(),
        })
    }
}

struct Pass {
    maps: Mutex<HashMap<PathBuf, Arc<SongMap>>>,
    queue: Mutex<VecDeque<PathBuf>>,
    wake: Condvar,
    wanted: AtomicUsize,
    done: AtomicUsize,
    started: AtomicBool,
    /// Files the pass tried and could not map, so they are not asked for again and again.
    tried: Mutex<HashSet<PathBuf>>,
}

fn pass() -> &'static Pass {
    static P: OnceLock<Pass> = OnceLock::new();
    P.get_or_init(|| Pass {
        maps: Mutex::new(HashMap::new()),
        queue: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
        wanted: AtomicUsize::new(0),
        done: AtomicUsize::new(0),
        started: AtomicBool::new(false),
        tried: Mutex::new(HashSet::new()),
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The map of a song's file if it is made: a lookup, cheap enough for every frame.
pub fn get(path: &Path) -> Option<Arc<SongMap>> {
    lock(&pass().maps).get(path).cloned()
}

/// Songs mapped and songs asked for, for "N of M mapped".
pub fn progress() -> (usize, usize) {
    let p = pass();
    (p.done.load(Ordering::Relaxed), p.wanted.load(Ordering::Relaxed))
}

/// Asks for these songs to be mapped, the first first (the caller puts songs in a set and the newest added
/// ahead). Kept maps are read, not made again. Asking again replaces the order of what is still waiting.
pub fn want(paths: Vec<PathBuf>) {
    // Each file's age is read from the disk: on the screen's thread that held the first frames 830 ms at launch.
    let _ = std::thread::Builder::new().name("song-maps-order".into()).spawn(move || order(paths));
}

fn order(mut paths: Vec<PathBuf>) {
    // Newest files first: what was just added is what a set is being made of.
    let age = |x: &PathBuf| std::fs::metadata(x).and_then(|m| m.modified()).ok();
    paths.sort_by_cached_key(|x| std::cmp::Reverse(age(x)));
    let p = pass();
    let known = lock(&p.maps);
    let fresh: VecDeque<PathBuf> = paths.iter().filter(|x| !known.contains_key(*x)).cloned().collect();
    p.wanted.store(paths.len(), Ordering::Relaxed);
    p.done.store(paths.len() - fresh.len(), Ordering::Relaxed);
    drop(known);
    *lock(&p.queue) = fresh;
    p.wake.notify_one();
    if !p.started.swap(true, Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("song-maps".into()).spawn(work);
    }
}

/// Asks for the songs among these that no pass has seen to be mapped after those waiting: a song whose file came
/// after the library's look, as an online song kept on the phone does, is listed in Prepare and mapped like any.
pub fn also<'a>(paths: impl Iterator<Item = &'a Path>) {
    let p = pass();
    let fresh = {
        let (known, mut q) = (lock(&p.maps), lock(&p.queue));
        let fresh = unseen(paths, &known, &q, &lock(&p.tried));
        q.extend(fresh.iter().cloned());
        fresh.len()
    };
    if fresh == 0 {
        return;
    }
    p.wanted.fetch_add(fresh, Ordering::Relaxed);
    crate::log::note(&format!("song maps: {fresh} more asked for, songs that came after the library's look"));
    p.wake.notify_one();
    if !p.started.swap(true, Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("song-maps".into()).spawn(work);
    }
}

/// The paths neither mapped, nor waiting, nor tried already (a file that would not map is not asked for again).
fn unseen<'a>(
    paths: impl Iterator<Item = &'a Path>,
    known: &HashMap<PathBuf, Arc<SongMap>>,
    queue: &VecDeque<PathBuf>,
    tried: &HashSet<PathBuf>,
) -> Vec<PathBuf> {
    let waiting: HashSet<&Path> = queue.iter().map(PathBuf::as_path).collect();
    let mut fresh: Vec<PathBuf> = Vec::new();
    for x in paths {
        if !known.contains_key(x) && !waiting.contains(x) && !tried.contains(x) && !fresh.iter().any(|f| f == x) {
            fresh.push(x.to_path_buf());
        }
    }
    fresh
}

/// Puts one song at the front, for a song just put into a set or opened in Prepare.
pub fn first(path: &Path) {
    let p = pass();
    if lock(&p.maps).contains_key(path) {
        return;
    }
    let mut q = lock(&p.queue);
    q.retain(|x| x != path);
    q.push_front(path.to_path_buf());
    p.wake.notify_one();
}

fn work() {
    djsugar_engine::background::lower_priority();
    let p = pass();
    let mut pace = djsugar_engine::background::Pace::new("song maps");
    let (mut made, mut read, mut refused, mut ms) = (0u32, 0u32, 0u32, 0u128);
    let mut said = Said { last: None, at: None };
    loop {
        let path = {
            let mut q = lock(&p.queue);
            loop {
                if let Some(x) = q.pop_front() {
                    break x;
                }
                if made + read + refused > 0 {
                    crate::log::note(&end_line(made, ms, read, refused));
                    (made, read, refused, ms) = (0, 0, 0, 0);
                }
                q = p.wake.wait(q).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let file = on_disk(path.clone());
        let map = match songmap::kept(&file) {
            Some(m) => {
                read += 1;
                Some(m)
            }
            None if songmap::refused(&file) => {
                lock(&p.tried).insert(path.clone());
                refused += 1;
                None
            }
            None => {
                // The rule is asked again every half second while it stops the pass; a share of the time below.
                let small = loop {
                    let r = rule_now();
                    if let Some(line) = said.line(r, std::time::Instant::now()) {
                        crate::log::note(&line);
                    }
                    match r {
                        Rule::Stop(_) => std::thread::sleep(std::time::Duration::from_millis(500)),
                        Rule::Small(_) => break true,
                        Rule::Free => break false,
                    }
                };
                djsugar_engine::background::keep_to_heat_cores(u8::from(small));
                // While music plays a map took 38 to 58 % of a core with a 2 s rest: one song, then a minute's
                // rest, cut short once nothing plays.
                if small {
                    let rested = std::time::Instant::now();
                    while rested.elapsed() < PLAYING_REST && rule_now() != Rule::Free {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                }
                pace.between(false, || true);
                // A song's AAC let go for its opus while it waited is mapped from the opus.
                let file = djsugar_engine::cache::replaced(&on_disk(path.clone()));
                // A song still coming is mapped once its file is whole: asked before, it was not there yet.
                if coming(&file) {
                    lock(&p.queue).push_back(path);
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    continue;
                }
                // Song by song, after any work for a song heard: one heavy job at a time on a phone.
                let _turn = djsugar_engine::background::turn(djsugar_engine::background::Work::Maps);
                let t = std::time::Instant::now();
                // A map begun stops only when hot (heat 3): stopped, it is lost until the next launch.
                match songmap::map_file(&file, || djsugar_engine::background::heat() < 3) {
                    Ok(m) => {
                        let grid = djsugar_engine::cache::load(&path).is_some_and(|a| a.bpm > 0.0);
                        crate::log::note(&format!(
                            "song map of {} made in {} ms for a {:.0} s song, its beats {}, on the CPU",
                            file.display(),
                            t.elapsed().as_millis(),
                            m.duration,
                            if grid { "from the kept Beat This! grid" } else { "found by the map's own tempo finder" }
                        ));
                        songmap::keep(&file, &m);
                        made += 1;
                        ms += t.elapsed().as_millis();
                        Some(m)
                    }
                    Err(e) => {
                        crate::log::note(&format!("song map of {} not made: {e}", file.display()));
                        if e == songmap::REFUSED {
                            songmap::refuse(&file);
                            refused += 1;
                        }
                        lock(&p.tried).insert(path.clone());
                        None
                    }
                }
            }
        };
        if let Some(m) = map {
            lock(&p.maps).insert(path, Arc::new(m));
        }
        p.done.fetch_add(1, Ordering::Relaxed);
    }
}

/// Whether `file` is not yet there but a download of it is under way, under any ending.
fn coming(file: &Path) -> bool {
    !file.is_file()
        && file.parent().zip(file.file_stem().and_then(|s| s.to_str())).is_some_and(|(dir, stem)| {
            sugar_net::growing::named(dir, stem).is_some() || sugar_net::growing::under_way(dir, stem)
        })
}

/// The pass's end line: songs made, the seconds they took, those read as kept, and those that would not map.
fn end_line(made: u32, ms: u128, kept: u32, refused: u32) -> String {
    format!("{made} songs mapped in {} s, {kept} skipped, {refused} refused", ms.div_ceil(1000))
}

/// Whether the pass has this song waiting first, or took it first: another test may have woken the pass.
#[cfg(test)]
pub fn is_first(path: &Path) -> bool {
    let p = pass();
    if lock(&p.queue).front().is_some_and(|x| x == path) {
        return true;
    }
    let waits = |p: &Pass| lock(&p.queue).iter().any(|x| x == path);
    (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        !waits(p) && (lock(&p.tried).contains(path) || lock(&p.maps).contains_key(path))
    })
}

/// Puts a made map in, as the pass does.
#[cfg(test)]
pub fn put(path: &Path, map: SongMap) {
    lock(&pass().maps).insert(path.to_path_buf(), Arc::new(map));
}

/// The file a song's map is made of: a streamed song is named for its opus file before it comes, and may have
/// come as AAC instead, kept beside it under the same name.
fn on_disk(path: std::path::PathBuf) -> std::path::PathBuf {
    if path.is_file() {
        return path;
    }
    ["webm", "m4a", "aac"].iter().map(|e| path.with_extension(e)).find(|p| p.is_file()).unwrap_or(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pass_keeps_off_a_busy_or_warm_phone() {
        use super::{Now, Rule, rule};
        let n = Now::default();
        assert_eq!(rule(n), Rule::Free, "cool, quiet and on the screen: full pace");
        assert_eq!(rule(Now { heat: 2, ..n }), Rule::Stop("the phone is warm"));
        assert_eq!(rule(Now { heat: 1, ..n }), Rule::Stop("the phone is warm"), "maps wait from heat 1");
        assert_eq!(rule(Now { mix: true, ..n }), Rule::Stop("a mix is under way"));
        assert_eq!(rule(Now { loading: true, ..n }), Rule::Stop("a deck is loading"));
        assert_eq!(rule(Now { playing: true, ..n }), Rule::Small("music is playing"), "music: little cores");
        assert!(matches!(rule(Now { early: true, ..n }), Rule::Stop(_)), "before the first song played 30 s: none");
        assert!(matches!(rule(Now { early: true, loading: true, ..n }), Rule::Stop(_)));
        assert!(matches!(rule(Now { away: true, ..n }), Rule::Stop(_)), "off the screen, not charging: stop");
        assert_eq!(rule(Now { away: true, charging: true, ..n }), Rule::Free, "off the screen on a charger: on");
        assert!(matches!(rule(Now { heat: 3, charging: true, away: true, ..n }), Rule::Stop(_)));
    }

    #[test]
    fn the_rule_is_said_once_a_change_and_at_most_once_a_minute() {
        use super::{Rule, Said};
        use std::time::{Duration, Instant};
        let t = Instant::now();
        let mut s = Said { last: None, at: None };
        assert_eq!(s.line(Rule::Free, t), None, "a pass that starts free says nothing");
        assert!(s.line(Rule::Stop("x"), t).is_some_and(|l| l.contains("stop: x")));
        assert_eq!(s.line(Rule::Stop("x"), t + Duration::from_secs(90)), None, "no change, no line");
        let mut s = Said { last: None, at: None };
        assert!(s.line(Rule::Stop("x"), t).is_some());
        assert_eq!(s.line(Rule::Free, t + Duration::from_secs(10)), None, "within the minute: held back");
        assert!(s.line(Rule::Free, t + Duration::from_secs(61)).is_some(), "said when the minute is up");
    }

    #[test]
    fn the_end_line_counts_songs_seconds_skips_and_refusals() {
        assert_eq!(super::end_line(3, 4500, 700, 2), "3 songs mapped in 5 s, 700 skipped, 2 refused");
    }

    #[test]
    fn a_song_still_coming_is_not_mapped_before_its_file_is_there() {
        // As in the owner's log: "song map of .../ug-7aIuPDgk.webm not made: No such file".
        use super::coming;
        let dir = std::path::Path::new("/still-coming-test");
        let file = dir.join("ug-7aIuPDgk.webm");
        assert!(!coming(&file), "nothing under way: mapped, and told why not");
        let song = sugar_net::growing::fetching(dir, "ug-7aIuPDgk");
        assert!(coming(&file));
        drop(song);
        assert!(!coming(&file));
    }

    #[test]
    fn a_song_put_on_a_deck_is_mapped_first() {
        let path = std::path::PathBuf::from("/nowhere/map2-first.mp3");
        let mut s = crate::state::State::new(None, |_| None, None, 48_000);
        s.entries.push(crate::library::file(path.clone(), "first", "a", "m"));
        s.meta = vec![None; s.entries.len()];
        s.load_deck(1, s.entries.len() - 1);
        assert!(super::is_first(&path), "the deck's song goes to the front of the maps");
    }

    #[test]
    fn a_guessed_map_says_so_and_has_no_parts() {
        let m = djsugar_engine::songmap::SongMap::guess(124.0, None, 200.0);
        assert!(m.guessed && m.sections.is_empty() && m.doors.is_empty());
        assert!(m.energy > 40 && m.energy < 80);
    }

    #[test]
    fn a_song_listed_after_the_look_is_asked_for_once() {
        use super::*;
        let (a, b, c) = (PathBuf::from("/x/mapped.mp3"), PathBuf::from("/x/waiting.mp3"), PathBuf::from("/x/new.m4a"));
        let bad = PathBuf::from("/x/broken.mp3");
        let known = HashMap::from([(a.clone(), Arc::new(SongMap::guess(120.0, None, 200.0)))]);
        let queue = VecDeque::from([b.clone()]);
        let tried = HashSet::from([bad.clone()]);
        let listed = [&a, &b, &c, &c, &bad];
        let fresh = unseen(listed.iter().map(|x| x.as_path()), &known, &queue, &tried);
        assert_eq!(fresh, vec![c], "only the song no pass has seen, once");
    }

    #[test]
    fn a_streamed_song_named_for_its_opus_is_mapped_from_the_aac_that_came() {
        let dir = std::env::temp_dir().join(format!("djsugar-map-on-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let webm = dir.join("abcdefghijk.webm");
        assert_eq!(super::on_disk(webm.clone()), webm, "nothing there: asked as it is");
        std::fs::write(dir.join("abcdefghijk.m4a"), b"x").unwrap();
        assert_eq!(super::on_disk(webm.clone()), dir.join("abcdefghijk.m4a"));
        std::fs::write(&webm, b"x").unwrap();
        assert_eq!(super::on_disk(webm.clone()), webm, "the opus once it is here");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
