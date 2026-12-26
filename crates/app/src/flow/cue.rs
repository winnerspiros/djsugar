//! Where real DJs cue: two tree tables (`flow_cue_in.trees`, `flow_cue_out.trees`, odj's cue_train.py from
//! Raveform's aligned mixes) score a bar of a song's form as the bar B enters on or the bar A starts to leave
//! on. Optional downloads from the `npu` release; without them the form is scored as before.

use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::structure::Structure;
use super::trees::Trees;

pub const IN: &str = "flow_cue_in.trees";
pub const OUT: &str = "flow_cue_out.trees";
/// The table's inputs, in cue_data.py's order.
pub const FEATURES: usize = 15;
/// Furthest a cue's lift goes either way, in log odds.
const CAP: f64 = 1.5;

/// A bar's inputs: where it sits in the song, its phrase and its section (labels in [`Label`] order).
///
/// [`Label`]: super::structure::Label
pub fn features(st: &Structure, bar: usize, bpm: f64) -> [f32; FEATURES] {
    let n = st.sections.iter().map(|s| s.to).max().unwrap_or(0).max(bar + 1);
    let si = st.sections.iter().position(|s| (s.from..s.to).contains(&bar)).unwrap_or(0);
    let label = |i: Option<usize>| i.and_then(|i| st.sections.get(i)).map_or(-1.0, |s| f32::from(s.label as u8));
    let (from, to, l) = st.sections.get(si).map_or((0, n, 1.0), |s| (s.from, s.to, f32::from(s.label as u8)));
    let f = |v: usize| v as f32;
    [
        f(bar) / f(n),
        f(bar),
        f(n - bar),
        f(bar % 8),
        f(bar % 16),
        f(bar % 32),
        f32::from(u8::from(bar == from)),
        f(bar.saturating_sub(from)),
        f(to.saturating_sub(bar)),
        l,
        label(Some(si + 1)),
        label(si.checked_sub(1)),
        f(si),
        f(to.saturating_sub(from)),
        bpm as f32,
    ]
}

fn dir() -> Option<std::path::PathBuf> {
    Some(djsugar_engine::cache::models_dir()?.join("flow"))
}

const URL: &str = "https://github.com/winnerspiros/djsugar/releases/download/npu";

/// Fetches both tables once on a thread of its own, at most daily while the release has none.
fn fetch() {
    let Some(dir) = dir() else { return };
    let tried = dir.join("flow_cue.tried");
    let recent = std::fs::metadata(&tried).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if cfg!(test) || (dir.join(IN).exists() && dir.join(OUT).exists()) || recent.is_some_and(|e| e.as_secs() < 86_400) {
        return;
    }
    let _ = std::thread::Builder::new().name("flow-cue".into()).spawn(move || {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&tried, b"");
        for name in [IN, OUT] {
            let part = dir.join(format!("{name}.part"));
            match sugar_net::http::download(&format!("{URL}/{name}"), &[], &part, None, 1, &|_, _| true) {
                Ok(_) => {
                    let _ = std::fs::rename(&part, dir.join(name));
                    crate::log::note(&format!("flow: {name} fetched"));
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&part);
                }
            }
        }
    });
}

/// Both tables once read; looked for again ten minutes after a miss.
fn tables() -> Option<&'static [Trees; 2]> {
    static READ: OnceLock<[Trees; 2]> = OnceLock::new();
    static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
    if let Some(t) = READ.get() {
        return Some(t);
    }
    {
        let mut asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
            return None;
        }
        *asked = Some(Instant::now());
    }
    fetch();
    let dir = dir()?;
    let read = |name: &str| {
        std::fs::read(dir.join(name)).ok().and_then(|b| Trees::parse(&b)).filter(|t| t.features() == FEATURES)
    };
    let (i, o) = (read(IN)?, read(OUT)?);
    Some(READ.get_or_init(|| [i, o]))
}

/// How much more than an average bar the tables think a DJ would cue here, in capped log odds: `enter` for B's
/// bar, else A's. None without the tables.
pub fn lift(st: &Structure, seconds: f64, bpm: f64, enter: bool) -> Option<f32> {
    let t = &tables()?[usize::from(!enter)];
    Some(lift_with(t, st, seconds, bpm))
}

fn lift_with(t: &Trees, st: &Structure, seconds: f64, bpm: f64) -> f32 {
    let bar = ((seconds - st.first) / st.bar.max(1e-3)).round().max(0.0) as usize;
    t.lift(&features(st, bar, bpm)).clamp(-CAP, CAP) as f32
}

#[cfg(test)]
mod tests {
    use super::super::structure::{Label, Section};
    use super::*;

    fn section(from: usize, to: usize, label: Label) -> Section {
        Section { from, to, label, confidence: 1.0, group: 0, energy: 0.5, vocal: 0.0, edge: None, lines: (0, 0) }
    }

    #[test]
    fn a_bar_reads_its_place_in_the_form() {
        let st = Structure {
            bar: 2.0,
            first: 0.5,
            sections: vec![section(0, 16, Label::Intro), section(16, 48, Label::Drop), section(48, 64, Label::Outro)],
            ..Structure::default()
        };
        let x = features(&st, 20, 124.0);
        assert_eq!(x[0], 20.0 / 64.0);
        assert_eq!((x[1], x[2], x[3], x[4], x[5]), (20.0, 44.0, 4.0, 4.0, 20.0));
        assert_eq!((x[6], x[7], x[8]), (0.0, 4.0, 28.0));
        assert_eq!((x[9], x[10], x[11]), (f32::from(Label::Drop as u8), f32::from(Label::Outro as u8), 0.0));
        assert_eq!((x[12], x[13], x[14]), (1.0, 32.0, 124.0));
        assert_eq!(features(&st, 16, 124.0)[6], 1.0);
    }
}
