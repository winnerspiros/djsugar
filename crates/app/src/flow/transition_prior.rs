//! Where real DJs put a transition, from `flow-train/data/transition_prior.json` (or `flow_transition_prior.json`
//! in the app folder): the section and share of A it leaves from, of B it enters on, and how many bars it lasts,
//! by genre and tempo. EDM songs read the DJ-mix shares, sung songs (verse, chorus) Harmonix's.

use super::structure::Label;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The measured default.
pub const DEFAULT: &str = include_str!("../../../../flow-train/data/transition_prior.json");

/// A share histogram: bin edges and each bin's share.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hist {
    pub edges: Vec<f64>,
    pub frac: Vec<f64>,
}

impl Hist {
    fn of(v: &serde_json::Value) -> Hist {
        let nums = |k: &str| v[k].as_array().into_iter().flatten().filter_map(serde_json::Value::as_f64).collect();
        Hist { edges: nums("edges"), frac: nums("frac") }
    }

    fn or(self, other: Hist) -> Hist {
        if self.frac.is_empty() { other } else { self }
    }

    /// The density at `x` against an even spread (1 where the data has no bins).
    pub fn lift(&self, x: f64) -> f64 {
        let bins = self.frac.len();
        if bins == 0 || self.edges.len() != bins + 1 {
            return 1.0;
        }
        let last = if x < self.edges[0] { 0 } else { bins - 1 };
        let k = self.edges.windows(2).position(|w| x >= w[0] && x < w[1]).unwrap_or(last);
        let width = (self.edges[k + 1] - self.edges[k]) / (self.edges[bins] - self.edges[0]).max(1e-9);
        self.frac[k] / width.max(1e-9)
    }
}

/// Bars a blend lasts: quartiles.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Length {
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransitionPrior {
    /// Section A starts leaving from, and B enters on, by Flow's label (DJ mixes; Harmonix for sung songs).
    pub a_label: HashMap<Label, f64>,
    pub b_label: HashMap<Label, f64>,
    pub a_label_sung: HashMap<Label, f64>,
    pub b_label_sung: HashMap<Label, f64>,
    /// Share of A where it starts leaving, of B where it enters.
    pub a_frac: Hist,
    pub b_frac: Hist,
    pub length: Length,
    pub by_genre: HashMap<String, Length>,
    /// Tempo bands (low, high BPM) and their lengths.
    pub by_bpm: Vec<(f64, f64, Length)>,
}

fn label(name: &str) -> Option<Label> {
    let n = name.replace('-', "");
    Label::ALL.into_iter().find(|l| l.name().replace('-', "") == n)
}

fn labels(v: &serde_json::Value) -> HashMap<Label, f64> {
    let mut m = HashMap::new();
    for (k, x) in v.as_object().into_iter().flatten() {
        if let (Some(l), Some(x)) = (label(k), x.as_f64()) {
            *m.entry(l).or_insert(0.0) += x;
        }
    }
    m
}

fn length(v: &serde_json::Value) -> Option<Length> {
    let q = |k: &str| v[k].as_f64();
    Some(Length { p25: q("p25")?, p50: q("p50")?, p75: q("p75")? })
}

impl TransitionPrior {
    /// Reads the JSON; missing fields stay empty (every place then even, as if no data).
    pub fn parse(text: &str) -> TransitionPrior {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let (s, h) = (&v["sections"], &v["section_stats"]["harmonix"]["label_at_cue"]);
        let lb = &v["length_bars"];
        let by_bpm = lb["by_bpm_band"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, x)| {
                let (lo, hi) = k.split_once('-')?;
                Some((lo.parse().ok()?, hi.parse().ok()?, length(x)?))
            })
            .collect();
        TransitionPrior {
            a_label: labels(&s["a_start_label"]),
            b_label: labels(&s["b_in_label"]),
            a_label_sung: labels(&h["a_start_p50"]),
            b_label_sung: labels(&h["b_in_p50"]),
            a_frac: Hist::of(&v["cue"]["a_start_frac_hist"]).or(Hist::of(&v["cue"]["a_out_frac_hist"])),
            b_frac: Hist::of(&v["cue"]["b_in_frac_hist"]),
            length: length(&lb["all"]).unwrap_or(Length { p25: 8.0, p50: 16.0, p75: 32.0 }),
            by_genre: lb["by_genre"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, x)| Some((k.clone(), length(x)?)))
                .collect(),
            by_bpm,
        }
    }

    /// The owner's file in the app's folder if there is one, else the default.
    pub fn load() -> TransitionPrior {
        let own = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("flow_transition_prior.json")).ok());
        TransitionPrior::parse(own.as_deref().unwrap_or(DEFAULT))
    }

    /// How likely a real DJ puts this side of a mix here, as a log lift over an even pick: `out` for A's exit,
    /// else B's entry; `label` the section it falls in, `frac` its share of the song.
    pub fn place(&self, out: bool, label: Option<Label>, frac: f64) -> f32 {
        use Label as L;
        let sung = label.is_some_and(|l| matches!(l, L::Verse | L::Chorus | L::PreChorus | L::Bridge));
        let (labels, hist) = match (out, sung) {
            (true, false) => (&self.a_label, &self.a_frac),
            (true, true) => (&self.a_label_sung, &self.a_frac),
            (false, false) => (&self.b_label, &self.b_frac),
            (false, true) => (&self.b_label_sung, &self.b_frac),
        };
        let even = 1.0 / labels.len().max(1) as f64;
        let by_label = label.and_then(|l| labels.get(&l)).map_or(1.0, |p| p / even);
        ((by_label.max(0.02) * hist.lift(frac).max(0.02)).ln() / 4.0) as f32
    }

    /// The blend's bar quartiles for a genre (as the catalogue names it), else its tempo band, else all mixes.
    pub fn length_of(&self, genre: Option<&str>, bpm: f64) -> Length {
        let g = genre.map(|g| g.to_lowercase().replace([' ', '-'], "_"));
        let own = g.as_deref().and_then(|g| {
            self.by_genre.get(g).or_else(|| self.by_genre.iter().find(|(k, _)| g.contains(k.as_str())).map(|x| x.1))
        });
        let band = self.by_bpm.iter().find(|(lo, hi, _)| bpm >= *lo && bpm < *hi).map(|x| x.2);
        own.copied().or(band).unwrap_or(self.length)
    }
}

/// Snaps bars to the phrase lengths DJs blend over: 8, 16 or 32.
pub fn phrase_bars(bars: f64) -> f64 {
    [8.0, 16.0, 32.0].into_iter().min_by(|x, y| (x - bars).abs().total_cmp(&(y - bars).abs())).unwrap_or(16.0)
}

/// The prior Flow plans with, read once.
pub fn prior() -> &'static TransitionPrior {
    static P: OnceLock<TransitionPrior> = OnceLock::new();
    P.get_or_init(TransitionPrior::load)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_reads_real_djs_places() {
        let p = TransitionPrior::parse(DEFAULT);
        assert!(p.a_label[&Label::Drop] > p.a_label[&Label::Outro]);
        assert!(p.b_label[&Label::Intro] > 0.5);
        assert!(p.b_label_sung[&Label::Verse] > p.b_label_sung[&Label::Intro]);
        // A leaving from its drop late beats leaving from its intro early; B on its intro early beats late.
        assert!(p.place(true, Some(Label::Drop), 0.8) > p.place(true, Some(Label::Intro), 0.2));
        assert!(p.place(false, Some(Label::Intro), 0.05) > p.place(false, Some(Label::Drop), 0.5));
        let house = p.length_of(Some("House"), 124.0);
        let techno = p.length_of(Some("techno"), 130.0);
        assert!(house.p50 < techno.p50, "{house:?} {techno:?}");
        assert_eq!(phrase_bars(house.p50), 16.0);
    }
}
