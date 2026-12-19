//! Every song's map, kept on disk beside its analysis and in memory once read, and the background pass that maps
//! the library one song at a time under the heat rules.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use djsugar_engine::songmap::{self, SongMap};

/// From this heat level up the pass waits: maps are for later, and at heat 2 during play they took a third to
/// two thirds of a core on the owner's phone.
const HOLD_HEAT: u8 = 2;

/// Why the pass should wait now, if it should: a deck loading, a mix under way, or the phone warm.
fn held(loading: bool, mix: bool, heat: u8) -> Option<&'static str> {
    if loading {
        Some("a deck is loading")
    } else if mix {
        Some("a mix is under way")
    } else if heat >= HOLD_HEAT {
        Some("the phone is warm")
    } else {
        None
    }
}

fn held_now() -> Option<&'static str> {
    use djsugar_engine::background as bg;
    held(crate::estimate::loading(), bg::mix_under_way(), bg::heat())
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
pub fn want(mut paths: Vec<PathBuf>) {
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
    let (mut made, mut read, mut ms) = (0u32, 0u32, 0u128);
    loop {
        let path = {
            let mut q = lock(&p.queue);
            loop {
                if let Some(x) = q.pop_front() {
                    break x;
                }
                if made + read > 0 {
                    crate::log::note(&format!("song maps: {made} made in {ms} ms, {read} read from disk, all done"));
                    (made, read, ms) = (0, 0, 0);
                }
                q = p.wake.wait(q).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let map = match songmap::kept(&path) {
            Some(m) => {
                read += 1;
                Some(m)
            }
            None if songmap::refused(&path) => {
                lock(&p.tried).insert(path.clone());
                None
            }
            None => {
                // Waits while a deck loads, while a mix plays and while the phone is warm; a share of the time below.
                if let Some(why) = held_now() {
                    let t = std::time::Instant::now();
                    crate::log::note(&format!("song maps wait: {why}"));
                    while held_now().is_some() {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    crate::log::note(&format!("song maps go on after {} ms waiting", t.elapsed().as_millis()));
                }
                pace.between(false, || true);
                // Song by song, after any work for a song heard: one heavy job at a time on a phone.
                let _turn = djsugar_engine::background::turn(djsugar_engine::background::Work::Maps);
                let t = std::time::Instant::now();
                // A map begun stops only when hot (heat 3): stopped, it is lost until the next launch.
                match songmap::map_file(&path, || djsugar_engine::background::heat() < 3) {
                    Ok(m) => {
                        let grid = djsugar_engine::cache::load(&path).is_some_and(|a| a.bpm > 0.0);
                        crate::log::note(&format!(
                            "song map of {} made in {} ms for a {:.0} s song, its beats {}, on the CPU",
                            path.display(),
                            t.elapsed().as_millis(),
                            m.duration,
                            if grid { "from the kept Beat This! grid" } else { "found by the map's own tempo finder" }
                        ));
                        songmap::keep(&path, &m);
                        made += 1;
                        ms += t.elapsed().as_millis();
                        Some(m)
                    }
                    Err(e) => {
                        crate::log::note(&format!("song map of {} not made: {e}", path.display()));
                        if e == songmap::REFUSED {
                            songmap::refuse(&path);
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

/// Puts a made map in, as the pass does.
#[cfg(test)]
pub fn put(path: &Path, map: SongMap) {
    lock(&pass().maps).insert(path.to_path_buf(), Arc::new(map));
}

#[cfg(test)]
mod tests {
    #[test]
    fn maps_hold_during_a_mix_and_from_heat_two() {
        use super::held;
        assert_eq!(held(false, false, 1), None, "cool and quiet: maps are made");
        assert_eq!(held(false, false, 2), Some("the phone is warm"), "heat 2 holds now, where 3 did before");
        assert_eq!(held(false, true, 0), Some("a mix is under way"), "the player's own mix has the phone");
        assert_eq!(held(true, false, 0), Some("a deck is loading"));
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
}
