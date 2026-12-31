//! Offline rendering: the whole mix, one track's stem, or a freeze that swaps a track's instrument and inserts
//! for the audio they make (thawed back on [`unfreeze`]).

use crate::Setup;
use crate::engine::{Command, connect};
use crate::graph::Tap;
use crate::project::{Clip, ClipBody, Frozen, Project, SampleRef, TrackSource};
use crate::sample::{Bank, Sample};
use crate::tempo::Tick;

/// What to render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Master,
    /// A track after its inserts, before its fader: what a freeze keeps.
    Dry(u16),
    /// A track after its fader and pan: a stem.
    Stem(u16),
}

/// Renders `from..to` ticks, plus `tail` seconds for echoes and reverb to ring out.
pub fn render(p: &Project, bank: &Bank, setup: &Setup, target: Target, (from, to): (Tick, Tick), tail: f32) -> Sample {
    let rate = setup.sample_rate;
    let (studio, mut engine) = connect(p, bank, Setup { offline: true, ..setup.clone() });
    let index = |id| p.tracks.iter().position(|t| t.id == id);
    engine.graph_mut().tap = match target {
        Target::Master => Tap::Master,
        Target::Dry(id) => index(id).map_or(Tap::Master, Tap::PreFader),
        Target::Stem(id) => index(id).map_or(Tap::Master, Tap::PostFader),
    };
    engine.graph_mut().looped = None;
    let mut tempo = p.tempo.clone();
    tempo.prepare(f64::from(rate));
    let a = tempo.sample_at(from as f64);
    let frames = (tempo.sample_at(to.max(from) as f64) - a + f64::from(tail * rate)).max(0.0) as usize;
    studio.send(Command::Locate(from));
    studio.send(Command::Play);
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    engine.process_planar(&mut left, &mut right);
    Sample { rate, left, right }
}

/// Replaces the track's sound with a rendering of it, keeping what made it for [`unfreeze`]. Returns the new sample id.
pub fn freeze(p: &mut Project, bank: &mut Bank, setup: &Setup, track: u16) -> Option<u32> {
    let t = p.track(track)?;
    if t.frozen.is_some() {
        return None;
    }
    let end = p.end();
    let audio = render(p, bank, setup, Target::Dry(track), (0, end), 2.0);
    let id = bank.free_id().max(p.samples.iter().map(|s| s.id + 1).max().unwrap_or(1));
    bank.insert(id, audio);
    let name = format!("{} (frozen)", t.name);
    p.samples.push(SampleRef { id, name, path: None });
    let tail = (p.tempo.bar()).max(1);
    let t = p.track_mut(track)?;
    let kept = Frozen {
        source: std::mem::replace(&mut t.source, TrackSource::Audio),
        clips: std::mem::take(&mut t.clips),
        inserts: std::mem::take(&mut t.strip.inserts),
    };
    t.frozen = Some(Box::new(kept));
    t.clips.push(Clip { start: 0, len: end + tail, body: ClipBody::Audio { sample: id, offset: 0, gain_db: 0.0 } });
    Some(id)
}

/// Puts back what [`freeze`] replaced; the frozen audio stays in the bank until the project lets it go.
pub fn unfreeze(p: &mut Project, track: u16) -> bool {
    let Some(t) = p.track_mut(track) else { return false };
    let Some(f) = t.frozen.take() else { return false };
    let f = *f;
    t.source = f.source;
    t.clips = f.clips;
    t.strip.inserts = f.inserts;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::{EffectKind, EffectSpec};
    use crate::instrument::{InstrumentSpec, Kind};
    use crate::project::Note;
    use crate::{PPQ, Setup};

    fn song() -> (Project, u16) {
        let mut p = Project::new("R");
        let notes = (0..4).map(|i| Note::new(i * PPQ, PPQ / 2, 57, 0.8)).collect();
        let pat = p.add_pattern("Bass", 4 * PPQ, notes);
        let t = p.add_track("Bass", TrackSource::Instrument(InstrumentSpec::new(Kind::Synth)));
        let tr = p.track_mut(t).unwrap();
        tr.clips.push(Clip { start: 0, len: 4 * PPQ, body: ClipBody::Pattern { id: pat, offset: 0 } });
        tr.strip.inserts.push(EffectSpec::new(EffectKind::Distortion));
        (p, t)
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_frozen_track_sounds_as_it_did() {
        let (mut p, t) = song();
        let mut bank = Bank::default();
        let setup = Setup::new(48_000.0);
        let before = render(&p, &bank, &setup, Target::Master, (0, 4 * PPQ), 0.0);
        freeze(&mut p, &mut bank, &setup, t).unwrap();
        assert_eq!(p.track(t).unwrap().source, TrackSource::Audio);
        let after = render(&p, &bank, &setup, Target::Master, (0, 4 * PPQ), 0.0);
        let diff = before.left.iter().zip(&after.left).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(diff < 1e-4, "{diff}");
        assert!(unfreeze(&mut p, t));
        assert_eq!(p.track(t).unwrap().strip.inserts.len(), 1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_stem_carries_its_fader() {
        let (mut p, t) = song();
        let bank = Bank::default();
        let setup = Setup::new(48_000.0);
        let full = render(&p, &bank, &setup, Target::Stem(t), (0, PPQ), 0.0);
        p.track_mut(t).unwrap().strip.gain_db = -6.0206;
        let half = render(&p, &bank, &setup, Target::Stem(t), (0, PPQ), 0.0);
        let peak = |s: &Sample| s.left[1000..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!((peak(&half) / peak(&full) - 0.5).abs() < 0.01);
    }
}
