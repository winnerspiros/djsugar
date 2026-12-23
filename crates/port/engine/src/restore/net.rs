//! Our restoring network as it was trained (train_app.py `to_spec`, `band_mask`, `to_wave`): the piece is
//! levelled, turned to mid and side, transformed, compressed, run, and turned back the same way.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use djsugar_infer::{Kind, Session, Spec};
use djsugar_separation::stft::Centered;
use realfft::num_complex::Complex32;

use super::{Restorer, MODEL_RATE};

/// The model's files in the models folder go by this name (`restorer.rten`, its chip parts beside it).
pub const NAME: &str = "restorer";
/// DJ Sugar's own restorer (v2, sbM2 band L) for the NPU, the same input and output: taken first where it is on
/// hand; the CPU keeps [`NAME`]'s.
pub const OWN: &str = "restorer2";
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

/// The network's session on its chip. On the NPU it is let go once idle ([`crate::npu`]) and opened again on the
/// next piece.
struct Chip {
    session: Option<Box<dyn Session>>,
    kind: Kind,
    used: Instant,
    loaded: Option<crate::held::Loaded>,
    /// On the CPU only as the NPU would not open it (not for wrong answers): when the NPU was last tried.
    npu_tried: Option<Instant>,
}

/// How often the restorer on the CPU tries the NPU again, as the NPU comes back after it restarts.
const NPU_AGAIN: Duration = Duration::from_secs(30);

/// The network on the best chip that gives right answers, as a [`Restorer`].
pub struct Net {
    marker: String,
    dir: std::path::PathBuf,
    /// The network on the NPU and GPU: [`NAME`] or [`OWN`].
    name: &'static str,
    /// Held through each piece: a context in use is never let go.
    chip: Mutex<Chip>,
    /// Whether the chip's first piece came back as numbers (the CPU's always does).
    proven: AtomicBool,
    work: Mutex<Work>,
}

impl Net {
    /// The chip it runs on, as the log names it.
    pub fn chip(&self) -> Kind {
        self.chip.lock().unwrap_or_else(PoisonError::into_inner).kind
    }

    fn run(&self, spec: &[f32], keep: &[f32]) -> Result<Vec<f32>, String> {
        let mut chip = self.chip.lock().unwrap_or_else(PoisonError::into_inner);
        if chip.npu_tried.is_some_and(|t| t.elapsed() >= NPU_AGAIN) {
            self.back_to_npu(&mut chip);
        }
        let session = match chip.session.take() {
            Some(s) => s,
            None => self.reopen(&mut chip)?,
        };
        chip.used = Instant::now();
        let began = Instant::now();
        let out = run_on(session.as_ref(), spec, keep);
        chip.session = Some(session);
        let out = out?;
        let kind = chip.kind;
        if kind == Kind::Rten || self.proven.load(Ordering::Relaxed) {
            return Ok(out);
        }
        if out.iter().all(|v| v.is_finite()) {
            self.proven.store(true, Ordering::Relaxed);
            let (name, ms) = (self.name_on(kind), began.elapsed().as_millis());
            crate::note(&format!("better sound: {name}'s first piece on {kind} is right ({ms} ms), it stays there"));
            return Ok(out);
        }
        give_up(&self.dir, kind, "numbers that are not numbers");
        crate::note(&format!(
            "better sound: the restoring model gave numbers that are not numbers on {kind}, so that chip is given up \
             for it and the CPU takes over"
        ));
        let cpu = self.on_cpu(&mut chip)?;
        let out = run_on(cpu.as_ref(), spec, keep);
        chip.session = Some(cpu);
        out
    }

    /// The session on `chip`'s kind again, after its NPU context was let go; the CPU's where it will not open.
    fn reopen(&self, chip: &mut Chip) -> Result<Box<dyn Session>, String> {
        let kind = chip.kind;
        let mut backends = djsugar_infer::backends();
        backends.retain(|b| b.kind() == kind);
        let began = Instant::now();
        let opened = crate::npu::open("the restorer", || {
            djsugar_infer::open(&spec_of(self.name_on(kind)), &self.dir, &backends, None, &|_| Ok(()))
        });
        crate::npu::take_loads().iter().for_each(|l| crate::note(&format!("better sound: {l}")));
        match opened {
            Ok(opened) => {
                let ms = began.elapsed().as_millis();
                crate::note(&format!("better sound: the restoring model is back on {kind}, loaded in {ms} ms"));
                chip.loaded = Some(loaded(&self.dir, self.name_on(kind), kind));
                Ok(opened.session)
            }
            Err(e) => {
                crate::note(&format!(
                    "better sound: the restoring model did not open on {kind} again ({e}), the CPU takes over"
                ));
                let cpu = self.on_cpu(chip);
                chip.npu_tried = (kind == Kind::Qnn).then(Instant::now);
                cpu
            }
        }
    }

    /// The session on the NPU again where it opens there now, the CPU's kept where it does not.
    fn back_to_npu(&self, chip: &mut Chip) {
        chip.npu_tried = Some(Instant::now());
        if let Some(why) = crate::npu::given_up() {
            crate::note(&format!("better sound: the restoring model stays on the CPU: {why}"));
            chip.npu_tried = None;
            return;
        }
        let mut backends = djsugar_infer::backends();
        backends.retain(|b| b.kind() == Kind::Qnn);
        let opened = crate::npu::open("the restorer", || {
            djsugar_infer::open(&spec_of(self.name), &self.dir, &backends, None, &|_| Ok(()))
        });
        crate::npu::take_loads().iter().for_each(|l| crate::note(&format!("better sound: {l}")));
        if let Ok(opened) = opened {
            crate::note("better sound: the restoring model is back on the NPU");
            (chip.session, chip.kind, chip.npu_tried) = (Some(opened.session), Kind::Qnn, None);
            chip.loaded = Some(loaded(&self.dir, self.name, Kind::Qnn));
            self.proven.store(false, Ordering::Relaxed);
        }
    }

    /// The session on the CPU, from here on.
    fn on_cpu(&self, chip: &mut Chip) -> Result<Box<dyn Session>, String> {
        let session =
            djsugar_infer::open(&spec_of(NAME), &self.dir, &[Box::new(djsugar_infer::rten::Rten)], None, &|_| Ok(()))?
                .session;
        (chip.kind, chip.loaded) = (Kind::Rten, Some(loaded(&self.dir, NAME, Kind::Rten)));
        Ok(session)
    }

    /// The network `kind` runs: the CPU has only [`NAME`].
    fn name_on(&self, kind: Kind) -> &'static str {
        if kind == Kind::Rten {
            NAME
        } else {
            self.name
        }
    }
}

/// The restorer `name` as listed among the loaded models, on `kind`.
fn loaded(dir: &Path, name: &str, kind: Kind) -> crate::held::Loaded {
    let file = dir.join(kind.file(name));
    crate::held::Loaded::new("the restorer", kind, crate::held::file_bytes([file.with_extension("bin"), file]))
}

/// Lets the restorer's NPU context go if no piece has run on it for `idle`: true if it did.
pub(crate) fn let_go_npu(idle: Duration) -> bool {
    super::restorer().is_some_and(|r| r.let_go_npu(idle))
}

fn run_on(session: &dyn Session, spec: &[f32], keep: &[f32]) -> Result<Vec<f32>, String> {
    let out = session.run(&[(&SPEC_SHAPE, spec), (&KEEP_SHAPE, keep)])?.into_iter().next();
    out.filter(|o| o.len() == spec.len()).ok_or_else(|| "its output is not the shape of its input".into())
}

fn spec_of(name: &str) -> Spec {
    Spec { name: name.into(), inputs: vec![SPEC_SHAPE.to_vec(), KEEP_SHAPE.to_vec()] }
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

/// Opens the model in `dir` on the first chip that opens it, held chips left out with a line saying why; DJ
/// Sugar's own on the NPU first where it is taken ([`crate::npu::own`]), the published one where it does not open.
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
    let own = crate::npu::own() && dir.join(Kind::Qnn.file(OWN)).is_file();
    let began = Instant::now();
    let mut name = if own { OWN } else { NAME };
    let mut opened = Err(String::new());
    if own {
        let npu: Vec<_> = djsugar_infer::backends().into_iter().filter(|b| b.kind() == Kind::Qnn).collect();
        opened = crate::npu::open("the restorer", || djsugar_infer::open(&spec_of(OWN), dir, &npu, None, &|_| Ok(())));
        if let Err(why) = &opened {
            crate::note(&format!("better sound: {OWN} did not open on the NPU: {why}"));
            name = NAME;
        }
    }
    if opened.is_err() {
        opened =
            crate::npu::open("the restorer", || djsugar_infer::open(&spec_of(NAME), dir, &backends, None, &|_| Ok(())));
    }
    let opened = opened?;
    crate::npu::take_loads().iter().for_each(|l| crate::note(&format!("better sound: {l}")));
    for (kind, why) in &opened.refused {
        crate::note(&format!("better sound: the restoring model did not open on {kind}: {why}"));
    }
    let kind = opened.session.kind();
    crate::note(&format!("better sound: {name} opened on {kind} in {} ms", began.elapsed().as_millis()));
    // Layers are kept under the weights that made them, so new weights in the same place make them again.
    let size =
        if name == OWN { crate::held::file_bytes([dir.join(Kind::Qnn.file(OWN)).with_extension("bin")]) } else { size };
    let npu_refused = kind != Kind::Qnn && opened.refused.iter().any(|(k, _)| *k == Kind::Qnn);
    Ok(Net {
        marker: format!("{name} {size}"),
        dir: dir.to_owned(),
        name,
        chip: Mutex::new(Chip {
            session: Some(opened.session),
            kind,
            used: Instant::now(),
            loaded: Some(loaded(dir, name, kind)),
            npu_tried: npu_refused.then(Instant::now),
        }),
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

    fn let_go_npu(&self, idle: Duration) -> bool {
        // Held by a piece running: in use, so kept.
        let Ok(mut chip) = self.chip.try_lock() else { return false };
        if chip.kind != Kind::Qnn || chip.session.is_none() || chip.used.elapsed() < idle {
            return false;
        }
        (chip.session, chip.loaded) = (None, None);
        true
    }
}

#[cfg(test)]
mod tests;
