//! Which models are loaded ahead of a song, by the view: the DJ view wants all of them at hand, the player only
//! what its songs use. Ahead loads wait while the phone is hot, they are not dropped.

/// A model loaded ahead of its first job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Stems,
    Beats,
    Restorer,
    Aligner,
}

/// The models a view loads ahead: the DJ view all; the player its beats, the restorer and, with the words shown,
/// the aligner, never HTDemucs, whose stems it does not make.
pub fn wanted(dj: bool, lyrics_shown: bool) -> Vec<Model> {
    if dj {
        return vec![Model::Stems, Model::Beats, Model::Restorer, Model::Aligner];
    }
    let mut m = vec![Model::Beats, Model::Restorer];
    if lyrics_shown {
        m.push(Model::Aligner);
    }
    m
}

/// The heat at which ahead loads wait for the phone to cool.
pub const HOT: u8 = 2;

/// Whether an ahead load waits now, at `heat`.
pub fn deferred(heat: u8) -> bool {
    heat >= HOT
}

/// Loads what the open view wants ahead, from the launch on, on one low-priority thread: one model at a time, each
/// once its parts are on hand (so a download that ends later is followed), waiting while the phone is hot. The
/// stems are whichever this device runs, m8w or HTDemucs, never both. Called at launch and as the DJ view opens.
pub fn ahead() {
    static LOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::Relaxed;
    if LOADING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        crate::background::lower_priority();
        let began = std::time::Instant::now();
        let mut done: Vec<Model> = Vec::new();
        // Ten minutes are enough for any download; a model refused on this device is not asked for for ever.
        while began.elapsed() < std::time::Duration::from_secs(600) {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if deferred(crate::background::heat()) || crate::background::held_for_heat() {
                continue;
            }
            let dj = !crate::background::player();
            let left: Vec<Model> = wanted(dj, false).into_iter().filter(|m| !done.contains(m)).collect();
            if left.is_empty() {
                break;
            }
            for m in left {
                crate::background::pause_while_away("models");
                if load(m) {
                    done.push(m);
                    // The next waits a while, so loads do not heat the phone or pile up in memory at once.
                    std::thread::sleep(std::time::Duration::from_secs(8));
                }
            }
        }
        LOADING.store(false, Relaxed);
    });
}

/// Loads `m` if its parts are on hand: true once it is loaded or left to its own loader.
fn load(m: Model) -> bool {
    match m {
        Model::Stems => crate::separation::load_ahead(),
        Model::Beats => crate::beatthis::load_ahead(),
        Model::Aligner => {
            crate::aligner::preload();
            crate::aligner::ctc_ready()
        }
        Model::Restorer => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_loads_only_what_it_uses() {
        assert_eq!(wanted(true, false), [Model::Stems, Model::Beats, Model::Restorer, Model::Aligner]);
        assert_eq!(wanted(false, false), [Model::Beats, Model::Restorer]);
        assert_eq!(wanted(false, true), [Model::Beats, Model::Restorer, Model::Aligner]);
        assert!(!wanted(false, true).contains(&Model::Stems));
    }

    #[test]
    fn hot_loads_wait() {
        assert!(!deferred(0));
        assert!(!deferred(1));
        assert!(deferred(2));
        assert!(deferred(3));
    }
}
