//! What Prepare, the automix and related songs know about songs: each song's map (sections, singing, places to
//! mix, loops), the chemistry between two songs, and sets built from them. No drawing here.

pub mod chem;
pub mod map;
pub mod mix;
pub mod set;

pub use chem::{Chem, Curve, Join, Style, Traits};
pub use djsugar_engine::songmap::SongMap;
pub use set::{Set, Sets};

/// The engine's key for a key the library holds.
pub fn key_of(k: sugar_analysis::Key) -> djsugar_engine::key::Key {
    djsugar_engine::key::Key { tonic: k.tonic, minor: k.minor }
}

/// A mapped song's traits and map, by its file and artist; None until the song is mapped.
pub fn traits_of(path: &std::path::Path, artist: &str) -> Option<(Traits, std::sync::Arc<SongMap>)> {
    let m = map::get(path)?;
    Some((Traits::of(&m, artist, None), m))
}

/// Where the automix leaves `out` for `inn` when both are mapped: the start and length in seconds of `out`.
/// Said in the log once for each pair, as this is asked every frame.
pub fn planned_mix(out: (&std::path::Path, &str), inn: (&std::path::Path, &str)) -> Option<(f64, f64)> {
    let ((ta, ma), (tb, mb)) = (traits_of(out.0, out.1)?, traits_of(inn.0, inn.1)?);
    let c = chem::chem(&ta, &tb, Some(&ma), Some(&mb), None, Curve::Hold);
    if c.join.style != Style::Blend {
        return None;
    }
    let bar = ma.bar_seconds();
    let start = ma.bars.get(c.join.out_bar as usize)?.start;
    let told = format!("{}>{}", out.0.display(), inn.0.display());
    let mut last = lock(&TOLD);
    if *last != told {
        crate::log::note(&format!(
            "automix plans a {}-bar blend from {:.1} s by the songs' maps, chemistry {:.2}: {}",
            c.join.bars,
            start,
            c.score,
            c.reasons.join("; ")
        ));
        *last = told;
    }
    Some((start, f64::from(c.join.bars) * bar))
}

static TOLD: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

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
