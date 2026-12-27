//! Which song a DJ would play next, from the selector learned on MixesDB tracklists (`flow_select`,
//! docs/flow/AI_DJ.md): artists and songs as hashed ids, the last songs of the set as the query.

use super::sequence::Song;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const NAME: &str = "flow_select";
/// Songs of the set the query reads, newest first, and candidates per call.
pub const CTX: usize = 4;
pub const CANDS: usize = 200;
const BUCKETS: u32 = 1 << 16;
/// Genre families in the trainer's order; the last index is any other.
const FAMS: [&str; 17] = [
    "drum & bass",
    "jungle",
    "dubstep",
    "trance",
    "techno",
    "tech house",
    "deep house",
    "progressive",
    "house",
    "disco",
    "hip hop",
    "hardstyle",
    "hardcore",
    "breakbeat",
    "electro",
    "minimal",
    "ambient",
];

/// Lower case, letters and digits only, single spaces.
fn norm(s: &str) -> String {
    let low: String = s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    low.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first named artist: before a featured, versus or presenting one, a comma or a slash.
fn main_artist(a: &str) -> String {
    let mut cut = a.len();
    for (i, _) in a.char_indices() {
        let rest = &a[i..];
        let joiner =
            [" feat ", " feat. ", " ft ", " ft. ", " featuring ", " vs ", " vs. ", " pres ", " pres. "].iter().any(
                |j| rest.len() >= j.len() && rest.is_char_boundary(j.len()) && rest[..j.len()].eq_ignore_ascii_case(j),
            );
        if joiner || rest.starts_with(',') || rest.starts_with('/') {
            cut = i;
            break;
        }
    }
    norm(&a[..cut])
}

/// The title before any bracket, so remixes and edits share it.
fn base_title(t: &str) -> String {
    norm(&t[..t.find(['(', '[']).unwrap_or(t.len())])
}

fn fnv(s: &str) -> u32 {
    s.bytes().fold(0x811C_9DC5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// The song's artist and song ids, None when either is unknown.
pub fn ids(s: &Song) -> Option<[f32; 2]> {
    let who = if s.who.is_empty() { &s.artist } else { &s.who };
    let (a, t) = (main_artist(who), base_title(&s.title));
    if a.is_empty() || t.is_empty() {
        return None;
    }
    Some([(fnv(&a) % BUCKETS) as f32, (fnv(&format!("{a}|{t}")) % BUCKETS) as f32])
}

fn family(genre: &str) -> usize {
    let g = genre.to_lowercase();
    FAMS.iter().position(|f| g.contains(f)).unwrap_or(FAMS.len())
}

fn dir() -> Option<PathBuf> {
    Some(djsugar_engine::cache::models_dir()?.join("flow"))
}

fn spec() -> djsugar_infer::Spec {
    djsugar_infer::Spec { name: NAME.into(), inputs: vec![vec![1, CTX, 2], vec![1, 1], vec![1, CANDS, 2]] }
}

fn session() -> Option<&'static dyn djsugar_infer::Session> {
    static OPENED: OnceLock<Box<dyn djsugar_infer::Session>> = OnceLock::new();
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    if let Some(s) = OPENED.get() {
        return Some(s.as_ref());
    }
    {
        let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
            return None;
        }
        *asked = Some(Instant::now());
    }
    super::critic::fetch(NAME);
    let dir = dir()?;
    if !dir.join(format!("{NAME}.rten")).exists() {
        return None;
    }
    match djsugar_infer::Backend::open(&djsugar_infer::rten::Rten, &spec(), &dir) {
        Ok(s) => Some(OPENED.get_or_init(|| s).as_ref()),
        Err(e) => {
            crate::log::note(&format!("flow: {NAME} would not open: {e}"));
            None
        }
    }
}

/// The model's inputs: the set's last songs (newest first), the genre, and the candidates padded to [`CANDS`].
pub fn inputs(recent: &[&Song], genre: &str, cands: &[&Song]) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut c = vec![-1.0; CTX * 2];
    for (k, s) in recent.iter().take(CTX).enumerate() {
        if let Some(v) = ids(s) {
            c[k * 2..k * 2 + 2].copy_from_slice(&v);
        }
    }
    let mut x = vec![-1.0; CANDS * 2];
    for (k, s) in cands.iter().take(CANDS).enumerate() {
        if let Some(v) = ids(s) {
            x[k * 2..k * 2 + 2].copy_from_slice(&v);
        }
    }
    (c, vec![family(genre) as f32], x)
}

/// Log shares over the candidates (at most [`CANDS`]) of being played next; None without the model.
pub fn shares(sess: &dyn djsugar_infer::Session, recent: &[&Song], genre: &str, cands: &[&Song]) -> Option<Vec<f32>> {
    let n = cands.len().min(CANDS);
    let (c, g, x) = inputs(recent, genre, cands);
    let out = sess.run(&[(&[1, CTX, 2], &c), (&[1, 1], &g), (&[1, CANDS, 2], &x)]).ok()?;
    let raw = out.first()?;
    (raw.len() >= n && raw.iter().all(|v| v.is_finite())).then(|| super::learned::log_shares(raw, n))
}

/// [`shares`] through the downloaded model, None until it is on hand.
pub fn next(recent: &[&Song], genre: &str, cands: &[&Song]) -> Option<Vec<f32>> {
    shares(session()?, recent, genre, cands)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(who: &str, title: &str) -> Song {
        Song { who: who.into(), title: title.into(), ..Song::default() }
    }

    #[test]
    fn ids_match_the_trainer() {
        // Values from the trainer's prep_s.py for the same strings.
        assert_eq!(main_artist("Tiësto feat. Nelly Furtado"), "tiësto");
        assert_eq!(main_artist("Above & Beyond"), "above beyond");
        assert_eq!(base_title("Adagio For Strings (Original Mix)"), "adagio for strings");
        assert_eq!(fnv("above beyond") % BUCKETS, 0x2db9);
        assert!(ids(&song("", "x")).is_none());
        assert_eq!(family("Tech House"), 5);
    }

    /// The released model's first four scores for the input below, from the trainer's export_s.py.
    const WANT: [f32; 4] = [4.664_352, -0.660_871_4, 1.735_257_4, 3.963_332_7];

    /// Opens the exported model in rten when `FLOW_SELECT_DIR` names its folder, and checks the trainer's scores.
    #[test]
    fn the_exported_model_opens_in_rten() {
        let Some(dir) = std::env::var_os("FLOW_SELECT_DIR") else { return };
        let s = djsugar_infer::Backend::open(&djsugar_infer::rten::Rten, &spec(), std::path::Path::new(&dir)).unwrap();
        let mut c = vec![-1.0; CTX * 2];
        c[..4].copy_from_slice(&[5.0, 7.0, 9.0, 11.0]);
        let mut x: Vec<f32> = (0..CANDS).flat_map(|i| [i as f32 * 3.0, i as f32 * 5.0]).collect();
        x[..2].copy_from_slice(&[5.0, 13.0]);
        let out = s.run(&[(&[1, CTX, 2], &c), (&[1, 1], &[4.0]), (&[1, CANDS, 2], &x)]).unwrap();
        assert!(out[0].len() >= WANT.len());
        for (a, b) in out[0].iter().zip(&WANT) {
            assert!((a - b).abs() < 1e-3, "{a} vs {b}");
        }
    }
}
