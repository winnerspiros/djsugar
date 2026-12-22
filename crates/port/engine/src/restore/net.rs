//! Our restoring network as it was trained (train_app.py `to_spec`, `band_mask`, `to_wave`): the piece is
//! levelled, turned to mid and side, transformed, compressed, run, and turned back the same way.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use djsugar_infer::{Kind, Session, Spec};
use djsugar_separation::stft::Centered;
use realfft::num_complex::Complex32;

use super::{Restorer, MODEL_RATE};

/// The model's files in the models folder go by this name (`restorer.rten`, its chip parts beside it).
pub const NAME: &str = "restorer";
pub const NET_FFT: usize = 1024;
pub const NET_HOP: usize = 256;
/// Frames of the transform in one piece, and bins kept of each (the top one is dropped).
pub const NET_FRAMES: usize = 512;
pub const NET_BINS: usize = NET_FFT / 2;
/// The trainer cut its excerpts to this many samples, so the centred transform gives exactly [`NET_FRAMES`].
pub const NET_PIECE: usize = (NET_FRAMES - 1) * NET_HOP;
/// Each piece is scaled to this RMS before the network and back after it, as in training.
pub const LEVEL_RMS: f32 = 0.1;
/// Magnitudes go in raised to this power (the trainer's `comp`).
pub const COMPRESS: f64 = 1.0 / 3.0;
const SQUEEZE: f32 = (COMPRESS - 1.0) as f32;
const SPREAD: f32 = (1.0 / COMPRESS - 1.0) as f32;
/// The keep mask falls from 1 to 0 over this much under the cut ...
pub const KEEP_FADE_HZ: f32 = 600.0;
/// ... and is all ones from this cut up: the song is whole.
pub const FULL_TOP_HZ: f32 = 19_500.0;
/// What the trainer wrote, one step of single precision over the square root of a half: kept so for parity.
#[allow(clippy::approx_constant)]
const MID_SIDE: f32 = 0.707_106_8;
const SPEC_SHAPE: [usize; 4] = [1, 4, NET_BINS, NET_FRAMES];
const KEEP_SHAPE: [usize; 4] = [1, 1, NET_BINS, 1];

/// Which bins of the input the network keeps for a song whose band ends at `cut_hz`: 1 well under the cut, a
/// raised-cosine fall over [`KEEP_FADE_HZ`] to 0 at it.
pub fn keep_mask(cut_hz: f32) -> Vec<f32> {
    (0..NET_BINS)
        .map(|k| {
            if cut_hz >= FULL_TOP_HZ {
                return 1.0;
            }
            let f = k as f32 * (MODEL_RATE as f32 / NET_FFT as f32);
            let x = ((cut_hz - f) / KEEP_FADE_HZ).clamp(0.0, 1.0);
            0.5 - 0.5 * (std::f32::consts::PI * x).cos()
        })
        .collect()
}

/// The gain that brings `input` to [`LEVEL_RMS`], over both channels.
pub fn level(input: &[[f32; 2]]) -> f32 {
    let sum: f64 = input.iter().flatten().map(|&v| f64::from(v) * f64::from(v)).sum();
    let rms = (sum / (2 * input.len()).max(1) as f64).sqrt() as f32;
    LEVEL_RMS / (rms + 1e-5)
}

/// The transform both ways between a piece and the network's tensor `[4, NET_BINS, NET_FRAMES]`: mid real, mid
/// imaginary, side real, side imaginary.
pub struct Spectra {
    stft: Centered,
    wave: [Vec<f32>; 2],
    bins: Vec<Complex32>,
}

impl Default for Spectra {
    fn default() -> Self {
        Self::new()
    }
}

impl Spectra {
    pub fn new() -> Self {
        let stft = Centered::new(NET_FFT, NET_HOP);
        let bins = vec![Complex32::default(); stft.frames(NET_PIECE) * stft.bins()];
        Spectra { stft, wave: [vec![0.0; NET_PIECE], vec![0.0; NET_PIECE]], bins }
    }

    /// `input` (of [`NET_PIECE`] frames) scaled by `gain`, as the network takes it, into `spec`.
    pub fn to_spec(&mut self, input: &[[f32; 2]], gain: f32, spec: &mut [f32]) {
        assert!(input.len() == NET_PIECE && spec.len() == 4 * NET_BINS * NET_FRAMES);
        let all = self.stft.bins();
        for (c, sign) in [(0, 1.0f32), (1, -1.0)] {
            for (w, f) in self.wave[c].iter_mut().zip(input) {
                *w = (f[0] * gain + sign * (f[1] * gain)) * MID_SIDE;
            }
            self.stft.analyse(&self.wave[c], &mut self.bins);
            for (t, frame) in self.bins.chunks_exact(all).enumerate() {
                for (k, z) in frame[..NET_BINS].iter().enumerate() {
                    let z = z * (z.norm() + 1e-7).powf(SQUEEZE);
                    spec[((2 * c) * NET_BINS + k) * NET_FRAMES + t] = z.re;
                    spec[((2 * c + 1) * NET_BINS + k) * NET_FRAMES + t] = z.im;
                }
            }
        }
    }

    /// The piece back from the network's `spec`, divided by the `gain` it went in at, into `out`.
    pub fn to_wave(&mut self, spec: &[f32], gain: f32, out: &mut [[f32; 2]]) {
        assert!(out.len() == NET_PIECE && spec.len() == 4 * NET_BINS * NET_FRAMES);
        let all = self.stft.bins();
        for c in 0..2 {
            for (t, frame) in self.bins.chunks_exact_mut(all).enumerate() {
                for (k, z) in frame.iter_mut().enumerate() {
                    *z = if k < NET_BINS {
                        let z = Complex32::new(
                            spec[((2 * c) * NET_BINS + k) * NET_FRAMES + t],
                            spec[((2 * c + 1) * NET_BINS + k) * NET_FRAMES + t],
                        );
                        z * (z.norm() + 1e-7).powf(SPREAD)
                    } else {
                        Complex32::default()
                    };
                }
            }
            self.stft.synthesise(&self.bins, &mut self.wave[c]);
        }
        for (j, f) in out.iter_mut().enumerate() {
            let (m, s) = (self.wave[0][j], self.wave[1][j]);
            *f = [(m + s) * MID_SIDE / gain, (m - s) * MID_SIDE / gain];
        }
    }
}

struct Work {
    spectra: Spectra,
    spec: Vec<f32>,
}

/// The network on the best chip that gives right answers, as a [`Restorer`].
pub struct Net {
    marker: String,
    dir: std::path::PathBuf,
    session: Mutex<Box<dyn Session>>,
    /// Whether the chip's first piece came back as numbers (the CPU's always does).
    proven: AtomicBool,
    work: Mutex<Work>,
    _loaded: crate::held::Loaded,
}

impl Net {
    /// The chip it runs on, as the log names it.
    pub fn chip(&self) -> Kind {
        self.session.lock().unwrap_or_else(PoisonError::into_inner).kind()
    }

    fn run(&self, spec: &[f32], keep: &[f32]) -> Result<Vec<f32>, String> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let out = run_on(session.as_ref(), spec, keep)?;
        let kind = session.kind();
        if kind == Kind::Rten || self.proven.load(Ordering::Relaxed) {
            return Ok(out);
        }
        if out.iter().all(|v| v.is_finite()) {
            self.proven.store(true, Ordering::Relaxed);
            crate::note(&format!("better sound: the restoring model's first piece on {kind} is right, it stays there"));
            return Ok(out);
        }
        give_up(&self.dir, kind, "numbers that are not numbers");
        crate::note(&format!(
            "better sound: the restoring model gave numbers that are not numbers on {kind}, so that chip is given up \
             for it and the CPU takes over"
        ));
        let spec_of = spec_of();
        *session = djsugar_infer::open(&spec_of, &self.dir, &[Box::new(djsugar_infer::rten::Rten)], None, &|_| Ok(()))?
            .session;
        run_on(session.as_ref(), spec, keep)
    }
}

fn run_on(session: &dyn Session, spec: &[f32], keep: &[f32]) -> Result<Vec<f32>, String> {
    let out = session.run(&[(&SPEC_SHAPE, spec), (&KEEP_SHAPE, keep)])?.into_iter().next();
    out.filter(|o| o.len() == spec.len()).ok_or_else(|| "its output is not the shape of its input".into())
}

fn spec_of() -> Spec {
    Spec { name: NAME.into(), inputs: vec![SPEC_SHAPE.to_vec(), KEEP_SHAPE.to_vec()] }
}

/// Remembers on this phone that `kind` gave wrong answers for the model, so it is not tried again.
fn give_up(dir: &Path, kind: Kind, why: &str) {
    #[cfg(unix)]
    if kind == Kind::LiteRtGpu {
        djsugar_infer::litert::give_up(dir, &kind.file(NAME), &format!("it gave {why}"));
    }
    let _ = (dir, kind, why);
}

/// Why `kind` is not tried for the model now, if it is not: given up before, or a GPU whose programs are not
/// compiled while a song plays (compiling stalls the screen).
fn held(dir: &Path, kind: Kind) -> Option<String> {
    #[cfg(unix)]
    if kind == Kind::LiteRtGpu {
        let file = kind.file(NAME);
        if let Some(why) = djsugar_infer::litert::given_up(dir, &file) {
            return Some(format!("given up before: {why}"));
        }
        let compiled = djsugar_infer::litert::compiled(dir, &file);
        let playing = crate::background::playing();
        return crate::separation::gpu_held(compiled, playing, false, crate::background::charging()).map(str::to_owned);
    }
    let _ = (dir, kind);
    None
}

/// Opens the model in `dir` on the first chip that opens it, held chips left out with a line saying why.
pub fn open(dir: &Path) -> Result<Net, String> {
    let size = std::fs::metadata(dir.join(Kind::Rten.file(NAME))).map_err(|e| format!("no {NAME}.rten: {e}"))?.len();
    let mut backends = djsugar_infer::backends();
    backends.retain(|b| match held(dir, b.kind()) {
        Some(why) => {
            crate::note(&format!("better sound: the restoring model is not put on {}: {why}", b.kind()));
            false
        }
        None => true,
    });
    let opened = djsugar_infer::open(&spec_of(), dir, &backends, None, &|_| Ok(()))?;
    djsugar_infer::qnn::take_loads().iter().for_each(|l| crate::note(&format!("better sound: {l}")));
    for (kind, why) in &opened.refused {
        crate::note(&format!("better sound: the restoring model did not open on {kind}: {why}"));
    }
    let kind = opened.session.kind();
    let file = dir.join(kind.file(NAME));
    let on_disk = crate::held::file_bytes([file.with_extension("bin"), file]);
    Ok(Net {
        _loaded: crate::held::Loaded::new("the restorer", kind, on_disk),
        marker: format!("{NAME} {size}"),
        dir: dir.to_owned(),
        session: Mutex::new(opened.session),
        proven: AtomicBool::new(false),
        work: Mutex::new(Work { spectra: Spectra::new(), spec: vec![0.0; 4 * NET_BINS * NET_FRAMES] }),
    })
}

impl Restorer for Net {
    fn marker(&self) -> &str {
        &self.marker
    }

    fn piece_frames(&self) -> usize {
        NET_PIECE
    }

    fn restore(&self, input: &[[f32; 2]], cut_hz: f32, out: &mut [[f32; 2]]) -> Result<(), String> {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let Work { spectra, spec } = &mut *work;
        let gain = level(input);
        spectra.to_spec(input, gain, spec);
        let got = self.run(spec, &keep_mask(cut_hz))?;
        spectra.to_wave(&got, gain, out);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
