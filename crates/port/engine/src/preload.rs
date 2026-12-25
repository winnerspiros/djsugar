//! The models every song needs, loaded from the launch on behind the first frame so no song or button waits on
//! one: Beat This! first, as every song wants beats, then the stems and the aligner. Ahead loads wait while the
//! phone is hot, they are not dropped; the models' own idle release still lets them go.

/// A model loaded ahead of its first job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    Beats,
    Stems,
    Aligner,
}

/// The models loaded ahead, in their order.
pub const ORDER: [Model; 3] = [Model::Beats, Model::Stems, Model::Aligner];

/// The heat at which ahead loads wait for the phone to cool.
pub const HOT: u8 = 2;

/// Whether an ahead load waits now, at `heat`.
pub fn deferred(heat: u8) -> bool {
    heat >= HOT
}

/// Loads [`ORDER`] on one low-priority thread, one model at a time, each once its parts are on hand (so a download
/// that ends later is followed). The stems are this device's, m8w or HTDemucs, never both; the aligner is our CTC
/// (MMS8) on the phone's chip. Called at launch and as the DJ view opens.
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
        while done.len() < ORDER.len() && began.elapsed() < std::time::Duration::from_secs(600) {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if deferred(crate::background::heat()) || crate::background::held_for_heat() {
                continue;
            }
            // The first not yet loaded whose parts are here; one whose parts are not lets the next go ahead.
            for m in ORDER.into_iter().filter(|m| !done.contains(m)) {
                crate::background::pause_while_away("models");
                if load(m) {
                    done.push(m);
                    // The next waits a while, so loads do not heat the phone or pile up in memory at once.
                    std::thread::sleep(std::time::Duration::from_secs(8));
                    break;
                }
            }
        }
        LOADING.store(false, Relaxed);
    });
}

/// Loads `m` if its parts are on hand: true once it is loaded or handed to its own loader.
fn load(m: Model) -> bool {
    match m {
        Model::Beats => crate::beatthis::load_ahead(),
        Model::Stems => crate::separation::load_ahead(),
        Model::Aligner => {
            crate::aligner::preload();
            crate::aligner::ctc_ready()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_load_first() {
        assert_eq!(ORDER, [Model::Beats, Model::Stems, Model::Aligner]);
    }

    #[test]
    fn hot_loads_wait() {
        assert!(!deferred(0));
        assert!(!deferred(1));
        assert!(deferred(2));
        assert!(deferred(3));
    }
}
