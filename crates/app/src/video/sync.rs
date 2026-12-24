//! Where in a music video the song heard is, its sound maybe another's (Spotify, Deezer, a file) and the video
//! holding talk or an intro the song has not: a map from second heard to second of video, from what SponsorBlock
//! marked and, for another's sound, from where the two sounds' onsets line up.

/// The step of a sound's onsets, in seconds.
pub const HOP: f64 = 0.01;
/// The length of sound matched at each place along the song.
const WINDOW: f64 = 6.0;
/// How far each onset is spread before matching, in steps: a song a little faster than its video, or onsets
/// heard a little apart in two mixes of it, still meet.
const SPREAD: usize = 6;
/// Places tried first, every so many steps, then those around the best one by one.
const COARSE: usize = 3;
/// How many places along the song are matched.
const PLACES: usize = 6;
/// How alike a place's onsets must be to the video's at their best, and how far above the next best place.
const ALIKE: f32 = 0.45;
const APART: f32 = 0.06;
/// How far two matched places may stray from one straight line through them, in seconds.
const STRAY: f64 = 0.12;
/// How much faster or slower than the video a song may play and still be the same take of it.
const DRIFT: f64 = 0.06;

/// The second of the video for each second of the song: `within(cuts, offset + ratio * heard)`, `cuts` being the
/// parts of the video that are not the song (in the video's own seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Map {
    pub offset: f64,
    pub ratio: f64,
    pub cuts: Vec<(f64, f64)>,
}

impl Map {
    /// The video's own sound, heard as it is.
    pub fn same() -> Self {
        Self { offset: 0.0, ratio: 1.0, cuts: Vec::new() }
    }

    pub fn to_video(&self, heard: f64) -> f64 {
        crate::skips::within(&self.cuts, self.offset + self.ratio * heard)
    }

    /// How fast the video goes for a second of the song.
    pub fn rate(&self) -> f64 {
        self.ratio
    }
}

/// The map for a song whose sound is the video's own, `heard` seconds long against the video's `video` with the
/// parts in `marked` not the song: as it is, unless the sound is shorter by just what was marked, so it was
/// taken with those parts cut out.
pub fn same_video(heard: f64, video: Option<f64>, marked: &[(f64, f64)]) -> Map {
    let cut: f64 = marked.iter().map(|(a, b)| b - a).sum();
    match video {
        Some(v) if cut > 0.5 && (heard + cut - v).abs() < 1.5 && (heard - v).abs() > 1.5 => {
            Map { cuts: marked.to_vec(), ..Map::same() }
        }
        _ => Map::same(),
    }
}

/// A sound's onsets every [`HOP`] seconds from its bands as the decks keep them (`per` seconds each, the low,
/// middle and high in the last three): how much louder each step is than the one before.
pub fn onsets(bands: &[[u8; 4]], per: f64) -> Vec<f32> {
    if bands.is_empty() || per <= 0.0 {
        return Vec::new();
    }
    let energy: Vec<f32> = bands.iter().map(|b| f32::from(b[1]) + f32::from(b[2]) + f32::from(b[3]) * 1.5).collect();
    let steps = (bands.len() as f64 * per / HOP) as usize;
    let mut out = Vec::with_capacity(steps);
    let mut last = 0.0f32;
    let mut at = 0usize;
    for n in 0..steps {
        // The loudest of the bands within this step, so none of its onsets fall between.
        let end = ((((n + 1) as f64) * HOP / per) as usize).clamp(at + 1, energy.len());
        let e = energy[at.min(energy.len() - 1)..end].iter().copied().fold(0.0, f32::max);
        out.push((e - last).max(0.0));
        last = e;
        at = end.min(energy.len() - 1);
    }
    out
}

/// The onsets of a video with its parts in `cuts` taken out, so its seconds are the song's.
pub fn without(onsets: &[f32], cuts: &[(f64, f64)]) -> Vec<f32> {
    let gone = |n: usize| {
        let t = n as f64 * HOP;
        cuts.iter().any(|&(a, b)| t >= a && t < b)
    };
    onsets.iter().enumerate().filter(|&(n, _)| !gone(n)).map(|(_, &v)| v).collect()
}

/// How the song with onsets `heard` lies along the video with onsets `video` (its marked parts already taken
/// out): matched at a few places along the song, then a straight line drawn through the places that agree.
/// None unless at least two places match clearly and agree.
pub fn align(heard: &[f32], video: &[f32]) -> Option<(f64, f64)> {
    let w = (WINDOW / HOP) as usize;
    if heard.len() < w * 2 || video.len() < w {
        return None;
    }
    let (heard, video) = (&smooth(heard), &smooth(video));
    let mut found = Vec::new();
    for k in 0..PLACES {
        let from = heard.len() / 10 + (heard.len() * 3 / 4 - w) * k / (PLACES - 1).max(1);
        let piece = &heard[from..from + w];
        if let Some(at) = best(piece, video) {
            found.push((from as f64 * HOP, at as f64 * HOP));
        }
    }
    // Every pair of places draws a line; the one most places agree with is kept, refined through them all.
    let mut kept: Vec<(f64, f64)> = Vec::new();
    for (i, a) in found.iter().enumerate() {
        for b in &found[i + 1..] {
            let ratio = (b.1 - a.1) / (b.0 - a.0);
            if (ratio - 1.0).abs() > DRIFT {
                continue;
            }
            let offset = a.1 - ratio * a.0;
            let near: Vec<_> = found.iter().copied().filter(|p| (offset + ratio * p.0 - p.1).abs() < STRAY).collect();
            if near.len() > kept.len() {
                kept = near;
            }
        }
    }
    if kept.len() < 2 || kept.len() * 2 < found.len() {
        return None;
    }
    let n = kept.len() as f64;
    let (mx, my) = (kept.iter().map(|p| p.0).sum::<f64>() / n, kept.iter().map(|p| p.1).sum::<f64>() / n);
    let sxx: f64 = kept.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = kept.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let ratio = if sxx > 0.0 { sxy / sxx } else { 1.0 };
    ((ratio - 1.0).abs() <= DRIFT).then_some((my - ratio * mx, ratio))
}

/// Where along `video` the onsets of `piece` match best, if clearly: their correlation there is high, and well
/// above the best anywhere more than half a second away.
fn best(piece: &[f32], video: &[f32]) -> Option<usize> {
    let w = piece.len();
    let mean = piece.iter().sum::<f32>() / w as f32;
    let p: Vec<f32> = piece.iter().map(|v| v - mean).collect();
    let pn = p.iter().map(|v| v * v).sum::<f32>().sqrt();
    if pn < 1e-3 {
        return None;
    }
    // Running sums of the video's onsets and their squares, so each place's mean and spread cost nothing.
    let mut sum = vec![0.0f64; video.len() + 1];
    let mut sq = vec![0.0f64; video.len() + 1];
    for (n, &v) in video.iter().enumerate() {
        sum[n + 1] = sum[n] + f64::from(v);
        sq[n + 1] = sq[n] + f64::from(v) * f64::from(v);
    }
    let score = |at: usize| {
        let s = (sum[at + w] - sum[at]) as f32;
        let vn = ((sq[at + w] - sq[at]) as f32 - s * s / w as f32).max(0.0).sqrt();
        if vn < 1e-3 {
            return 0.0;
        }
        let dot: f32 = p.iter().zip(&video[at..at + w]).map(|(a, b)| a * b).sum();
        dot / (pn * vn)
    };
    let last = video.len() - w;
    let coarse: Vec<(usize, f32)> = (0..=last).step_by(COARSE).map(|at| (at, score(at))).collect();
    let &(near, _) = coarse.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let (at, top) = (near.saturating_sub(COARSE)..=(near + COARSE).min(last))
        .map(|at| (at, score(at)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let away = (0.5 / HOP) as usize;
    let next = coarse.iter().filter(|&&(n, _)| n.abs_diff(at) > away).map(|&(_, s)| s).fold(0.0f32, f32::max);
    (top >= ALIKE && top - next >= APART).then_some(at)
}

/// Onsets spread over [`SPREAD`] steps either side, fading with distance.
fn smooth(v: &[f32]) -> Vec<f32> {
    let k: Vec<f32> = (0..=SPREAD * 2).map(|n| (SPREAD + 1 - n.abs_diff(SPREAD)) as f32).collect();
    (0..v.len())
        .map(|n| {
            let from = n.saturating_sub(SPREAD);
            let to = (n + SPREAD + 1).min(v.len());
            (from..to).map(|m| v[m] * k[m + SPREAD - n]).sum()
        })
        .collect()
}

/// The map for a song whose sound is another's than the video's: matched by their onsets, else, when the song
/// is as long as the video's music to within half a percent, taken to run alongside it. None when neither is
/// sure, and the video is better not shown than shown out of step.
pub fn matched(heard: &[f32], video: &[f32], marked: &[(f64, f64)]) -> Option<Map> {
    let music = without(video, marked);
    if let Some((offset, ratio)) = align(heard, &music) {
        return Some(Map { offset, ratio, cuts: marked.to_vec() });
    }
    let (a, b) = (heard.len() as f64 * HOP, music.len() as f64 * HOP);
    (b > 30.0 && (a - b).abs() <= b * 0.005).then(|| Map { cuts: marked.to_vec(), ..Map::same() })
}

/// Where a video's onsets and its matches to songs are kept, past this launch.
fn kept_dir() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("video_matches"))
}

/// The onsets of video `id`'s sound kept from an earlier launch: its sound is not fetched again to match.
pub fn kept_onsets(id: &str) -> Option<Vec<f32>> {
    let bytes = std::fs::read(kept_dir()?.join(format!("{id}.onsets"))).ok()?;
    let o: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    (!o.is_empty()).then_some(o)
}

pub fn keep_onsets(id: &str, onsets: &[f32]) {
    let Some(dir) = kept_dir() else { return };
    let bytes: Vec<u8> = onsets.iter().flat_map(|f| f.to_le_bytes()).collect();
    let _ = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(format!("{id}.onsets")), bytes));
}

fn match_file() -> Option<std::path::PathBuf> {
    kept_dir().map(|d| d.join("matched.tsv"))
}

/// The sure match of song `key` to video `id` from an earlier launch: shown at once, waiting on no onsets.
pub fn kept_match(key: &str, id: &str) -> Option<Map> {
    let text = std::fs::read_to_string(match_file()?).ok()?;
    let key = key.replace(['\t', '\n'], " ");
    text.lines().rev().find_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 4 || f[0] != key || f[1] != id {
            return None;
        }
        let cuts = f.get(4).map_or(Vec::new(), |c| {
            c.split(',')
                .filter_map(|p| p.split_once(':'))
                .filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
                .collect()
        });
        Some(Map { offset: f[2].parse().ok()?, ratio: f[3].parse().ok()?, cuts })
    })
}

pub fn keep_match(key: &str, id: &str, map: &Map) {
    let Some(f) = match_file() else { return };
    let cuts: Vec<String> = map.cuts.iter().map(|(a, b)| format!("{a}:{b}")).collect();
    let key = key.replace(['\t', '\n'], " ");
    let line = format!("{key}\t{id}\t{}\t{}\t{}\n", map.offset, map.ratio, cuts.join(","));
    use std::io::Write;
    let _ = f.parent().map(std::fs::create_dir_all);
    let _ =
        std::fs::OpenOptions::new().create(true).append(true).open(&f).and_then(|mut o| o.write_all(line.as_bytes()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Onsets as a song with a beat that wanders has them: a pulse at each beat of varying loudness.
    fn song(secs: f64, seed: u32) -> Vec<f32> {
        let mut v = vec![0.0f32; (secs / HOP) as usize];
        let mut x = seed;
        let mut t = 0.0;
        while t < secs {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (t / HOP) as usize;
            if n < v.len() {
                v[n] = 1.0 + (x >> 24) as f32 / 64.0;
            }
            // Beats from 0.3 to 0.6 s apart, so no stretch of the song looks like another.
            t += 0.3 + f64::from(x >> 28) * 0.02;
        }
        v
    }

    /// The song as the video has it: `lead` seconds before it starts, played `ratio` times as long.
    fn filmed(song: &[f32], lead: f64, ratio: f64, tail: f64) -> Vec<f32> {
        let len = ((lead + song.len() as f64 * HOP * ratio + tail) / HOP) as usize;
        let mut v = vec![0.0f32; len];
        for (n, &s) in song.iter().enumerate() {
            if s > 0.0 {
                v[((lead + n as f64 * HOP * ratio) / HOP).round() as usize] = s;
            }
        }
        v
    }

    #[test]
    fn the_videos_own_sound_runs_as_it_is() {
        let m = same_video(200.0, Some(200.2), &[(0.0, 12.0)]);
        assert_eq!(m, Map::same());
        assert_eq!(m.to_video(42.0), 42.0);
        assert_eq!(same_video(200.0, None, &[(0.0, 12.0)]), Map::same());
    }

    #[test]
    fn a_sound_cut_by_sponsorblock_skips_the_cut_parts_of_the_video() {
        let marked = [(0.0, 12.0), (100.0, 110.0)];
        let m = same_video(178.0, Some(200.0), &marked);
        assert_eq!(m.cuts, marked);
        assert_eq!(m.to_video(0.0), 12.0);
        assert_eq!(m.to_video(87.0), 99.0);
        assert_eq!(m.to_video(88.5), 110.5);
    }

    #[test]
    fn marked_parts_are_taken_out_of_the_videos_onsets() {
        let v: Vec<f32> = (0..1000).map(|n| n as f32).collect();
        let w = without(&v, &[(1.0, 2.0)]);
        assert_eq!(w.len(), 900);
        assert_eq!(w[99], 99.0);
        assert_eq!(w[100], 200.0);
    }

    #[test]
    fn onsets_are_where_the_sound_gets_louder() {
        let per = 256.0 / 44_100.0;
        let mut b = vec![[0u8; 4]; 1000];
        for x in &mut b[500..] {
            *x = [0, 200, 0, 0];
        }
        let o = onsets(&b, per);
        assert_eq!(o.len(), (1000.0 * per / HOP) as usize);
        let peak = o.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(n, _)| n).unwrap_or(0);
        assert!((peak as f64 * HOP - 500.0 * per).abs() < 0.02, "{peak}");
        assert_eq!(o.iter().filter(|&&v| v > 0.0).count(), 1);
    }

    #[test]
    fn another_source_is_found_after_the_videos_intro() {
        let s = song(180.0, 7);
        let v = filmed(&s, 14.3, 1.0, 20.0);
        let m = matched(&s, &v, &[]).expect("matched");
        assert!((m.offset - 14.3).abs() < 0.03, "{m:?}");
        assert!((m.ratio - 1.0).abs() < 0.002, "{m:?}");
        assert!((m.to_video(100.0) - 114.3).abs() < 0.05);
    }

    #[test]
    fn a_song_played_a_little_slower_than_the_video_drifts_with_it() {
        let s = song(200.0, 3);
        let v = filmed(&s, 5.0, 1.02, 10.0);
        let m = matched(&s, &v, &[]).expect("matched");
        assert!((m.ratio - 1.02).abs() < 0.003, "{m:?}");
        assert!((m.to_video(150.0) - (5.0 + 153.0)).abs() < 0.08, "{m:?}");
    }

    #[test]
    fn talk_marked_in_the_middle_of_the_video_is_stepped_over() {
        let s = song(180.0, 11);
        let mut v = filmed(&s, 0.0, 1.0, 0.0);
        // Thirty seconds of talk at 60 s into the song.
        let at = (60.0 / HOP) as usize;
        let talk = song(30.0, 99);
        v.splice(at..at, talk);
        let m = matched(&s, &v, &[(60.0, 90.0)]).expect("matched");
        assert!(m.offset.abs() < 0.03 && (m.ratio - 1.0).abs() < 0.002, "{m:?}");
        assert!((m.to_video(30.0) - 30.0).abs() < 0.05);
        assert!((m.to_video(100.0) - 130.0).abs() < 0.05);
    }

    #[test]
    fn an_unrelated_video_is_not_shown() {
        let s = song(180.0, 5);
        let v = song(240.0, 6);
        assert_eq!(matched(&s, &v, &[]), None);
    }
}
