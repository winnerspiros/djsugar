//! What Prepare, the automix and related songs know about songs: each song's map (sections, singing, places to
//! mix, loops), the chemistry between two songs, and sets built from them. No drawing here.

pub mod arrange;
pub mod autocue;
pub mod autofix;
pub mod chem;
pub mod inbox;
pub mod make;
pub mod map;
pub mod marks;
pub mod mix;
pub mod notes;
pub mod query;
pub mod ready;
pub mod set;
pub mod sources;
pub mod steer;

pub use chem::{Chem, Curve, Join, Style, Traits};
pub use djsugar_engine::songmap::SongMap;
pub use set::{Set, Sets};

/// A mapped song's traits and map, by its file and artist; None until the song is mapped.
pub fn traits_of(path: &std::path::Path, artist: &str) -> Option<(Traits, std::sync::Arc<SongMap>)> {
    let m = map::get(path)?;
    Some((Traits::of(&m, artist, None), m))
}

/// Where the automix leaves `out` for `inn` when both are mapped: the start and length in seconds of `out`.
/// Asked every frame, so worked out and said in the log once for each pair of songs and maps.
pub fn planned_mix(out: (&std::path::Path, &str), inn: (&std::path::Path, &str)) -> Option<(f64, f64)> {
    let (ma, mb) = (map::get(out.0)?, map::get(inn.0)?);
    let maps = (std::sync::Arc::as_ptr(&ma) as usize, std::sync::Arc::as_ptr(&mb) as usize);
    let mut kept = lock(&PLANNED);
    if let Some(p) = kept.as_ref().filter(|p| p.maps == maps && p.out == out.0 && p.inn == inn.0) {
        return p.plan;
    }
    let plan = plan_mix(out.1, inn.1, &ma, &mb);
    *kept = Some(Planned { out: out.0.to_path_buf(), inn: inn.0.to_path_buf(), maps, plan });
    plan
}

fn plan_mix(out: &str, inn: &str, ma: &std::sync::Arc<SongMap>, mb: &std::sync::Arc<SongMap>) -> Option<(f64, f64)> {
    let (ta, tb) = (Traits::of(ma, out, None), Traits::of(mb, inn, None));
    let c = chem::chem(&ta, &tb, Some(ma), Some(mb), None, Curve::Hold);
    if c.join.style != Style::Blend {
        return None;
    }
    let start = ma.bars.get(c.join.out_bar as usize)?.start;
    crate::log::note(&format!(
        "automix plans a {}-bar blend from {:.1} s by the songs' maps, chemistry {:.2}: {}",
        c.join.bars,
        start,
        c.score,
        c.reasons.join("; ")
    ));
    Some((start, f64::from(c.join.bars) * ma.bar_seconds()))
}

/// The last pair `planned_mix` worked out, by its files and the maps it read.
struct Planned {
    out: std::path::PathBuf,
    inn: std::path::PathBuf,
    maps: (usize, usize),
    plan: Option<(f64, f64)>,
}

static PLANNED: std::sync::Mutex<Option<Planned>> = std::sync::Mutex::new(None);

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An order for songs after `from` by chemistry, each next the best follower of the one before; None unless
/// every song is mapped. Each choice is said in the log.
pub fn chain(from: &Traits, songs: &[Option<Traits>]) -> Option<Vec<usize>> {
    let songs: Vec<&Traits> = songs.iter().map(Option::as_ref).collect::<Option<_>>()?;
    let mut left: Vec<usize> = (0..songs.len()).collect();
    let (mut out, mut at) = (Vec::new(), from);
    while !left.is_empty() {
        let score = |i: usize| chem::quick(at, songs[i], Curve::Hold);
        let k = (0..left.len()).max_by(|&x, &y| score(left[x]).total_cmp(&score(left[y])).then(y.cmp(&x)))?;
        let c = chem::chem(at, songs[left[k]], None, None, None, Curve::Hold);
        crate::log::note(&format!(
            "automix puts song {} next, chemistry {:.2}: {}",
            left[k] + 1,
            c.score,
            c.reasons.join("; ")
        ));
        at = songs[left[k]];
        out.push(left.remove(k));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::chem::tests::traits;

    #[test]
    fn the_chain_follows_the_wheel_and_waits_for_maps() {
        let from = traits(124.0, 9, true, 0.5);
        let songs = vec![
            Some(traits(124.0, 3, true, 0.5)),
            Some(traits(124.0, 4, true, 0.5)),
            Some(traits(124.0, 9, true, 0.5)),
        ];
        assert_eq!(super::chain(&from, &songs), Some(vec![2, 1, 0]));
        assert_eq!(super::chain(&from, &[None, songs[0].clone()]), None);
    }
}
