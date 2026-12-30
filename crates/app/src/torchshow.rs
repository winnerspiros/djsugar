//! The phone's torch as a white strobe: how bright it is at a beat, from the song's part, the effect playing
//! and how many flashes a second it may make; what the heat and the battery leave it; and when to send ahead.

use crate::lights::{Music, Part};

/// Flashes a second the show plans by default: three keeps it under the photosensitive limit (WCAG 2.3.1).
pub const SAFE_RATE: f32 = 3.0;
/// Flashes a second the show plans once the owner allows fast flashes; the torch takes about ten.
pub const FAST_RATE: f32 = 10.0;

/// What a playing effect asks of the torch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fx {
    /// Echoes: a flash with fading repeats after it.
    Echo,
    /// Flanger, phaser, chorus: a slow swell up and down.
    Sweep,
    /// A filter opening: flashes that quicken as it goes.
    Rise,
    /// Gates, rolls, tremolo: the beat chopped into short flashes.
    Chop,
    /// Reverbs: a flash with a long glow after it.
    Glow,
    /// Brakes and tape stops: the light sinks.
    Fall,
}

/// The torch's part for an effect, by its name in the engine's list; none for one that only colours the sound.
pub fn fx_of(name: &str) -> Option<Fx> {
    Some(match name {
        "Echo" | "Echo Out" | "Tape Echo" | "Filter Echo" | "Rev Roll" | "Delay" | "Ping Pong" | "Helix"
        | "Bouncer" => Fx::Echo,
        "Flanger" | "Phaser" | "Chorus" | "Spiral" | "Sweep" | "Autopan" | "Barber Pole" | "Mobius" | "Formant"
        | "Ring Mod" => Fx::Sweep,
        "Filter" | "Ladder" | "Auto Filter" | "Triplet Filter" | "Peak Filter" | "Wormhole" => Fx::Rise,
        "Gate" | "Roll" | "Tremolo" | "Pump" | "Glitch" | "Bitcrusher" | "Triplet Roll" | "Reverse" => Fx::Chop,
        "Reverb" | "Hall" | "Shimmer" | "Freeze" => Fx::Glow,
        "Brake" | "Backspin" | "Tape Stop" | "Stretch" => Fx::Fall,
        _ => return None,
    })
}

/// Below this much of an effect the part of the song leads.
const FX_LEADS: f32 = 0.15;

/// Flashes per beat to run when `want` are asked: halved until `rate` a second holds, down to one a bar.
pub fn per_beat(want: f64, bpm: f32, rate: f32) -> f64 {
    let bps = f64::from(bpm.max(1.0)) / 60.0;
    let mut k = want;
    while k > 0.25 && k * bps > f64::from(rate) {
        k /= 2.0;
    }
    k
}

/// A flash `t` seconds after it began: full for `len`, then off, or with dimming a fade over `tail` seconds.
fn flash(t: f64, len: f64, tail: f64, dims: bool) -> f32 {
    match t {
        t if t < 0.0 => 0.0,
        t if t < len => 1.0,
        t if dims && tail > 0.0 => (-(t - len) / tail).exp() as f32,
        _ => 0.0,
    }
}

/// The torch's strength 0 to 1 at `beat`, for a torch of `steps` strengths, making at most `rate` flashes a second.
pub fn level(m: &Music, beat: f64, steps: i32, rate: f32) -> f32 {
    if !m.playing || m.bpm <= 0.0 {
        return 0.0;
    }
    let dims = steps > 1;
    let spb = 60.0 / f64::from(m.bpm);
    let lift = if m.energy == 0 { 0.8 } else { 0.5 + 0.05 * f32::from(m.energy.min(10)) };
    // The flashes on a grid of `k` a beat, `t` seconds into the one now and which one it is.
    let grid = |k: f64| {
        let at = beat * k;
        (at.fract() / k * spb, at.floor() as i64)
    };
    let to_drop = m.next.filter(|n| n.0 == Part::Drop).map(|n| n.1 - beat);
    if m.part == Part::Build && to_drop.is_some_and(|d| d > 0.0 && d <= 1.0) {
        return 0.0;
    }
    if m.part == Part::Drop && (0.0..1.0).contains(&(beat - m.part_at)) {
        return 1.0;
    }
    if let Some((fx, amount)) = m.fx.filter(|f| f.1 >= FX_LEADS) {
        return lift.max(0.7) * fx_level(fx, amount, beat, spb, m.bpm, rate, dims);
    }
    match m.part {
        Part::Drop => {
            let (t, n) = grid(per_beat(1.0, m.bpm, rate));
            flash(t, if n % 4 == 0 { 0.16 } else { 0.08 }, 0.12, dims)
        }
        Part::Build => {
            let span = to_drop.map_or(64.0, |d| (beat - m.part_at + d).max(4.0));
            let p = ((beat - m.part_at) / span).clamp(0.0, 1.0);
            let want = if p < 0.5 {
                1.0
            } else if p < 0.75 {
                2.0
            } else {
                4.0
            };
            let (t, _) = grid(per_beat(want, m.bpm, rate));
            (0.3 + 0.7 * p as f32) * lift * flash(t, 0.06, 0.1, dims)
        }
        Part::Break if dims => {
            let breath = 0.5 - 0.5 * (std::f64::consts::TAU * beat / 8.0).cos();
            (0.06 + 0.45 * breath as f32) * lift
        }
        Part::Break => {
            let (t, _) = grid(per_beat(0.125, m.bpm, rate));
            flash(t, 0.1, 0.0, dims)
        }
        Part::Groove => {
            let (t, n) = grid(per_beat(1.0, m.bpm, rate));
            let strong = n.rem_euclid(4) == 0;
            lift * if strong { 1.0 } else { 0.4 } * flash(t, 0.07, 0.15, dims)
        }
    }
}

/// The torch for an effect played `amount` (0 to 1) at `beat`.
fn fx_level(fx: Fx, amount: f32, beat: f64, spb: f64, bpm: f32, rate: f32, dims: bool) -> f32 {
    let grid = |k: f64| (((beat * k).fract()) / k * spb, (beat * k).floor() as i64);
    match fx {
        Fx::Echo => {
            // A flash a beat, its repeats at half beats, each kept as slow as the rate wants.
            let k = per_beat(2.0, bpm, rate);
            let (t, n) = grid(k);
            let repeat = n.rem_euclid((k as i64).max(1));
            0.6_f32.powi(repeat as i32) * flash(t, 0.07, 0.1, dims)
        }
        Fx::Sweep if dims => {
            let tri = 1.0 - ((beat / 4.0).fract() * 2.0 - 1.0).abs();
            0.12 + 0.88 * tri as f32 * amount.max(0.5)
        }
        Fx::Sweep => flash(grid(per_beat(0.5, bpm, rate)).0, 0.25, 0.0, dims),
        Fx::Rise => {
            let (t, _) = grid(per_beat(1.0 + 3.0 * f64::from(amount), bpm, rate));
            (0.4 + 0.6 * amount) * flash(t, 0.05, 0.08, dims)
        }
        Fx::Chop => {
            let k = per_beat(4.0, bpm, rate);
            flash(grid(k).0, spb / k * 0.4, 0.0, dims)
        }
        Fx::Glow => flash(grid(per_beat(0.25, bpm, rate)).0, 0.1, 1.2, dims),
        Fx::Fall => (1.0 - amount) * 0.6,
    }
}

/// The most the torch may be lit for the phone's heat (the system's 0 to 6) and its battery left (0 to 1).
pub fn budget(heat: u8, battery: Option<f32>, charging: bool) -> f32 {
    let warm = match heat {
        0 | 1 => 1.0,
        2 => 0.7,
        3 => 0.35,
        _ => 0.0,
    };
    let left = match battery {
        Some(b) if !charging && b < 0.07 => 0.0,
        Some(b) if !charging && b < 0.15 => 0.4,
        _ => 1.0,
    };
    f32::min(warm, left)
}

/// Why the torch is held back, for the note; none at full.
pub fn held_why(heat: u8, battery: Option<f32>, charging: bool) -> Option<&'static str> {
    match () {
        _ if budget(heat, None, true) < 1.0 => Some("Torch dimmed: the phone is hot"),
        _ if budget(0, battery, charging) < 1.0 => Some("Torch dimmed: the battery is low"),
        _ => None,
    }
}

/// How far ahead of the beat written now to sample the torch, in seconds: its own delay to light, less the
/// time the music takes to be heard; negative when the sound is the slower.
pub fn lead(torch: std::time::Duration, heard: f32) -> f64 {
    torch.as_secs_f64() - f64::from(heard)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(part: Part, bpm: f32) -> Music {
        Music { playing: true, bpm, part, energy: 8, ..Music::default() }
    }

    /// Flashes in any one second of the torch's levels taken every `dt` seconds: pairs of opposing changes of a
    /// tenth or more, as WCAG counts them.
    fn most_flashes(levels: &[f32], dt: f64) -> usize {
        let (mut turns, mut far, mut dir) = (Vec::new(), levels[0], 0);
        for (i, &l) in levels.iter().enumerate() {
            if (dir == 1 && l > far) || (dir == -1 && l < far) {
                far = l;
            }
            if dir != 1 && l - far >= 0.1 {
                (dir, far) = (1, l);
                turns.push(i);
            } else if dir != -1 && far - l >= 0.1 {
                (dir, far) = (-1, l);
                turns.push(i);
            }
        }
        let second = (1.0 / dt) as usize;
        (0..turns.len())
            .map(|a| turns[a..].iter().take_while(|&&t| t < turns[a] + second).count() / 2)
            .max()
            .unwrap_or(0)
    }

    fn run(m: &Music, steps: i32, rate: f32) -> Vec<f32> {
        let dt = 0.005;
        (0..4000).map(|i| level(m, i as f64 * dt * f64::from(m.bpm) / 60.0, steps, rate)).collect()
    }

    #[test]
    fn the_torch_never_flashes_more_than_three_times_a_second_by_default() {
        let fx = [Fx::Echo, Fx::Sweep, Fx::Rise, Fx::Chop, Fx::Glow, Fx::Fall];
        for bpm in [70.0, 128.0, 174.0, 200.0] {
            for part in [Part::Groove, Part::Build, Part::Drop, Part::Break] {
                for steps in [1, 5] {
                    let mut looks = vec![song(part, bpm)];
                    looks.extend(fx.iter().map(|&f| Music { fx: Some((f, 1.0)), ..song(part, bpm) }));
                    for m in looks {
                        let n = most_flashes(&run(&m, steps, SAFE_RATE), 0.005);
                        assert!(n <= 3, "{n} flashes a second at {bpm} bpm in {part:?} with {:?}", m.fx);
                    }
                }
            }
        }
    }

    #[test]
    fn fast_flashes_when_allowed_go_quicker_than_the_safe_rate() {
        let m = Music { fx: Some((Fx::Chop, 1.0)), ..song(Part::Groove, 128.0) };
        assert!(most_flashes(&run(&m, 5, FAST_RATE), 0.005) > 3);
    }

    #[test]
    fn flashes_halve_until_the_rate_holds() {
        assert_eq!(per_beat(4.0, 120.0, 3.0), 1.0);
        assert_eq!(per_beat(4.0, 120.0, 10.0), 4.0);
        assert_eq!(per_beat(1.0, 200.0, 3.0), 0.5);
        assert_eq!(per_beat(0.25, 400.0, 0.1), 0.25, "never sparser than one a bar");
    }

    #[test]
    fn a_flash_lands_on_the_beat_and_is_gone_before_the_next() {
        let m = song(Part::Drop, 120.0);
        assert_eq!(level(&m, 8.0, 1, SAFE_RATE), 1.0);
        assert_eq!(level(&m, 8.4, 1, SAFE_RATE), 0.0);
        assert_eq!(level(&m, 7.98, 1, SAFE_RATE), 0.0, "not before it");
    }

    #[test]
    fn the_build_goes_dark_for_the_last_beat_and_the_drop_hits() {
        let build = Music { part_at: 0.0, next: Some((Part::Drop, 64.0)), ..song(Part::Build, 128.0) };
        assert_eq!(level(&build, 63.5, 5, SAFE_RATE), 0.0, "blackout before the drop");
        let early = level(&build, 4.0, 5, SAFE_RATE);
        let late = level(&build, 56.0, 5, SAFE_RATE);
        assert!(late > early && early > 0.0, "the pulses rise: {early} then {late}");
        let drop = Music { part_at: 64.0, ..song(Part::Drop, 128.0) };
        assert_eq!(level(&drop, 64.5, 5, SAFE_RATE), 1.0, "held through the drop's first beat");
    }

    #[test]
    fn a_breakdown_breathes_on_a_dimming_torch() {
        let m = song(Part::Break, 120.0);
        let (low, high) = (level(&m, 0.0, 5, SAFE_RATE), level(&m, 4.0, 5, SAFE_RATE));
        assert!(high > low + 0.3, "{low} to {high}");
    }

    #[test]
    fn effects_are_mapped_by_name_and_lead_once_played_enough() {
        assert_eq!(fx_of("Echo Out"), Some(Fx::Echo));
        assert_eq!(fx_of("Flanger"), Some(Fx::Sweep));
        assert_eq!(fx_of("Auto Filter"), Some(Fx::Rise));
        assert_eq!(fx_of("Graphic EQ"), None);
        let swell = Music { fx: Some((Fx::Sweep, 1.0)), ..song(Part::Groove, 120.0) };
        assert!(level(&swell, 2.0, 5, SAFE_RATE) > 0.6, "mid-swell, between beats");
        let faint = Music { fx: Some((Fx::Sweep, 0.05)), ..song(Part::Groove, 120.0) };
        assert_eq!(
            level(&faint, 2.5, 5, SAFE_RATE),
            level(&song(Part::Groove, 120.0), 2.5, 5, SAFE_RATE),
            "the groove leads"
        );
    }

    #[test]
    fn heat_and_a_low_battery_dim_the_torch_and_a_charger_lifts_the_battery_limit() {
        assert_eq!(budget(0, Some(0.9), false), 1.0);
        assert!(budget(2, None, true) < 1.0);
        assert_eq!(budget(4, None, true), 0.0);
        assert_eq!(budget(0, Some(0.05), false), 0.0);
        assert_eq!(budget(0, Some(0.05), true), 1.0);
        assert_eq!(held_why(3, None, true), Some("Torch dimmed: the phone is hot"));
        assert_eq!(held_why(0, Some(0.1), false), Some("Torch dimmed: the battery is low"));
    }

    #[test]
    fn the_torch_is_sampled_ahead_by_its_delay_less_the_sound_s() {
        let ms = std::time::Duration::from_millis;
        assert!((lead(ms(40), 0.010) - 0.030).abs() < 1e-6);
        assert!((lead(ms(20), 0.200) + 0.180).abs() < 1e-6, "Bluetooth sound is later than the light");
    }
}
