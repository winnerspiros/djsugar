//! Beat This! run on rten by our own code: the sound at 22.05 kHz, its log-mel in long overlapping windows, the
//! beat model over 30 s chunks, and the peaks of its logits read as beat and downbeat times.

use rten::{Model, NodeId, ValueView};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Async, FixedAsync, Indexing, Resampler, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

/// The rate both models were trained at.
const RATE: u32 = 22050;
/// Samples per mel frame (50 frames a second).
const HOP: usize = 441;
pub(super) const MELS: usize = 128;
/// Mel frames the beat model hears at once (30 s); a longer track is heard in chunks this long.
pub(super) const CHUNK: usize = 1500;
/// Frames at each end of a chunk whose logits are thrown away, as the model hears too little around them.
const EDGE: usize = 6;
/// Mel frames each run of the mel model keeps, and the frames it reads past each end so its own edges match.
const SPAN: usize = 1536;
const HALO: usize = 64;
/// Samples the resampler takes at once.
const PIECE: usize = 8192;
/// Sinc taps of the resampler, which its output length is reckoned from.
const TAPS: usize = 256;

/// One model in rten, its input and outputs found by name.
pub(super) struct Graph {
    model: Model,
    input: NodeId,
    outputs: Vec<NodeId>,
    names: Vec<String>,
}

impl Graph {
    pub(super) fn load(path: &std::path::Path) -> Result<Self, String> {
        let fault = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let model = Model::load_file(path).map_err(|e| fault(&e))?;
        let &input = model.input_ids().first().ok_or_else(|| fault(&"no input"))?;
        let outputs = model.output_ids().to_vec();
        let name = |&id: &NodeId| model.node_info(id).and_then(|i| i.name().map(str::to_owned)).unwrap_or_default();
        let names = outputs.iter().map(name).collect();
        Ok(Self { model, input, outputs, names })
    }

    /// The model on one input; each output's floats under its name.
    fn run(&self, shape: &[usize], data: &[f32]) -> Result<Vec<(String, Vec<f32>)>, String> {
        let input = ValueView::from_shape(shape, data).map_err(|e| e.to_string())?;
        let out = self.model.run(vec![(self.input, input.into())], &self.outputs, None).map_err(|e| e.to_string())?;
        let floats = out.into_iter().map(|v| v.into_tensor::<f32>().map(|t| t.into_data()).unwrap_or_default());
        Ok(self.names.iter().cloned().zip(floats).collect())
    }

    /// The log-mel of `pcm`, which must come out `frames` long.
    pub(super) fn mel(&self, pcm: &[f32], frames: usize) -> Result<Vec<f32>, String> {
        let mel = take(&mut self.run(&[1, pcm.len()], pcm)?, &["mel_spectrogram"])?;
        if mel.len() == frames * MELS {
            Ok(mel)
        } else {
            Err(format!("the mel model gave {} frames for {} samples, not {frames}", mel.len() / MELS, pcm.len()))
        }
    }

    /// Beat and downbeat logits of `frames` mel frames.
    pub(super) fn logits(&self, mel: &[f32], frames: usize) -> Result<(Vec<f32>, Vec<f32>), String> {
        let mut out = self.run(&[1, frames, MELS], mel)?;
        let beat = take(&mut out, &["beat", "beat_logits"])?;
        let downbeat = take(&mut out, &["downbeat", "downbeat_logits"])?;
        if beat.len() == frames && downbeat.len() == frames {
            Ok((beat, downbeat))
        } else {
            Err(format!("the beat model gave {} logits for {frames} frames", beat.len()))
        }
    }
}

/// The output under one of `names`, taken out of `out`.
fn take(out: &mut Vec<(String, Vec<f32>)>, names: &[&str]) -> Result<Vec<f32>, String> {
    let at = out.iter().position(|(n, _)| names.contains(&n.as_str()));
    at.map(|i| out.swap_remove(i).1).ok_or_else(|| format!("the model has no output {}", names[0]))
}

/// The track's mono sound brought to [`RATE`], given out as it comes. The output length and its samples are a
/// one-shot sinc resampling's: `(n - 2) * ratio` samples, the last ones from zeros fed past the end.
struct ToRate {
    sinc: Async<f32>,
    ratio: f64,
    held: Vec<f32>,
    made: Vec<f32>,
    scratch: Vec<f32>,
    fed: usize,
    given: usize,
}

impl ToRate {
    fn new(rate: u32) -> Result<Self, String> {
        let ratio = f64::from(RATE) / f64::from(rate);
        let sinc = SincInterpolationParameters {
            sinc_len: TAPS,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 256,
            window: WindowFunction::BlackmanHarris2,
        };
        let sinc = Async::new_sinc(ratio, 2.0, &sinc, PIECE, 1, FixedAsync::Input).map_err(|e| e.to_string())?;
        let scratch = vec![0.0; sinc.output_frames_max()];
        Ok(Self { sinc, ratio, held: Vec::with_capacity(PIECE), made: Vec::new(), scratch, fed: 0, given: 0 })
    }

    fn length(&self) -> usize {
        ((self.fed as f64 - 2.0) * self.ratio).floor().max(0.0) as usize
    }

    /// One piece of [`PIECE`] samples, of which only `real` are the track's where given.
    fn step(&mut self, piece: &[f32], real: Option<usize>) -> Result<(), String> {
        let input = InterleavedSlice::new(piece, 1, PIECE).map_err(|e| format!("{e:?}"))?;
        let n = self.sinc.output_frames_next();
        let mut output = InterleavedSlice::new_mut(&mut self.scratch, 1, n).map_err(|e| format!("{e:?}"))?;
        let part = real.map(|n| Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len: Some(n),
            active_channels_mask: None,
        });
        let (_, wrote) =
            self.sinc.process_into_buffer(&input, &mut output, part.as_ref()).map_err(|e| e.to_string())?;
        self.made.extend_from_slice(&self.scratch[..wrote]);
        Ok(())
    }

    fn give(&mut self, out: &mut Vec<f32>, upto: usize) {
        let n = upto.saturating_sub(self.given).min(self.made.len());
        out.extend(self.made.drain(..n));
        self.given += n;
    }

    fn push(&mut self, mut mono: &[f32], out: &mut Vec<f32>) -> Result<(), String> {
        self.fed += mono.len();
        while !mono.is_empty() {
            let n = (PIECE - self.held.len()).min(mono.len());
            self.held.extend_from_slice(&mono[..n]);
            mono = &mono[n..];
            if self.held.len() == PIECE {
                let piece = std::mem::take(&mut self.held);
                self.step(&piece, None)?;
                self.held = piece;
                self.held.clear();
                self.give(out, self.length());
            }
        }
        Ok(())
    }

    fn finish(mut self, out: &mut Vec<f32>) -> Result<(), String> {
        let want = self.length();
        let real = self.held.len();
        let mut piece = std::mem::take(&mut self.held);
        piece.resize(PIECE, 0.0);
        self.step(&piece, Some(real))?;
        piece.fill(0.0);
        let most = 4 + (want as f64 / (PIECE as f64 * self.ratio)).ceil() as usize;
        for _ in 0..most {
            if self.given + self.made.len() >= want {
                break;
            }
            self.step(&piece, Some(0))?;
        }
        if self.given + self.made.len() < want {
            return Err("the resampler ran dry".into());
        }
        self.give(out, want);
        Ok(())
    }
}

/// Run `k` of the mel model: its first sample, the frames it gives and the ones of those kept. The last run, at
/// `end` samples, reaches to the end of the track.
struct Window {
    from: usize,
    frames: usize,
    keep: std::ops::Range<usize>,
}

/// The first frame run `k` reads.
fn first_frame(k: usize) -> usize {
    (k * SPAN).saturating_sub(HALO)
}

/// The sample run `k` reads up to, where it is not the last.
fn inner_end(k: usize) -> usize {
    HOP * ((k + 1) * SPAN + HALO - 1)
}

fn window(k: usize, last_of: Option<usize>) -> Window {
    let first = first_frame(k);
    let end = last_of.map_or((k + 1) * SPAN + HALO, |n| 1 + n / HOP);
    let kept = last_of.map_or((k + 1) * SPAN, |n| 1 + n / HOP);
    Window { from: HOP * first, frames: end - first, keep: k * SPAN - first..kept - first }
}

/// Beat This! over a track as its sound comes: the mel as soon as each window's samples are in, the beat model
/// once the whole track is.
pub(super) struct Stream {
    to_rate: Option<ToRate>,
    pcm: Vec<f32>,
    /// The sample `pcm` starts at, and samples seen in all.
    at: usize,
    seen: usize,
    k: usize,
    frames: Vec<f32>,
    resampled: Vec<f32>,
    mel_time: std::time::Duration,
}

impl Stream {
    pub(super) fn new(rate: u32) -> Result<Self, String> {
        if rate == 0 {
            return Err("no sample rate".into());
        }
        let to_rate = if rate == RATE { None } else { Some(ToRate::new(rate)?) };
        let (pcm, frames, resampled, mel_time) = (Vec::new(), Vec::new(), Vec::new(), Default::default());
        Ok(Self { to_rate, pcm, at: 0, seen: 0, k: 0, frames, resampled, mel_time })
    }

    /// Takes more mono sound at the track's rate; `stop` is asked before each run of the mel model.
    pub(super) fn push(&mut self, mono: &[f32], mel: &Graph, stop: &dyn Fn() -> bool) -> Result<(), String> {
        let Some(mut to_rate) = self.to_rate.take() else { return self.feed(mono, mel, stop) };
        let mut out = std::mem::take(&mut self.resampled);
        let mut fed = Ok(());
        for piece in mono.chunks(PIECE) {
            fed = to_rate.push(piece, &mut out).and_then(|()| self.feed(&out, mel, stop));
            out.clear();
            if fed.is_err() {
                break;
            }
        }
        (self.to_rate, self.resampled) = (Some(to_rate), out);
        fed
    }

    fn feed(&mut self, pcm: &[f32], mel: &Graph, stop: &dyn Fn() -> bool) -> Result<(), String> {
        self.seen += pcm.len();
        self.pcm.extend_from_slice(pcm);
        while inner_end(self.k) <= self.seen {
            self.run_mel(window(self.k, None), inner_end(self.k), mel, stop)?;
        }
        Ok(())
    }

    fn run_mel(&mut self, w: Window, end: usize, mel: &Graph, stop: &dyn Fn() -> bool) -> Result<(), String> {
        if stop() {
            return Err(super::STOPPED.into());
        }
        let began = std::time::Instant::now();
        let got = mel.mel(&self.pcm[w.from - self.at..end - self.at], w.frames)?;
        self.frames.extend_from_slice(&got[w.keep.start * MELS..w.keep.end * MELS]);
        self.k += 1;
        let next = HOP * first_frame(self.k);
        self.pcm.drain(..next.min(self.at + self.pcm.len()) - self.at);
        self.at = next;
        self.mel_time += began.elapsed();
        Ok(())
    }

    /// The mel of the whole track, `[frames, MELS]` in a row.
    pub(super) fn finish(
        mut self,
        mel: &Graph,
        stop: &dyn Fn() -> bool,
    ) -> Result<(Vec<f32>, std::time::Duration), String> {
        if let Some(to_rate) = self.to_rate.take() {
            let mut out = std::mem::take(&mut self.resampled);
            to_rate.finish(&mut out)?;
            self.feed(&out, mel, stop)?;
        }
        let n = self.seen;
        if n == 0 {
            return Err("no sound".into());
        }
        self.run_mel(window(self.k, Some(n)), n, mel, stop)?;
        Ok((self.frames, self.mel_time))
    }
}

/// Where each chunk of a track `frames` long starts (before its first frame where negative): `CHUNK - 2 * EDGE`
/// apart, the last one moved back to end with the track.
fn starts(frames: usize) -> Vec<i64> {
    let (n, edge, step) = (frames as i64, EDGE as i64, (CHUNK - 2 * EDGE) as i64);
    let mut at: Vec<i64> = (0..).map(|i| i * step - edge).take_while(|&s| s < n - edge).collect();
    if frames > CHUNK - 2 * EDGE
        && let Some(last) = at.last_mut()
    {
        *last = n - (CHUNK - EDGE) as i64;
    }
    at
}

/// Beat and downbeat logits of a whole track's mel, each chunk from `chunk` (its mel and frame count). Where chunks
/// overlap the earlier one's logits are kept.
pub(super) fn predict(
    mel: &[f32],
    mut chunk: impl FnMut(&[f32], usize) -> Result<(Vec<f32>, Vec<f32>), String>,
) -> Result<(Vec<f32>, Vec<f32>), String> {
    let frames = mel.len() / MELS;
    let (mut beat, mut downbeat) = (vec![-1000.0; frames], vec![-1000.0; frames]);
    for start in starts(frames).into_iter().rev() {
        let lead = (-start).max(0) as usize;
        let (from, to) = (start.max(0) as usize, ((start + CHUNK as i64) as usize).min(frames));
        let tail = (start + CHUNK as i64 - frames as i64).clamp(0, EDGE as i64) as usize;
        let len = lead + (to - from) + tail;
        let mut input = vec![0.0; len * MELS];
        input[lead * MELS..(lead + to - from) * MELS].copy_from_slice(&mel[from * MELS..to * MELS]);
        let (b, d) = chunk(&input, len)?;
        let first = start + EDGE as i64;
        for i in EDGE..len.saturating_sub(EDGE) {
            let at = (first + (i - EDGE) as i64) as usize;
            if at < frames {
                (beat[at], downbeat[at]) = (b[i], d[i]);
            }
        }
    }
    Ok((beat, downbeat))
}

/// Frames (fractional, a run of neighbours merged into their mean) where `logits` peak above 0 within 3 frames.
fn peaks(logits: &[f32]) -> Vec<f64> {
    let top = |i: usize| !logits[i.saturating_sub(3)..(i + 4).min(logits.len())].iter().any(|&x| x > logits[i]);
    let mut out: Vec<f64> = Vec::new();
    let mut run = (0.0, 0.0);
    for i in (0..logits.len()).filter(|&i| logits[i] > 0.0 && top(i)) {
        let i = i as f64;
        if run.1 > 0.0 && i - run.0 <= 1.0 {
            run.1 += 1.0;
            run.0 += (i - run.0) / run.1;
        } else {
            if run.1 > 0.0 {
                out.push(run.0);
            }
            run = (i, 1.0);
        }
    }
    if run.1 > 0.0 {
        out.push(run.0);
    }
    out
}

/// Beat and downbeat times (s) from their logits at 50 frames a second, each downbeat moved onto its nearest beat.
pub(super) fn times(beat: &[f32], downbeat: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let secs = |v: Vec<f64>| v.into_iter().map(|f| (f / 50.0) as f32).collect::<Vec<f32>>();
    let (beats, mut downs) = (secs(peaks(beat)), secs(peaks(downbeat)));
    if beats.is_empty() {
        return (beats, downs);
    }
    for d in &mut downs {
        let after = beats.partition_point(|&b| b < *d);
        *d = match (after.checked_sub(1).map(|i| beats[i]), beats.get(after)) {
            (Some(b), Some(&a)) if (a - *d).abs() < (*d - b).abs() => a,
            (Some(b), _) => b,
            (None, Some(&a)) => a,
            (None, None) => *d,
        };
    }
    downs.sort_by(f32::total_cmp);
    downs.dedup();
    (beats, downs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_cover_every_frame_once_kept() {
        assert_eq!(starts(100), vec![-6]);
        assert_eq!(starts(3000), vec![-6, 1482, 1506]);
        let mel = vec![0.0; 3000 * MELS];
        let (beat, _) = predict(&mel, |_, n| Ok(((0..n).map(|i| i as f32).collect(), vec![0.0; n]))).unwrap();
        assert!(beat.iter().all(|&b| b >= 0.0), "every frame written");
        assert_eq!((beat[0], beat[1487], beat[1488]), (6.0, 1493.0, 6.0));
    }

    #[test]
    fn peaks_merge_and_downbeats_land_on_beats() {
        let mut beat = vec![-1.0; 200];
        for at in [10, 60, 61, 110, 160] {
            beat[at] = 2.0;
        }
        let mut down = vec![-1.0; 200];
        down[12] = 1.0;
        down[158] = 1.0;
        let (b, d) = times(&beat, &down);
        assert_eq!(b, vec![0.2, 1.21, 2.2, 3.2]);
        assert_eq!(d, vec![0.2, 3.2]);
    }

    #[test]
    fn mel_windows_tile_the_track() {
        let (a, b) = (window(0, None), window(1, None));
        assert_eq!((a.from, a.frames, a.keep), (0, SPAN + HALO, 0..SPAN));
        assert_eq!((b.from, b.keep.start), (HOP * (SPAN - HALO), HALO));
        let n = inner_end(1) + 5000;
        let last = window(2, Some(n));
        assert_eq!(2 * SPAN + last.keep.len(), 1 + n / HOP);
    }
}
