//! How often a DJ makes each move, which go together and how many controls move at once, read from
//! `flow-train/data/move_prior.json` (made by `flow-train/scripts/move_prior.py` from DJ Norita's decoded actions);
//! a copy named `flow_move_prior.json` in the app's folder replaces it. Flow's draws take their odds from it, with
//! a tunable share (`innovation`, or `FLOW_INNOVATION`) left to moves the data never shows.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The measured default.
pub const DEFAULT: &str = include_str!("../../../../flow-train/data/move_prior.json");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MovePrior {
    /// Moves a minute by the decoder's type (`fader`, `stem_mute`, `reverb`, `eq`, ...).
    pub per_min: HashMap<String, f64>,
    /// Every action a minute, any confidence (how busy she is as the decoder counts it).
    pub actions_per_min: f64,
    /// Share of stem mutes on each stem: drums, bass, other, vocals.
    pub stem_mute: [f64; 4],
    /// Half-beats where n controls move together, by n - 1.
    pub at_once: Vec<f64>,
    /// Lift of two types moving in the same half-beat, keyed by the pair in name order.
    pub pair: HashMap<(String, String), f64>,
    /// Share of effect tails thrown on a vocal tail.
    pub vocal_tail: f64,
    /// Share of each draw left to moves the data has no rate for.
    pub innovation: f64,
    pub source: String,
}

impl MovePrior {
    /// Reads the JSON; missing fields stay empty (every draw then even, as if no data).
    pub fn parse(text: &str) -> MovePrior {
        let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let nums = |k: &str| -> Vec<(String, f64)> {
            v[k].as_object().into_iter().flatten().filter_map(|(k, x)| Some((k.clone(), x.as_f64()?))).collect()
        };
        let mut at_once = Vec::new();
        for (n, c) in nums("at_once") {
            if let Ok(n) = n.parse::<usize>()
                && n >= 1
            {
                at_once.resize(at_once.len().max(n), 0.0);
                at_once[n - 1] = c;
            }
        }
        let pair = nums("pair")
            .into_iter()
            .filter_map(|(k, x)| {
                let (i, j) = k.split_once('.')?;
                Some((key(i, j), x))
            })
            .collect();
        let innovation = std::env::var("FLOW_INNOVATION").ok().and_then(|s| s.parse().ok());
        let mut stem_mute = [0.0; 4];
        for (k, s) in ["drums", "bass", "other", "vocals"].iter().enumerate() {
            stem_mute[k] = v["stem_mute"][s].as_f64().unwrap_or(0.0);
        }
        MovePrior {
            actions_per_min: v["actions_per_min"].as_f64().unwrap_or(0.0),
            stem_mute,
            per_min: nums("per_min").into_iter().collect(),
            at_once,
            pair,
            vocal_tail: v["vocal_tail"].as_f64().unwrap_or(0.0),
            innovation: innovation.or(v["innovation"].as_f64()).unwrap_or(0.1).clamp(0.0, 1.0),
            source: v["source"].as_str().unwrap_or_default().to_string(),
        }
    }

    /// The owner's file in the app's folder if there is one, else the default.
    pub fn load() -> MovePrior {
        let own = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("flow_move_prior.json")).ok());
        MovePrior::parse(own.as_deref().unwrap_or(DEFAULT))
    }

    /// Moves a minute of these types together.
    pub fn rate(&self, types: &[&str]) -> f64 {
        types.iter().filter_map(|t| self.per_min.get(*t)).sum()
    }

    /// How much likelier `j` is with `i` moving too: 1 where the data has no pairing.
    pub fn lift(&self, i: &str, j: &str) -> f64 {
        if i == j { 1.0 } else { self.pair.get(&key(i, j)).copied().unwrap_or(1.0) }
    }

    /// Whether the data pairs these two types at all.
    pub fn paired(&self, i: &str, j: &str) -> bool {
        self.pair.contains_key(&key(i, j))
    }

    /// A stem for a mute by her shares, `r` uniform in 0..1; even where the data has none.
    pub fn mute_stem(&self, r: f32) -> u8 {
        let n: f64 = self.stem_mute.iter().sum();
        if n <= 0.0 {
            return ((r * 4.0) as u8).min(3);
        }
        let mut left = f64::from(r) * n;
        for (k, s) in self.stem_mute.iter().enumerate() {
            left -= s;
            if left < 0.0 {
                return k as u8;
            }
        }
        3
    }

    /// Controls at once, on average where any moves, and at most.
    pub fn at_once_mean(&self) -> Option<f64> {
        let n: f64 = self.at_once.iter().sum();
        (n > 0.0).then(|| self.at_once.iter().enumerate().map(|(k, c)| (k + 1) as f64 * c).sum::<f64>() / n)
    }

    pub fn at_once_most(&self) -> Option<usize> {
        self.at_once.iter().rposition(|&c| c > 0.0).map(|k| k + 1)
    }

    /// Each option's odds: a measured option by its types' rate (times its lifts with the types already moving),
    /// sharing `1 - innovation`; an unmeasured one (no types, or none with a rate) an even part of `innovation`.
    pub fn odds(&self, options: &[&[&str]], moving: &[&str]) -> Vec<f64> {
        let w: Vec<f64> = options
            .iter()
            .map(|types| {
                types
                    .iter()
                    .map(|t| {
                        self.per_min.get(*t).copied().unwrap_or(0.0)
                            * moving.iter().map(|m| self.lift(m, t)).product::<f64>()
                    })
                    .sum()
            })
            .collect();
        let known: f64 = w.iter().sum();
        let new = w.iter().filter(|&&x| x <= 0.0).count();
        if known <= 0.0 {
            return vec![1.0 / options.len().max(1) as f64; options.len()];
        }
        let share = if new == 0 { 0.0 } else { self.innovation };
        w.iter().map(|&x| if x > 0.0 { (1.0 - share) * x / known } else { share / new as f64 }).collect()
    }

    /// The option `r` (uniform in 0..1) falls on by [`Self::odds`].
    pub fn pick(&self, options: &[&[&str]], moving: &[&str], r: f32) -> usize {
        let mut left = f64::from(r);
        let odds = self.odds(options, moving);
        for (k, p) in odds.iter().enumerate() {
            left -= p;
            if left < 0.0 {
                return k;
            }
        }
        odds.iter().rposition(|&p| p > 0.0).unwrap_or(0)
    }
}

fn key(i: &str, j: &str) -> (String, String) {
    if i <= j { (i.to_string(), j.to_string()) } else { (j.to_string(), i.to_string()) }
}

/// The prior Flow plays by, loaded once.
pub fn get() -> &'static MovePrior {
    static P: OnceLock<MovePrior> = OnceLock::new();
    P.get_or_init(MovePrior::load)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_reads_her_rates_and_odds_follow_them() {
        let p = MovePrior::parse(DEFAULT);
        assert!(p.rate(&["fader"]) > p.rate(&["stem_mute"]) && p.rate(&["stem_mute"]) > p.rate(&["eq"]));
        assert_eq!(p.at_once_most(), Some(5));
        let mean = p.at_once_mean().unwrap();
        assert!(mean > 1.0 && mean < 1.5, "{mean}");
        assert!(p.vocal_tail > 0.2 && p.vocal_tail < 0.4);
        let opts: [&[&str]; 3] = [&["fader"], &["eq"], &[]];
        let o = MovePrior { innovation: 0.1, ..p.clone() }.odds(&opts, &[]);
        assert!((o.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!((o[2] - 0.1).abs() < 1e-9 && o[0] > o[1]);
        // Nothing new left out when every option is measured, and every option even with no data.
        let o = p.odds(&opts[..2], &[]);
        assert!((o.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert_eq!(MovePrior::parse("{}").odds(&opts, &[]), vec![1.0 / 3.0; 3]);
        assert_eq!(p.pick(&opts, &[], 0.0), 0);
        // Her mutes are on the bass and the voice.
        let on = |s: u8| (0..100).filter(|&k| p.mute_stem(k as f32 / 100.0) == s).count();
        assert!(on(1) > 30 && on(3) > 30 && on(0) < 10, "{:?}", p.stem_mute);
        assert_eq!(p.pick(&opts, &[], 0.999), 2);
    }
}
