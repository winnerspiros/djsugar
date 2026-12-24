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

/// Loads what the DJ view wants ahead, on a low-priority thread: HTDemucs first, as the view's stems start on it.
/// Called the moment the view opens; once at a time.
pub fn dj_view() {
    static LOADING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::Relaxed;
    if LOADING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        crate::background::lower_priority();
        let mut said = false;
        while deferred(crate::background::heat()) || crate::background::held_for_heat() {
            if !said {
                crate::note("models: the DJ view's wait for the phone to cool before loading");
                said = true;
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        // Left for the player meanwhile: its own needs load there.
        if !crate::background::player() {
            for m in wanted(true, false) {
                match m {
                    Model::Stems => crate::separation::load_ahead(),
                    Model::Beats => crate::beatthis::load_ahead(),
                    Model::Aligner => crate::aligner::preload(),
                    Model::Restorer => {}
                }
            }
        }
        LOADING.store(false, Relaxed);
    });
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
