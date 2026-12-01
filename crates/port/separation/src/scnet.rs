//! SCNet (Tong et al. 2024, code and weights MIT): band-split convolutions down the spectrum, six dual-path LSTM
//! layers across frequency and time, convolutions back up to each stem's complex spectrum. About 9 dB on MUSDB18
//! against Spleeter's 5. Activations are frequency, then time, then channel: `d[(f * t + j) * c + k]`.

use std::sync::OnceLock;

use realfft::num_complex::Complex32;
use realfft::RealFftPlanner;
use safetensors::SafeTensors;

use crate::spleeter::cpu::threads;

/// The stems in the order [`separate`] gives them.
pub const STEMS: [&str; 4] = ["drums", "bass", "other", "vocals"];
const NFFT: usize = 4096;
const HOP: usize = 1024;
const BINS: usize = NFFT / 2 + 1;
const DIMS: [usize; 4] = [4, 32, 64, 128];
/// Where the low and middle bands end, as shares of the bins.
const SHARE: [f64; 2] = [0.175, 0.392];
const STRIDE: [usize; 3] = [1, 4, 16];
const KERNEL: [usize; 3] = [3, 4, 16];
const DEPTHS: [usize; 3] = [3, 2, 1];
const EPS: f32 = 1e-5;
/// Rows of a layer's output one thread works on at a time: its patches fit in a few megabytes.
const BLOCK: usize = 2048;

struct X {
    f: usize,
    t: usize,
    c: usize,
    d: Vec<f32>,
}

/// Runs `f(first row, rows)` over `out`, `width` values a row, [`BLOCK`] rows at a time, shared between threads.
fn par_rows(out: &mut [f32], width: usize, f: impl Fn(usize, &mut [f32]) + Sync) {
    use rayon::prelude::*;
    pool().install(|| out.par_chunks_mut(BLOCK * width).enumerate().for_each(|(i, chunk)| f(i * BLOCK, chunk)));
}

/// SCNet's threads, made once: [`threads`] of them, at the priority of whoever first separates.
fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let n = threads();
        let mut b = rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("scnet-{i}"));
        if let Some(start) = START.get() {
            b = b.start_handler(*start);
        }
        b.build().unwrap_or_else(|_| rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("one thread"))
    })
}

static START: OnceLock<fn(usize)> = OnceLock::new();

/// Runs `f` as each of SCNet's threads starts, e.g. to lower its priority. Only before the first separation.
/// The network between the transforms run elsewhere (an NPU): the normalised spectrogram `[bins][frames][4]` to
/// `[bins][frames][16]`, or None, and it runs here, for a piece it doesn't take.
pub type Elsewhere = dyn Fn(&[f32], usize) -> Option<Vec<f32>> + Send + Sync;

static ELSEWHERE: std::sync::OnceLock<Box<Elsewhere>> = std::sync::OnceLock::new();

/// Runs the network with `run` from now on, wherever it takes the piece.
pub fn run_elsewhere(run: Box<Elsewhere>) {
    let _ = ELSEWHERE.set(run);
}

pub fn on_thread_start(f: fn(usize)) {
    let _ = START.set(f);
}

/// `e^x` to about 2 parts in 10^7 (Cephes' polynomial), with no branches or calls so loops over it vectorise.
#[inline(always)]
fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    let n = (x * std::f32::consts::LOG2_E).round();
    let r = x - n * 0.693_359_4 + n * 2.121_944_4e-4;
    let p = 1.987_569_1e-4;
    let p = p * r + 1.398_199_9e-3;
    let p = p * r + 8.333_452e-3;
    let p = p * r + 4.166_579_6e-2;
    let p = p * r + 1.666_666_5e-1;
    let p = p * r + 0.5;
    let y = p * r * r + r + 1.0;
    y * f32::from_bits(((n as i32 + 127) as u32) << 23)
}

#[inline(always)]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + exp(-x))
}

#[inline(always)]
fn tanh(x: f32) -> f32 {
    2.0 / (1.0 + exp(-2.0 * x)) - 1.0
}

fn sigmoids(v: &mut [f32]) {
    v.iter_mut().for_each(|x| *x = sigmoid(*x));
}

/// The error function to 1.5e-7 (Abramowitz and Stegun 7.1.26), for GELU.
fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let p = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    (1.0 - p * exp(-x * x)).copysign(x)
}

fn gelu(v: &mut [f32]) {
    for x in v {
        *x = 0.5 * *x * (1.0 + erf(*x * std::f32::consts::FRAC_1_SQRT_2));
    }
}

/// A weight matrix used as `y = x · W`, in 8 bits on the CPU's integer dot products: on MUSDB18, 31% less work
/// than f32 for 0.01 dB less.
struct Dense {
    q: djsugar_asr::linear::Linear,
    out: usize,
}

thread_local! {
    static INT8: (djsugar_asr::linear::Kernel, std::cell::RefCell<(djsugar_asr::linear::Scratch, Vec<f32>)>) =
        Default::default();
}

impl Dense {
    /// From `rows`, `[out][in]` as checkpoints keep them.
    fn new(rows: &[f32], out: usize, inp: usize) -> Self {
        let q = INT8.with(|(k, _)| djsugar_asr::linear::Linear::new(rows, out, inp, None).ready(k, false));
        Dense { q, out }
    }

    /// `y = x · W`, or `y += x · W` when `add`, for `m` rows of `x`.
    fn mul(&self, x: &[f32], m: usize, y: &mut [f32], add: bool) {
        INT8.with(|(k, s)| {
            // Taken, not borrowed: waiting on the pool, this thread may run another product meanwhile.
            let (mut scratch, mut tmp) = s.take();
            self.q.forward(k, &x[..m * self.q.inp], m, &mut tmp, &mut scratch);
            let y = &mut y[..m * self.out];
            if add {
                y.iter_mut().zip(tmp.iter()).for_each(|(a, b)| *a += b);
            } else {
                y.copy_from_slice(&tmp);
            }
            s.replace((scratch, tmp));
        });
    }
}

/// A convolution as one matrix product of patches: each tap is a (frequency, time) offset from an output's source.
struct Conv {
    w: Dense,
    b: Vec<f32>,
    out: usize,
    taps: Vec<(isize, isize)>,
}

impl Conv {
    /// From weights `[out, in, kf, kt]` centred by (`cf`, `ct`).
    fn new(w: &[f32], shape: [usize; 4], b: Option<Vec<f32>>, centre: (usize, usize)) -> Self {
        let [o, i, kf, kt] = shape;
        let taps: Vec<_> = (0..kf)
            .flat_map(|a| (0..kt).map(move |c| (a as isize - centre.0 as isize, c as isize - centre.1 as isize)))
            .collect();
        // Rows of (tap, in) per output.
        let q = taps.len() * i;
        let mut rows = vec![0.0; o * q];
        for oo in 0..o {
            for ii in 0..i {
                for a in 0..kf {
                    for c in 0..kt {
                        rows[oo * q + (a * kt + c) * i + ii] = w[((oo * i + ii) * kf + a) * kt + c];
                    }
                }
            }
        }
        Conv { w: Dense::new(&rows, o, q), b: b.unwrap_or_else(|| vec![0.0; o]), out: o, taps }
    }

    /// Output row `f` reads input rows `f * stride - shift` plus each tap's offset; outside `x` is zero.
    fn run(&self, x: &X, stride: usize, shift: isize, rows: usize) -> X {
        let (t, ic, o) = (x.t, x.c, self.out);
        let q = self.taps.len() * ic;
        let mut out = vec![0.0; rows * t * o];
        par_rows(&mut out, o, |first, chunk| {
            let n = chunk.len() / o;
            let mut cols = vec![0.0f32; n * q];
            for r in 0..n {
                let (f, j) = ((first + r) / t, (first + r) % t);
                for (k, &(df, dt)) in self.taps.iter().enumerate() {
                    let (sf, st) = ((f * stride) as isize - shift + df, j as isize + dt);
                    let dst = &mut cols[r * q + k * ic..][..ic];
                    if (0..x.f as isize).contains(&sf) && (0..t as isize).contains(&st) {
                        dst.copy_from_slice(&x.d[(sf as usize * t + st as usize) * ic..][..ic]);
                    }
                }
                chunk[r * o..][..o].copy_from_slice(&self.b);
            }
            self.w.mul(&cols, n, chunk, true);
        });
        X { f: rows, t, c: o, d: out }
    }
}

/// GroupNorm with one group: over each frequency row's (time, channel) when `rows`, else over everything.
struct Norm {
    g: Vec<f32>,
    b: Vec<f32>,
}

impl Norm {
    fn run(&self, x: &mut X, rows: bool) {
        let span = if rows { x.t * x.c } else { x.d.len() };
        let c = x.c;
        let norm = |part: &mut [f32]| {
            let n = part.len() as f64;
            let mean = part.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
            let var = part.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / n;
            let (mean, scale) = (mean as f32, (1.0 / (var + f64::from(EPS)).sqrt()) as f32);
            for px in part.chunks_exact_mut(c) {
                for ((v, g), b) in px.iter_mut().zip(&self.g).zip(&self.b) {
                    *v = (*v - mean) * scale * g + b;
                }
            }
        };
        if rows {
            use rayon::prelude::*;
            pool().install(|| x.d.par_chunks_mut(span).for_each(norm));
        } else {
            norm(&mut x.d);
        }
    }
}

/// One residual layer of a convolution module, along time within each frequency row.
struct ConvLayer {
    norm: Norm,
    up: Conv,
    /// Depthwise, 3 taps a channel: [channel][tap].
    depth_w: Vec<f32>,
    depth_b: Vec<f32>,
    norm2: Norm,
    down: Conv,
}

impl ConvLayer {
    fn run(&self, x: &mut X) {
        let mut y = X { f: x.f, t: x.t, c: x.c, d: x.d.clone() };
        self.norm.run(&mut y, true);
        let y = self.up.run(&y, 1, 0, x.f);
        let h = y.c / 2;
        let mut z = X { f: y.f, t: y.t, c: h, d: vec![0.0; y.f * y.t * h] };
        for (dst, src) in z.d.chunks_exact_mut(h).zip(y.d.chunks_exact(2 * h)) {
            for k in 0..h {
                dst[k] = src[k] * sigmoid(src[h + k]);
            }
        }
        let (t, mut w) = (z.t, X { f: z.f, t: z.t, c: h, d: vec![0.0; z.d.len()] });
        for f in 0..z.f {
            for j in 0..t {
                let out = &mut w.d[(f * t + j) * h..][..h];
                out.copy_from_slice(&self.depth_b);
                for (tap, dt) in [-1isize, 0, 1].into_iter().enumerate() {
                    let s = j as isize + dt;
                    if !(0..t as isize).contains(&s) {
                        continue;
                    }
                    let src = &z.d[(f * t + s as usize) * h..][..h];
                    for k in 0..h {
                        out[k] += self.depth_w[k * 3 + tap] * src[k];
                    }
                }
            }
        }
        self.norm2.run(&mut w, true);
        w.d.iter_mut().for_each(|v| *v *= sigmoid(*v));
        let y = self.down.run(&w, 1, 0, w.f);
        x.d.iter_mut().zip(&y.d).for_each(|(a, b)| *a += b);
    }
}

struct Down {
    convs: [Conv; 3],
    modules: [Vec<ConvLayer>; 3],
    global: Conv,
}

/// Where each band starts, ends and is padded, for `rows` bins.
fn bands(rows: usize) -> [(usize, usize, usize, usize); 3] {
    let e1 = (rows as f64 * SHARE[0]).ceil() as usize;
    let e2 = (rows as f64 * (SHARE[0] + SHARE[1])).ceil() as usize;
    let span = [(0, e1), (e1, e2), (e2, rows)];
    std::array::from_fn(|b| {
        let (from, to) = span[b];
        let len = to - from;
        let pad = if STRIDE[b] == 1 { KERNEL[b] - 1 } else { (STRIDE[b] - len % STRIDE[b]) % STRIDE[b] };
        let out = (len + pad - KERNEL[b]) / STRIDE[b] + 1;
        (from, to, pad / 2, out)
    })
}

impl Down {
    /// The block's output, its skip, and each band's rows out.
    fn run(&self, x: &X) -> (X, X, [usize; 3]) {
        let mut parts = Vec::new();
        let mut lens = [0; 3];
        for (b, (from, to, left, out)) in bands(x.f).into_iter().enumerate() {
            let band = X { f: to - from, t: x.t, c: x.c, d: x.d[from * x.t * x.c..to * x.t * x.c].to_vec() };
            let mut y = self.convs[b].run(&band, STRIDE[b], left as isize, out);
            for layer in &self.modules[b] {
                layer.run(&mut y);
            }
            gelu(&mut y.d);
            lens[b] = out;
            parts.extend(y.d);
        }
        let skip = X { f: lens.iter().sum(), t: x.t, c: self.global.out, d: parts };
        let out = self.global.run(&skip, 1, 0, skip.f);
        (out, skip, lens)
    }
}

/// Fusion with the skip, then each band back up to its bins.
struct Up {
    fuse: Conv,
    /// Per band: weights in to (tap, out), bias, taps.
    trs: [(Dense, Vec<f32>, usize); 3],
    out: usize,
}

impl Up {
    fn run(&self, mut x: X, skip: &X, lens: [usize; 3], rows: usize) -> X {
        x.d.iter_mut().zip(&skip.d).for_each(|(a, b)| *a += b);
        let y = self.fuse.run(&x, 1, 0, x.f);
        let c = y.c / 2;
        let mut z = X { f: y.f, t: y.t, c, d: vec![0.0; y.f * y.t * c] };
        for (dst, src) in z.d.chunks_exact_mut(c).zip(y.d.chunks_exact(2 * c)) {
            for k in 0..c {
                dst[k] = src[k] * sigmoid(src[c + k]);
            }
        }
        let (t, o) = (z.t, self.out);
        let mut out = Vec::with_capacity(rows * t * o);
        let mut from = 0;
        for (b, (start, end, _, _)) in bands(rows).into_iter().enumerate() {
            let (w, bias, k) = &self.trs[b];
            let (orig, n) = (end - start, lens[b]);
            let src = &z.d[from * t * c..(from + n) * t * c];
            from += n;
            let mut prod = vec![0.0; n * t * k * o];
            par_rows(&mut prod, k * o, |first, chunk| {
                let m = chunk.len() / (k * o);
                w.mul(&src[first * c..], m, chunk, false);
            });
            let full = (n - 1) * STRIDE[b] + k;
            let mut band = vec![0.0f32; full * t * o];
            for f in 0..n {
                for j in 0..t {
                    let p = &prod[(f * t + j) * k * o..][..k * o];
                    for tap in 0..*k {
                        let dst = &mut band[((f * STRIDE[b] + tap) * t + j) * o..][..o];
                        dst.iter_mut().zip(&p[tap * o..][..o]).for_each(|(d, v)| *d += v);
                    }
                }
            }
            let cut = full.abs_diff(orig) / 2;
            for px in band[cut * t * o..(cut + orig) * t * o].chunks_exact(o) {
                out.extend(px.iter().zip(bias).map(|(v, b)| v + b));
            }
        }
        X { f: rows, t, c: o, d: out }
    }
}

/// A bidirectional LSTM's weights, per direction: input, recurrent, both biases summed.
struct Lstm {
    dirs: [(Dense, Dense, Vec<f32>); 2],
    h: usize,
}

impl Lstm {
    /// Both directions' outputs side by side, `[row][2h]`, along frequency (`along_f`) or time.
    fn run(&self, x: &X, along_f: bool) -> Vec<f32> {
        let (h, t) = (self.h, x.t);
        let (steps, batch) = if along_f { (x.f, x.t) } else { (x.t, x.f) };
        let row = move |step: usize, b: usize| if along_f { step * t + b } else { b * t + step };
        let rows = x.f * x.t;
        let mut out = vec![0.0f32; rows * 2 * h];
        for (dir, (input_w, hidden_w, bias)) in self.dirs.iter().enumerate() {
            let mut gx = vec![0.0f32; rows * 4 * h];
            par_rows(&mut gx, 4 * h, |first, chunk| {
                let m = chunk.len() / (4 * h);
                for r in chunk.chunks_exact_mut(4 * h) {
                    r.copy_from_slice(bias);
                }
                input_w.mul(&x.d[first * x.c..], m, chunk, true);
            });
            // Sequences run start to end in parts, no waiting on each other per step; four parts a thread, so on a
            // phone's mixed cores the fast ones take over parts from the slow rather than wait on them.
            let per = batch.div_ceil(4 * threads()).max(1);
            let parts: Vec<(usize, Vec<f32>)> = pool().install(|| {
                use rayon::prelude::*;
                let starts: Vec<usize> = (0..batch).step_by(per).collect();
                starts
                    .into_par_iter()
                    .map(|b0| {
                        let nb = per.min(batch - b0);
                        let (mut hs, mut cs, mut g) = (vec![0.0; nb * h], vec![0.0; nb * h], vec![0.0; nb * 4 * h]);
                        let mut seen = vec![0.0f32; steps * nb * h];
                        for n in 0..steps {
                            let step = if dir == 0 { n } else { steps - 1 - n };
                            for b in 0..nb {
                                g[b * 4 * h..][..4 * h].copy_from_slice(&gx[row(step, b0 + b) * 4 * h..][..4 * h]);
                            }
                            hidden_w.mul(&hs, nb, &mut g, true);
                            for b in 0..nb {
                                let gb = &mut g[b * 4 * h..][..4 * h];
                                let (ifs, rest) = gb.split_at_mut(2 * h);
                                let (gs, os) = rest.split_at_mut(h);
                                sigmoids(ifs);
                                sigmoids(os);
                                gs.iter_mut().for_each(|x| *x = tanh(*x));
                                let (is, fs) = ifs.split_at(h);
                                let (c, hb) = (&mut cs[b * h..][..h], &mut hs[b * h..][..h]);
                                for k in 0..h {
                                    c[k] = fs[k] * c[k] + is[k] * gs[k];
                                    hb[k] = os[k] * tanh(c[k]);
                                }
                            }
                            seen[step * nb * h..][..nb * h].copy_from_slice(&hs);
                        }
                        (b0, seen)
                    })
                    .collect()
            });
            for (b0, seen) in parts {
                let nb = seen.len() / (steps * h);
                for step in 0..steps {
                    for b in 0..nb {
                        let dst = &mut out[row(step, b0 + b) * 2 * h + dir * h..][..h];
                        dst.copy_from_slice(&seen[(step * nb + b) * h..][..h]);
                    }
                }
            }
        }
        out
    }
}

struct DualPath {
    norms: [Norm; 2],
    lstms: [Lstm; 2],
    /// Linear and bias, per path.
    linears: [(Dense, Vec<f32>); 2],
}

impl DualPath {
    fn run(&self, x: &mut X) {
        for path in 0..2 {
            let mut y = X { f: x.f, t: x.t, c: x.c, d: x.d.clone() };
            self.norms[path].run(&mut y, false);
            let hs = self.lstms[path].run(&y, path == 0);
            let (w, b) = &self.linears[path];
            let two_h = 2 * self.lstms[path].h;
            let mut lin = vec![0.0f32; x.d.len()];
            par_rows(&mut lin, x.c, |first, chunk| {
                let m = chunk.len() / x.c;
                for r in chunk.chunks_exact_mut(x.c) {
                    r.copy_from_slice(b);
                }
                w.mul(&hs[first * two_h..], m, chunk, true);
            });
            x.d.iter_mut().zip(&lin).for_each(|(a, v)| *a += v);
        }
    }
}

/// The real FFT along time of each frequency row and channel (ortho), real parts then imaginary as channels.
fn along_time(x: &X, planner: &mut RealFftPlanner<f32>) -> X {
    let (t, c) = (x.t, x.c);
    let (fft, n) = (planner.plan_fft_forward(t), t / 2 + 1);
    let scale = 1.0 / (t as f32).sqrt();
    let mut out = X { f: x.f, t: n, c: 2 * c, d: vec![0.0; x.f * n * 2 * c] };
    let (mut buf, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    for f in 0..x.f {
        for k in 0..c {
            for j in 0..t {
                buf[j] = x.d[(f * t + j) * c + k];
            }
            let _ = fft.process(&mut buf, &mut spec);
            for (j, z) in spec.iter().enumerate() {
                out.d[(f * n + j) * 2 * c + k] = z.re * scale;
                out.d[(f * n + j) * 2 * c + c + k] = z.im * scale;
            }
        }
    }
    out
}

fn back_in_time(x: &X, planner: &mut RealFftPlanner<f32>) -> X {
    let (n, c) = (x.t, x.c / 2);
    let t = 2 * (n - 1);
    let fft = planner.plan_fft_inverse(t);
    let scale = 1.0 / (t as f32).sqrt();
    let mut out = X { f: x.f, t, c, d: vec![0.0; x.f * t * c] };
    let (mut spec, mut buf) = (fft.make_input_vec(), fft.make_output_vec());
    for f in 0..x.f {
        for k in 0..c {
            for (j, z) in spec.iter_mut().enumerate() {
                let p = (f * n + j) * 2 * c;
                *z = Complex32::new(x.d[p + k], x.d[p + c + k]);
            }
            spec[0].im = 0.0;
            spec[n - 1].im = 0.0;
            let _ = fft.process(&mut spec, &mut buf);
            for (j, v) in buf.iter().enumerate() {
                out.d[(f * t + j) * c + k] = v * scale;
            }
        }
    }
    out
}

pub struct Net {
    down: Vec<Down>,
    paths: Vec<DualPath>,
    up: Vec<Up>,
}

/// A tensor as f32 values, whichever of f32, f16 or bf16 it was stored as.
fn tensor(st: &SafeTensors, name: &str) -> Result<(Vec<f32>, Vec<usize>), String> {
    let t = st.tensor(name).map_err(|e| format!("{name}: {e}"))?;
    let d = t.data();
    let v = match t.dtype() {
        safetensors::Dtype::F32 => d.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect(),
        safetensors::Dtype::F16 => d.as_chunks::<2>().0.iter().map(|b| half::f16::from_le_bytes(*b).to_f32()).collect(),
        safetensors::Dtype::BF16 => {
            d.as_chunks::<2>().0.iter().map(|b| half::bf16::from_le_bytes(*b).to_f32()).collect()
        }
        other => return Err(format!("{name}: {other:?} weights")),
    };
    Ok((v, t.shape().to_vec()))
}

impl Net {
    /// Loads the official checkpoint's weights, as safetensors under PyTorch's names.
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let st = SafeTensors::deserialize(bytes).map_err(|e| e.to_string())?;
        let get = |n: &str| tensor(&st, n);
        let opt = |n: &str| st.tensor(n).is_ok().then(|| get(n).map(|v| v.0)).transpose();
        let shape4 = |s: &[usize]| -> [usize; 4] {
            [s[0], s[1], s.get(2).copied().unwrap_or(1), s.get(3).copied().unwrap_or(1)]
        };
        let norm = |p: &str| -> Result<Norm, String> {
            Ok(Norm { g: get(&format!("{p}.weight"))?.0, b: get(&format!("{p}.bias"))?.0 })
        };
        let mut down = Vec::new();
        let mut up = Vec::new();
        for l in 0..3 {
            let p = format!("encoder.{l}");
            let convs = (0..3)
                .map(|b| {
                    let (w, s) = get(&format!("{p}.SDlayer.convs.{b}.weight"))?;
                    Ok(Conv::new(&w, shape4(&s), opt(&format!("{p}.SDlayer.convs.{b}.bias"))?, (0, 0)))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let modules = (0..3)
                .map(|b| {
                    (0..DEPTHS[b])
                        .map(|d| {
                            let q = format!("{p}.conv_modules.{b}.layers.{d}");
                            let (uw, us) = get(&format!("{q}.1.weight"))?;
                            let (dw, ds) = get(&format!("{q}.6.weight"))?;
                            Ok(ConvLayer {
                                norm: norm(&format!("{q}.0"))?,
                                up: Conv::new(
                                    &uw,
                                    shape4(&[us[0], us[1], 1, us[2]]),
                                    opt(&format!("{q}.1.bias"))?,
                                    (0, 1),
                                ),
                                depth_w: get(&format!("{q}.3.weight"))?.0,
                                depth_b: get(&format!("{q}.3.bias"))?.0,
                                norm2: norm(&format!("{q}.4"))?,
                                down: Conv::new(
                                    &dw,
                                    shape4(&[ds[0], ds[1], 1, ds[2]]),
                                    opt(&format!("{q}.6.bias"))?,
                                    (0, 0),
                                ),
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()
                })
                .collect::<Result<Vec<_>, String>>()?;
            let (gw, gs) = get(&format!("{p}.globalconv.weight"))?;
            down.push(Down {
                convs: convs.try_into().map_err(|_| "bands")?,
                modules: modules.try_into().map_err(|_| "bands")?,
                global: Conv::new(&gw, shape4(&gs), opt(&format!("{p}.globalconv.bias"))?, (1, 1)),
            });
            // Decoder `2 - l` undoes encoder `l`.
            let q = format!("decoder.{}", 2 - l);
            let (fw, fs) = get(&format!("{q}.0.conv.weight"))?;
            // The fusion convolves the input twice over (x, x): the same as once with both halves' weights summed.
            let [o, i2, kf, kt] = shape4(&fs);
            let i = i2 / 2;
            let mut folded = vec![0.0; o * i * kf * kt];
            for oo in 0..o {
                for ii in 0..i {
                    for k in 0..kf * kt {
                        folded[(oo * i + ii) * kf * kt + k] =
                            fw[(oo * i2 + ii) * kf * kt + k] + fw[(oo * i2 + i + ii) * kf * kt + k];
                    }
                }
            }
            let fuse = Conv::new(&folded, [o, i, kf, kt], opt(&format!("{q}.0.conv.bias"))?, (1, 1));
            let mut out = 0;
            let trs = (0..3)
                .map(|b| {
                    let (w, s) = get(&format!("{q}.1.convtrs.{b}.weight"))?;
                    let (ci, co, k) = (s[0], s[1], s[2]);
                    out = co;
                    // Rows of (tap, out), each over the inputs.
                    let mut rows = vec![0.0; k * co * ci];
                    for ii in 0..ci {
                        for oo in 0..co {
                            for j in 0..k {
                                rows[(j * co + oo) * ci + ii] = w[(ii * co + oo) * k + j];
                            }
                        }
                    }
                    let wr = Dense::new(&rows, k * co, ci);
                    let bias = opt(&format!("{q}.1.convtrs.{b}.bias"))?.unwrap_or_else(|| vec![0.0; co]);
                    Ok((wr, bias, k))
                })
                .collect::<Result<Vec<_>, String>>()?;
            up.push(Up { fuse, trs: trs.try_into().map_err(|_| "bands")?, out });
        }
        up.reverse();
        let mut paths = Vec::new();
        for n in 0.. {
            let p = format!("separation_net.dp_modules.{n}");
            if st.tensor(&format!("{p}.norm_layers.0.weight")).is_err() {
                break;
            }
            let lstm = |k: usize| -> Result<Lstm, String> {
                let dirs = ["", "_reverse"].map(|r| -> Result<_, String> {
                    let q = format!("{p}.lstm_layers.{k}");
                    let (input_w, s) = get(&format!("{q}.weight_ih_l0{r}"))?;
                    let (hidden_w, sh) = get(&format!("{q}.weight_hh_l0{r}"))?;
                    let b: Vec<f32> = get(&format!("{q}.bias_ih_l0{r}"))?
                        .0
                        .iter()
                        .zip(get(&format!("{q}.bias_hh_l0{r}"))?.0)
                        .map(|(a, b)| a + b)
                        .collect();
                    Ok((Dense::new(&input_w, s[0], s[1]), Dense::new(&hidden_w, sh[0], sh[1]), b))
                });
                let [a, b] = dirs;
                Ok(Lstm { h: get(&format!("{p}.lstm_layers.{k}.weight_hh_l0"))?.1[1], dirs: [a?, b?] })
            };
            let lin = |k: usize| -> Result<(Dense, Vec<f32>), String> {
                let (w, s) = get(&format!("{p}.linear_layers.{k}.weight"))?;
                Ok((Dense::new(&w, s[0], s[1]), get(&format!("{p}.linear_layers.{k}.bias"))?.0))
            };
            paths.push(DualPath {
                norms: [norm(&format!("{p}.norm_layers.0"))?, norm(&format!("{p}.norm_layers.1"))?],
                lstms: [lstm(0)?, lstm(1)?],
                linears: [lin(0)?, lin(1)?],
            });
        }
        Ok(Net { down, paths, up })
    }

    /// The four stems' stereo samples for a stereo piece.
    pub fn forward(&self, mix: [&[f32]; 2]) -> [[Vec<f32>; 2]; 4] {
        let len = mix[0].len();
        let mut pad = HOP - len % HOP;
        if ((len + pad) / HOP).is_multiple_of(2) {
            pad += HOP;
        }
        let padded = len + pad;
        let frames = padded / HOP + 1;
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(NFFT);
        let norm = 1.0 / (NFFT as f32).sqrt();
        let mut x = X { f: BINS, t: frames, c: DIMS[0], d: vec![0.0; BINS * frames * DIMS[0]] };
        let (mut buf, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
        for (ch, m) in mix.iter().enumerate() {
            // Centred frames, the signal mirrored at its ends as torch.stft does.
            let at = |i: isize| -> f32 {
                let i = if i < 0 { -i } else { i };
                let i = if i as usize >= padded { 2 * (padded as isize - 1) - i } else { i } as usize;
                m.get(i).copied().unwrap_or(0.0)
            };
            for j in 0..frames {
                for (n, v) in buf.iter_mut().enumerate() {
                    *v = at((j * HOP + n) as isize - (NFFT / 2) as isize);
                }
                let _ = fft.process(&mut buf, &mut spec);
                for (f, z) in spec.iter().enumerate() {
                    let p = (f * frames + j) * DIMS[0] + ch * 2;
                    x.d[p] = z.re * norm;
                    x.d[p + 1] = z.im * norm;
                }
            }
        }
        let n = x.d.len() as f64;
        let mean = x.d.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
        let std = (x.d.iter().map(|&v| (f64::from(v) - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
        let (mean, scale) = (mean as f32, 1.0 / (1e-5 + std as f32));
        x.d.iter_mut().for_each(|v| *v = (*v - mean) * scale);

        let out = STEMS.len() * DIMS[0];
        if let Some(d) = ELSEWHERE.get().and_then(|run| run(&x.d, frames)).filter(|d| d.len() == BINS * frames * out) {
            x = X { f: BINS, t: frames, c: out, d };
        } else {
            let mut skips = Vec::new();
            for d in &self.down {
                let rows = x.f;
                let (out, skip, lens) = d.run(&x);
                skips.push((skip, lens, rows));
                x = out;
            }
            for (i, p) in self.paths.iter().enumerate() {
                p.run(&mut x);
                x = if i % 2 == 0 { along_time(&x, &mut planner) } else { back_in_time(&x, &mut planner) };
            }
            for u in &self.up {
                let (skip, lens, rows) = skips.pop().expect("one skip a level");
                x = u.run(x, &skip, lens, rows);
            }
        }

        let ifft = planner.plan_fft_inverse(NFFT);
        let (mut spec, mut frame) = (ifft.make_input_vec(), ifft.make_output_vec());
        let whole = NFFT + HOP * (frames - 1);
        let std = std as f32;
        std::array::from_fn(|s| {
            std::array::from_fn(|ch| {
                let mut sum = vec![0.0f32; whole];
                let mut count = vec![0.0f32; whole];
                let c = s * 4 + ch * 2;
                for j in 0..frames {
                    for (f, z) in spec.iter_mut().enumerate() {
                        let p = (f * frames + j) * x.c + c;
                        *z = Complex32::new(x.d[p] * std + mean, x.d[p + 1] * std + mean);
                    }
                    spec[0].im = 0.0;
                    spec[BINS - 1].im = 0.0;
                    let _ = ifft.process(&mut spec, &mut frame);
                    for (n, v) in frame.iter().enumerate() {
                        sum[j * HOP + n] += v * norm;
                        count[j * HOP + n] += 1.0;
                    }
                }
                (0..len).map(|i| sum[i + NFFT / 2] / count[i + NFFT / 2]).collect()
            })
        })
    }
}

/// Separates a stereo track at 44.1 kHz into [`STEMS`], `segment` seconds at a time, a quarter overlapping.
/// `going(done, all)` follows the pieces; None if it said stop.
pub fn separate(
    net: &Net,
    mix: [&[f32]; 2],
    segment: f32,
    going: impl Fn(usize, usize) -> bool,
) -> Option<[[Vec<f32>; 2]; 4]> {
    separate_with(net, mix, segment, going, |_, _| {})
}

/// As [`separate`], handing `done` each stretch as it is final: its start and the stems there, so they can play
/// while the rest is still separated.
pub fn separate_with(
    net: &Net,
    mix: [&[f32]; 2],
    segment: f32,
    going: impl Fn(usize, usize) -> bool,
    mut done: impl FnMut(usize, [[&[f32]; 2]; 4]),
) -> Option<[[Vec<f32>; 2]; 4]> {
    let len = mix[0].len();
    let seg = ((segment * crate::SAMPLE_RATE as f32) as usize).min(len.max(1));
    // A quarter overlapping: a fifth less work than the authors' half, for 0.05 dB.
    let step = (seg * 3 / 4).max(1);
    // Triangular weights, peaking mid-piece.
    let weight: Vec<f32> = (0..seg).map(|i| (i + 1).min(seg - i) as f32).collect();
    let mut out: [[Vec<f32>; 2]; 4] = std::array::from_fn(|_| [vec![0.0; len], vec![0.0; len]]);
    let mut total = vec![0.0f32; len];
    let pieces = (0..len).step_by(step).count();
    let mut fixed = 0;
    for (n, at) in (0..len).step_by(step).enumerate() {
        let to = (at + seg).min(len);
        // Too short for the transform's mirrored ends: covered by the piece before.
        let last = to == len || (at + step < len && (at + step + seg).min(len) - (at + step) <= NFFT);
        if to - at <= NFFT && at > 0 {
            break;
        }
        let y = net.forward([&mix[0][at..to], &mix[1][at..to]]);
        for (s, stem) in y.iter().enumerate() {
            for (ch, v) in stem.iter().enumerate() {
                for (i, x) in v.iter().enumerate() {
                    out[s][ch][at + i] += x * weight[i];
                }
            }
        }
        for i in 0..to - at {
            total[at + i] += weight[i];
        }
        // No later piece reaches before the next one's start.
        let upto = if last { len } else { (at + step).min(len) };
        for stem in &mut out {
            for ch in stem {
                ch[fixed..upto].iter_mut().zip(&total[fixed..upto]).for_each(|(v, w)| *v /= w.max(f32::MIN_POSITIVE));
            }
        }
        done(fixed, std::array::from_fn(|s| [&out[s][0][fixed..upto], &out[s][1][fixed..upto]]));
        fixed = upto;
        if !going(n + 1, pieces) {
            return None;
        }
        if last {
            break;
        }
    }
    Some(out)
}
