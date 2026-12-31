//! A channel's instrument played key by key and touch by touch and kept as a multi-sample: an SFZ with a sound file
//! for each take, held notes looped, so a heavy synth or a desktop plugin plays anywhere as a sampler.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use djsugar_engine::audio_out::{AudioFormat, write_file};
use djsugar_studio::render::renders;
use djsugar_studio::{Sample, Target, loops};

use super::render::{Decoded, RATE, TICK, setup, to_studio};
use super::{Clip, Kind, NAMES, Note, PPQ, Pattern, Play, Project, STEP, Strip, file_name};

/// The keys and touches recorded, and how long each note is held and then let ring, in seconds.
#[derive(Clone, Debug)]
pub struct Plan {
    pub keys: (u8, u8),
    pub every: u8,
    pub touches: Vec<u8>,
    pub hold: f64,
    pub ring: f64,
}

impl Default for Plan {
    fn default() -> Self {
        // C1 to C7, a take for every four keys, soft, middling and hard.
        Self { keys: (24, 96), every: 4, touches: vec![45, 90, 127], hold: 2.5, ring: 1.5 }
    }
}

/// Seconds a level is looked at over.
const LOOK: f32 = 0.01;
/// Quieter than this beside its loudest, a take is over.
const OVER: f32 = 1e-4;
/// How loud each file is made, for the quietest take to keep its detail.
const FULL: f32 = 0.9;
/// Seconds a loop's end is blended into what comes before its start.
const BLEND: f32 = 0.03;

/// A project of one channel, its takes as key and touch, and the ticks from one take to the next.
type Alone = (Project, Vec<(u8, u8)>, u32);

/// The project with channel `c` alone and plain: a pattern a take, each in a clip of its own; and the ticks between.
fn alone(p: &Project, c: usize, plan: &Plan) -> Option<Alone> {
    let mut channel = p.channels.get(c)?.clone();
    (channel.volume, channel.pan, channel.mute, channel.solo, channel.strip) = (1.0, 0.0, false, false, 0);
    (channel.layers, channel.play) = (Vec::new(), Play::default());
    let beats = |seconds: f64| seconds * f64::from(p.bpm.max(20.0)) / 60.0;
    let hold = (beats(plan.hold) * f64::from(PPQ)).round().max(1.0) as u32;
    let slot = (beats(plan.hold + plan.ring) * f64::from(PPQ) / f64::from(STEP)).ceil() as u32;
    let takes: Vec<(u8, u8)> = (plan.keys.0..=plan.keys.1)
        .step_by(usize::from(plan.every.max(1)))
        .flat_map(|k| plan.touches.iter().map(move |&t| (k, t)))
        .collect();
    let mut one = Project {
        bpm: p.bpm,
        channels: vec![channel],
        patterns: Vec::new(),
        clips: Vec::new(),
        strips: vec![Strip { volume: 1.0, ..Strip::new("Master") }],
        plugins: p.plugins.clone(),
        ..Project::default()
    };
    for (i, &(key, touch)) in takes.iter().enumerate() {
        let mut pat = Pattern::new(String::new(), 1, slot);
        pat.notes[0].push(Note::new(0, hold, key, touch));
        one.patterns.push(pat);
        one.clips.push(Clip::new(0, i as u32 * slot, slot, Kind::Pattern(i)));
    }
    Some((one, takes, slot * STEP))
}

/// A take as it is kept: its frames, its loop, and how long it takes to die away once let go, in seconds.
struct Take {
    sound: Sample,
    looped: Option<(usize, usize)>,
    release: f32,
    gain_db: f32,
}

/// Cuts a take from its slot: trimmed to its sound, looped if it is held, brought up to full level. None for silence.
fn take(s: Sample, hold: usize) -> Option<Take> {
    let look = ((s.rate * LOOK) as usize).max(1);
    let level: Vec<f32> = s
        .left
        .chunks(look)
        .zip(s.right.chunks(look))
        .map(|(l, r)| l.iter().chain(r).fold(0.0f32, |m, v| m.max(v.abs())))
        .collect();
    let peak = level.iter().copied().fold(0.0, f32::max);
    if peak < 1e-4 {
        return None;
    }
    let off = (hold / look).min(level.len() - 1);
    let held = level[off.saturating_sub(5)..=off].iter().copied().fold(0.0, f32::max);
    // A tenth of what it was: from there on it falls as fast again to a hundredth.
    let tenth = level[off..].iter().position(|v| *v < 0.1 * held).unwrap_or(level.len() - off);
    let release = if held > OVER * peak { (2 * tenth) as f32 * LOOK } else { 0.1 };
    // A sound that keeps falling, a pluck or a drum, is no held note: it plays as long as it was heard.
    let settled = level[(off / 5).min(level.len() - 1)..].iter().take(5).copied().fold(0.0, f32::max);
    let looped = if held > 0.05 * peak && held > 0.6 * settled { loops::find(&s, 0, hold.min(s.len())) } else { None };
    let end = match looped {
        Some((_, b)) => b,
        None => (level.iter().rposition(|v| *v > OVER * peak).unwrap_or(0) + 1) * look,
    };
    let mut sound = s.trimmed(0, end);
    if let Some((a, b)) = looped {
        blend(&mut sound, a, b);
    }
    let sound = sound.gained(FULL / peak, false);
    Some(Take { sound, looped, release: release.clamp(0.01, 10.0), gain_db: 20.0 * (peak / FULL).log10() })
}

/// Blends the end of the loop `a..b` into what comes before its start, so that going round is not heard.
fn blend(s: &mut Sample, a: usize, b: usize) {
    let n = ((s.rate * BLEND) as usize).min(a).min((b - a) / 2);
    for side in [&mut s.left, &mut s.right] {
        for k in 0..n {
            let x = (k + 1) as f32 / (n + 1) as f32;
            let (at, before) = (b - n + k, a - n + k);
            side[at] += (side[before] - side[at]) * x;
        }
    }
}

/// Where a key's or a touch's zone ends: up to the next one's start, or `last` for the last.
fn reach(all: &[u8], i: usize, last: u8) -> (u8, u8) {
    let half = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    let from = if i == 0 { 0 } else { half(all[i - 1], all[i]) + 1 };
    (from, all.get(i + 1).map_or(last, |next| half(all[i], *next)))
}

/// Records channel `c` of `p` into a folder of its own in `into`; `step` is told the share done and stops it when
/// false. The SFZ's path.
pub fn record(
    p: &Project,
    c: usize,
    plan: &Plan,
    into: &Path,
    step: &mut dyn FnMut(f32) -> bool,
) -> Result<PathBuf, String> {
    let (one, takes, slot) = alone(p, c, plan).ok_or("There is no such channel")?;
    let b = to_studio(&one, &one.clips, 0, &mut Decoded::default());
    if b.tracks.first().copied().flatten().is_none() {
        return Err("Its sound could not be read".into());
    }
    let end = i64::from(slot) * takes.len() as i64 * TICK;
    let stopped = || "Stopped".to_owned();
    let all =
        renders(&b.project, &b.bank, &setup(RATE as f32), &[Target::Master], (0, end), 0.0, &mut |x| step(x * 0.8));
    let song = all.and_then(|mut v| v.pop()).ok_or_else(stopped)?;
    let name = file_name(&p.channels[c].name);
    let dir = (1..).map(|n| into.join(if n == 1 { name.clone() } else { format!("{name} {n}") }));
    let dir = dir.into_iter().find(|d| !d.exists()).unwrap_or_else(|| into.join(&name));
    let told = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(&dir).map_err(told)?;
    let frames = f64::from(slot) / f64::from(PPQ) * 60.0 / f64::from(p.bpm.max(20.0)) * f64::from(RATE);
    let hold = (plan.hold * f64::from(RATE)) as usize;
    let mut touches = plan.touches.clone();
    touches.sort_unstable();
    let keys: Vec<u8> = (plan.keys.0..=plan.keys.1).step_by(usize::from(plan.every.max(1))).collect();
    // Between two takes a touch plays in proportion, as the sampler has it.
    let mut text =
        format!("// {} recorded by DJ Sugar\n<global> amp_velcurve_1=0.008 amp_velcurve_127=1\n", p.channels[c].name);
    let mut kept = 0;
    for (i, &(key, touch)) in takes.iter().enumerate() {
        if !step(0.8 + 0.2 * i as f32 / takes.len() as f32) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(stopped());
        }
        let at = (i as f64 * frames).round() as usize;
        let Some(t) = take(song.trimmed(at, at + frames as usize), hold) else { continue };
        let layer = touches.iter().position(|x| *x == touch).unwrap_or(0);
        let file = format!("{}{} v{}.flac", NAMES[usize::from(key % 12)], i32::from(key / 12) - 1, layer + 1);
        let flat: Vec<f32> = t.sound.left.iter().zip(&t.sound.right).flat_map(|(l, r)| [*l, *r]).collect();
        write_file(&dir.join(&file), AudioFormat::Flac(16), RATE, &flat).map_err(|e| format!("{file}: {e}"))?;
        let place = keys.iter().position(|k| *k == key).unwrap_or(0);
        let ((lo, hi), (soft, hard)) = (reach(&keys, place, 127), reach(&touches, layer, 127));
        let _ = write!(
            text,
            "<region> sample={file} lokey={lo} hikey={hi} pitch_keycenter={key} lovel={} hivel={hard} volume={:.2} \
             ampeg_release={:.3}",
            soft.max(1),
            t.gain_db - 20.0 * (f32::from(touch) / 127.0).log10(),
            t.release
        );
        if let Some((a, b)) = t.looped {
            let _ = write!(text, " loop_mode=loop_continuous loop_start={a} loop_end={}", b - 1);
        }
        text.push('\n');
        kept += 1;
    }
    if kept == 0 {
        let _ = std::fs::remove_dir_all(&dir);
        return Err("It made no sound".into());
    }
    let sfz = dir.join(format!("{name}.sfz"));
    std::fs::write(&sfz, text).map_err(told)?;
    Ok(sfz)
}

#[cfg(test)]
mod tests {
    use super::super::Sound;
    use super::super::pads;
    use super::super::render::{What, render};
    use super::*;

    fn level(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn a_synth_recorded_plays_as_it_did() {
        let dir = std::env::temp_dir().join(format!("create-resample-{}", std::process::id()));
        let mut p = Project::default();
        let c = p.add_channel("Lead: one", Sound::Synth { wave: 1, attack: 5, release: 200, glide: 0 });
        p.channels.iter_mut().take(c).for_each(|ch| ch.mute = true);
        let plan = Plan { keys: (48, 60), every: 6, touches: vec![60, 127], ..Plan::default() };
        let sfz = record(&p, c, &plan, &dir, &mut |_| true).unwrap();
        assert_eq!(sfz.file_name().unwrap(), "Lead_ one.sfz");
        let made = pads::load(&sfz, 0).unwrap();
        assert_eq!((made.regions.len(), made.sounds.len()), (6, 6));
        assert!(made.regions.iter().all(|r| r.loop_frames.is_some()), "a held note loops");
        assert!(made.sounds.iter().all(|s| s.len() < 3 * RATE as usize), "nothing past the loop is kept");
        // A long note, past where the take was let go, sounds as loud on the copy.
        p.patterns[0].notes[c].push(Note::new(0, PPQ * 8, 54, 127));
        let own = render(&p, What::Pattern(0), RATE);
        p.set_sound(c, Sound::Multi(sfz, 0));
        let copy = render(&p, What::Pattern(0), RATE);
        for from in [RATE as usize / 2, 5 * RATE as usize] {
            let part = from..from + RATE as usize;
            let (a, b) = (level(&own[part.clone()]), level(&copy[part]));
            assert!(a > 0.01 && (20.0 * (b / a).log10()).abs() < 1.0, "{a} against {b}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_drum_dies_away_unlooped_and_it_can_be_stopped() {
        let dir = std::env::temp_dir().join(format!("create-resample-drum-{}", std::process::id()));
        let mut p = Project::default();
        let c = p.add_channel("808", Sound::Bass808);
        let plan = Plan { keys: (36, 36), touches: vec![127], ..Plan::default() };
        let sfz = record(&p, c, &plan, &dir, &mut |_| true).unwrap();
        let made = pads::load(&sfz, 0).unwrap();
        assert!(made.regions.len() == 1 && made.regions[0].loop_frames.is_none(), "{:?}", made.regions);
        assert_eq!(record(&p, c, &plan, &dir, &mut |x| x < 0.5), Err("Stopped".into()));
        p.channels[c].sound = Sound::Sample("/no/such.wav".into(), Default::default());
        assert!(record(&p, c, &plan, &dir, &mut |_| true).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "only the first is kept");
        let _ = std::fs::remove_dir_all(dir);
    }
}
