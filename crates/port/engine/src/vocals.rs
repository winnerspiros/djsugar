//! Where a track has vocals: a level along the track, from the stem model's vocal stem's share of the stems, worked out
//! once and kept in the cache beside the analysis.
//! The deck waveforms tint the sung parts with it (Settings › Appearance › Show vocals).

use std::fs;
use std::path::{Path, PathBuf};

use crate::decode::decode;
use crate::separation::AtModel;
use crate::track::Audio;

/// Frames of 44.1 kHz each level is had over.
const HOP: usize = 1024;

/// Levels per second, whatever rate the stem model runs at.
pub const RATE: f64 = djsugar_separation::SAMPLE_RATE as f64 / HOP as f64;

/// Kept files hold each step's vocal share (0 to 255), not the levels
/// drawn, so the levels can be tuned without finding the vocals again.
/// Files from before (`ODJVOC01`, levels) are found again.
const MAGIC: &[u8; 8] = b"ODJVOC02";

/// How long a stretch the shares are averaged over, in seconds: a voice
/// holds for a while, while what leaks from hats, leads and pads comes and
/// goes.
const SMOOTH_SECONDS: f64 = 0.75;

/// A track's vocal level along it, [`RATE`] a second, 0 (none) to 255
/// (all vocals).
pub type Levels = Vec<u8>;

/// The vocal shares of decoded `audio` (0 to 255, see [`to_levels`]). Stops early, with an error, when
/// `keep_going` turns false.
fn detect(audio: &Audio, mut keep_going: impl FnMut() -> bool) -> Result<Vec<u8>, String> {
    let net = crate::separation::demucs().ok_or("the stem model is not on hand yet")?;
    // Read a stretch at a time from the song's chunks, at the model's rate, rather than copied whole.
    let read = |s: usize, e: usize| audio.channels(s, e - s);
    let at = AtModel::new(&read, audio.decoded(), audio.sample_rate, net.rate());
    let len = at.len();
    // Level `i` is had over the model's frames from `edge(i)` to `edge(i + 1)`.
    let per = f64::from(net.rate()) / RATE;
    let edge = |i: usize| ((i as f64 * per).round() as usize).min(len);
    let mut shares = vec![0u8; (len as f64 / per).ceil() as usize];
    let chunk = 256 * HOP;
    let complete = net.separate(
        len,
        |s, e| at.read(s, e),
        0,
        chunk,
        0,
        |k, parts| {
            let (a, b) = (k * chunk, k * chunk + parts[0][0].len());
            for (i, share) in shares.iter_mut().enumerate().skip((a as f64 / per).ceil() as usize) {
                if edge(i) >= b {
                    break;
                }
                *share = vocal_share(&parts, edge(i) - a..edge(i + 1).clamp(edge(i) + 1, b) - a);
            }
            keep_going()
        },
    );
    if !complete {
        return Err("stopped".into());
    }
    Ok(shares)
}

/// The vocals' share of all the stems' power over `frames` (as amplitudes, 0 to 255): the last stem is the voice.
fn vocal_share(parts: &[[&[f32]; 2]], frames: std::ops::Range<usize>) -> u8 {
    let power =
        |stem: &[&[f32]; 2]| -> f64 { stem.iter().flat_map(|c| &c[frames.clone()]).map(|&x| f64::from(x * x)).sum() };
    let all: f64 = parts.iter().map(power).sum();
    let vocals = parts.last().map_or(0.0, power);
    if all > 1e-9 {
        ((vocals / all).sqrt().clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

/// The levels drawn from vocal shares (0..1, as amplitudes: the square root of the vocals' part of the power), `rate` a second. Averaged over
/// `SMOOTH_SECONDS` first; then under 0.4 (a sixth of the power) is what leaks from other instruments and reads as none, rising to full at
/// 0.75 (over half the power). A voice over a mix sits well above that; a lead synth or pad that leaks into the vocal network rarely holds it.
pub fn to_levels(shares: &[f32], rate: f64) -> Levels {
    let half = (SMOOTH_SECONDS * rate * 0.5).round() as usize;
    let mut sums = Vec::with_capacity(shares.len() + 1);
    sums.push(0.0f64);
    for s in shares {
        sums.push(sums.last().unwrap() + f64::from(*s));
    }
    (0..shares.len())
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + half + 1).min(shares.len());
            let s = (sums[b] - sums[a]) / (b - a) as f64;
            (((s - 0.4) / 0.35).clamp(0.0, 1.0) * 255.0).round() as u8
        })
        .collect()
}

fn shares_to_levels(shares: &[u8]) -> Levels {
    let s: Vec<f32> = shares.iter().map(|&v| f32::from(v) / 255.0).collect();
    to_levels(&s, RATE)
}

/// Where the vocal levels of `path` are kept, beside its analysis.
fn file(path: &Path) -> Option<PathBuf> {
    let entry = crate::cache::entry(path)?;
    Some(entry.parent()?.parent()?.join("vocals").join(entry.file_name()?))
}

/// The vocal levels of `path` from its kept shares, if it has them for the
/// file as it is.
pub fn cached(path: &Path) -> Option<Levels> {
    let data = fs::read(file(path)?).ok()?;
    let shares = data.strip_prefix(MAGIC)?;
    (!shares.is_empty()).then(|| shares_to_levels(shares))
}

fn store(path: &Path, levels: &[u8]) {
    let Some(file) = file(path) else { return };
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(file.parent().unwrap())?;
        let tmp = file.with_extension(format!("tmp{}", std::process::id()));
        let mut data = MAGIC.to_vec();
        data.extend_from_slice(levels);
        fs::write(&tmp, &data)?;
        fs::rename(&tmp, &file)
    };
    if let Err(e) = write() {
        crate::note(&format!("could not keep vocals {}: {e}", file.display()));
    }
}

/// The vocal levels of the file at `path`: kept ones, or found now (which
/// decodes it and takes a few seconds) and kept. `audio` saves decoding
/// when the caller has it already.
pub fn analyse(path: &Path, audio: Option<&Audio>, keep_going: impl FnMut() -> bool) -> Result<Levels, String> {
    if let Some(l) = cached(path) {
        return Ok(l);
    }
    let decoded;
    let audio = match audio {
        Some(a) => a,
        None => {
            decoded = decode(path)?;
            &decoded
        }
    };
    let shares = detect(audio, keep_going)?;
    if !shares.is_empty() {
        store(path, &shares);
    }
    Ok(shares_to_levels(&shares))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voices_share_is_of_all_the_stems_power() {
        let (quiet, loud) = ([0.0f32; 4], [0.5f32; 4]);
        let parts = |v: &'static [f32]| vec![[&loud[..], &loud[..]], [&quiet[..]; 2], [&quiet[..]; 2], [v, v]];
        assert_eq!(vocal_share(&parts(&[0.0; 4]), 0..4), 0);
        assert_eq!(vocal_share(&parts(&[0.5; 4]), 0..4), 180, "half the power, 0.71 as an amplitude");
        assert_eq!(vocal_share(&[[&quiet[..]; 2]; 4], 0..4), 0, "silence is no voice");
    }

    #[test]
    fn leakage_reads_as_none_and_voices_as_full() {
        // No smoothing at one step a second.
        assert_eq!(to_levels(&[0.0, 0.3, 0.4, 0.75, 0.9], 1.0), vec![0, 0, 0, 255, 255]);
        let mid = to_levels(&[0.575], 1.0)[0];
        assert!((120..=135).contains(&mid), "{mid}");
    }

    #[test]
    fn short_bursts_are_smoothed_away() {
        // A held voice stays; a burst shorter than the smoothing doesn't.
        let rate = 40.0;
        let mut shares = vec![0.0f32; 400];
        shares[50..53].fill(0.95);
        shares[200..320].fill(0.9);
        let l = to_levels(&shares, rate);
        assert_eq!(l[51], 0);
        assert_eq!(l[260], 255);
        assert_eq!(l[380], 0);
    }
}
