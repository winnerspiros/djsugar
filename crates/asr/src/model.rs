//! Qwen3-ASR's two halves. The audio encoder turns each second of log-mel into 13 vectors (three stride-2
//! convolutions, then a transformer that looks 8 seconds at a time); the text decoder is a Qwen3 language model
//! that reads those vectors in place of placeholder tokens and writes the words, its big products int8.

use crate::linear::{Kernel, Linear, Scratch};
use crate::weights::{Source, Table};
use rayon::prelude::*;

/// Sizes, from the checkpoint's `config.json` (`thinker_config`).
#[derive(Clone, Debug)]
pub struct Config {
    pub mels: usize,
    pub enc_dim: usize,
    pub enc_layers: usize,
    pub enc_heads: usize,
    pub conv_dim: usize,
    pub out_dim: usize,
    /// Mel frames per convolution chunk (`2 * n_window`).
    pub chunk: usize,
    /// Encoder attention span in mel frames (`n_window_infer`).
    pub span: usize,
    pub hidden: usize,
    pub layers: usize,
    pub heads: usize,
    pub kv_heads: usize,
    pub head_dim: usize,
    pub ffn: usize,
    pub vocab: usize,
    pub rope_theta: f64,
    pub eps: f32,
    pub audio_token: u32,
    pub audio_start: u32,
    pub audio_end: u32,
    /// The forced aligner's timestamp classes; zero for the recognizer.
    pub classes: usize,
}

impl Config {
    pub fn parse(json: &[u8]) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        let t = &v["thinker_config"];
        let (a, x) = (&t["audio_config"], &t["text_config"]);
        let n = |v: &serde_json::Value, k: &str| v[k].as_u64().map(|n| n as usize).ok_or(format!("config lacks {k}"));
        let id = |k: &str, d: u32| t[k].as_u64().map_or(d, |n| n as u32);
        Ok(Config {
            mels: n(a, "num_mel_bins")?,
            enc_dim: n(a, "d_model")?,
            enc_layers: n(a, "encoder_layers")?,
            enc_heads: n(a, "encoder_attention_heads")?,
            conv_dim: n(a, "downsample_hidden_size")?,
            out_dim: n(a, "output_dim")?,
            chunk: 2 * n(a, "n_window")?,
            span: n(a, "n_window_infer")?,
            hidden: n(x, "hidden_size")?,
            layers: n(x, "num_hidden_layers")?,
            heads: n(x, "num_attention_heads")?,
            kv_heads: n(x, "num_key_value_heads")?,
            head_dim: n(x, "head_dim")?,
            ffn: n(x, "intermediate_size")?,
            vocab: n(x, "vocab_size")?,
            rope_theta: x["rope_theta"].as_f64().unwrap_or(1e6),
            eps: x["rms_norm_eps"].as_f64().unwrap_or(1e-6) as f32,
            audio_token: id("audio_token_id", 151_676),
            audio_start: id("audio_start_token_id", 151_669),
            audio_end: id("audio_end_token_id", 151_670),
            classes: t["classify_num"].as_u64().unwrap_or(0) as usize,
        })
    }

    /// Encoder vectors for `frames` of log-mel: 13 per full 100-frame chunk.
    pub fn tokens(&self, frames: usize) -> usize {
        let down = |n: usize| (n.saturating_sub(1)) / 2 + 1;
        let tail = frames % self.chunk;
        let tail = if tail == 0 { 0 } else { down(down(down(tail))) };
        frames / self.chunk * down(down(down(self.chunk))) + tail
    }
}

// --- elementwise pieces -------------------------------------------------

/// e^x in f32 to within 2 ulp, in plain arithmetic the compiler can
/// vectorize (the C library's `expf` is a call per value). 0 below -87.3.
#[inline]
pub(crate) fn exp(x: f32) -> f32 {
    const LOG2E: f32 = std::f32::consts::LOG2_E;
    // ln 2 split so n * LN2_HI is exact.
    const LN2_HI: f32 = 0.693_359_4;
    const LN2_LO: f32 = -2.121_944_4e-4;
    let x = x.clamp(-87.3, 88.7);
    let n = (x * LOG2E).round();
    let r = x - n * LN2_HI - n * LN2_LO;
    // e^r on [-ln2/2, ln2/2] (Cephes expf).
    let p = 1.987_569_1e-4_f32;
    let p = p * r + 1.398_199_9e-3;
    let p = p * r + 8.333_452e-3;
    let p = p * r + 4.166_579_6e-2;
    let p = p * r + 1.666_666_5e-1;
    let p = p * r + 5e-1;
    let e = p * r * r + r + 1.0;
    // 2^n, built from its bits; n >= -126 here, a normal number.
    e * f32::from_bits(((n as i32 + 127) as u32) << 23)
}

/// erf to 1.5e-7 (Abramowitz and Stegun 7.1.26), in f32.
fn erf(x: f32) -> f32 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let y = 1.0
        - t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))))
            * exp(-z * z);
    y.copysign(x)
}

fn gelu(v: &mut [f32]) {
    for x in v {
        *x = 0.5 * *x * (1.0 + erf(*x * std::f32::consts::FRAC_1_SQRT_2));
    }
}

#[derive(Debug)]
struct Norm {
    w: Vec<f32>,
    b: Option<Vec<f32>>,
    eps: f32,
}

impl Norm {
    fn layer(src: &mut Source, name: &str) -> Result<Self, String> {
        Ok(Norm { w: src.vector(&format!("{name}.weight"))?, b: Some(src.vector(&format!("{name}.bias"))?), eps: 1e-5 })
    }

    fn rms(src: &mut Source, name: &str, eps: f32) -> Result<Self, String> {
        Ok(Norm { w: src.vector(&format!("{name}.weight"))?, b: None, eps })
    }

    /// LayerNorm with a bias, RMSNorm without; over each `w.len()` run.
    fn apply(&self, x: &[f32], y: &mut Vec<f32>) {
        y.clear();
        y.resize(x.len(), 0.0);
        let n = self.w.len();
        for (row, out) in x.chunks_exact(n).zip(y.chunks_exact_mut(n)) {
            self.row(row, out);
        }
    }

    fn row(&self, row: &[f32], out: &mut [f32]) {
        let n = row.len() as f32;
        match &self.b {
            Some(b) => {
                let mean = row.iter().sum::<f32>() / n;
                let var = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n;
                let inv = 1.0 / (var + self.eps).sqrt();
                for (((o, &v), &w), &b) in out.iter_mut().zip(row).zip(&self.w).zip(b) {
                    *o = (v - mean) * inv * w + b;
                }
            }
            None => {
                let ms = row.iter().map(|v| v * v).sum::<f32>() / n;
                let inv = 1.0 / (ms + self.eps).sqrt();
                for ((o, &v), &w) in out.iter_mut().zip(row).zip(&self.w) {
                    *o = v * inv * w;
                }
            }
        }
    }
}

/// Scaled dot-product attention. `q` is `[rows][heads * d]`, `k` and `v`
/// `[keys][kv_heads * d]`; row `r` sees keys `0..visible(r)`. Heads share
/// key/value heads in groups (GQA).
#[allow(clippy::too_many_arguments)]
fn attention(
    q: &[f32],
    k: &[f32],
    v: &[f32],
    heads: usize,
    kv_heads: usize,
    d: usize,
    visible: &(dyn Fn(usize) -> usize + Sync),
    out: &mut Vec<f32>,
) {
    let rows = q.len() / (heads * d);
    let kw = kv_heads * d;
    let group = heads / kv_heads;
    let scale = 1.0 / (d as f32).sqrt();
    out.clear();
    out.resize(rows * heads * d, 0.0);
    if rows >= BLOCK / 4 {
        return blocked(q, k, v, heads, kv_heads, d, visible, out);
    }
    // One task per row and key/value head: its keys and values are read
    // once for every query head that shares them.
    out.par_chunks_mut(group * d).enumerate().for_each_init(Vec::new, |scores: &mut Vec<f32>, (i, o)| {
        let (r, kh) = (i / kv_heads, i % kv_heads);
        let qs = &q[i * group * d..][..group * d];
        let n = visible(r);
        scores.clear();
        scores.resize(group * n, 0.0);
        for j in 0..n {
            let kv = &k[j * kw + kh * d..][..d];
            for g in 0..group {
                scores[g * n + j] = dot(&qs[g * d..][..d], kv) * scale;
            }
        }
        for g in 0..group {
            softmax(&mut scores[g * n..][..n]);
        }
        for j in 0..n {
            let vv = &v[j * kw + kh * d..][..d];
            for g in 0..group {
                let p = scores[g * n + j];
                for (a, &b) in o[g * d..][..d].iter_mut().zip(vv) {
                    *a += p * b;
                }
            }
        }
    });
}

/// Softmax in place, in passes the compiler vectorizes.
fn softmax(row: &mut [f32]) {
    let mut top = [f32::NEG_INFINITY; 8];
    let (chunks, rest) = row.as_chunks::<8>();
    for c in chunks {
        for i in 0..8 {
            top[i] = top[i].max(c[i]);
        }
    }
    let top = rest.iter().chain(&top).copied().fold(f32::NEG_INFINITY, f32::max);
    for s in row.iter_mut() {
        *s = exp(*s - top);
    }
    let mut sum = [0f32; 8];
    let (chunks, rest) = row.as_chunks::<8>();
    for c in chunks {
        for i in 0..8 {
            sum[i] += c[i];
        }
    }
    let inv = 1.0 / (sum.iter().sum::<f32>() + rest.iter().sum::<f32>());
    for s in row.iter_mut() {
        *s *= inv;
    }
}

/// Query rows per block in [`blocked`].
const BLOCK: usize = 64;

/// [`attention`] for many rows, as matrix products: per head and block of
/// rows, the scores `Q Kᵀ` over the keys the block sees, the softmax, then
/// `P V`. A sweep over every key per query would be one dependent sum each.
#[allow(clippy::too_many_arguments)]
fn blocked(
    q: &[f32],
    k: &[f32],
    v: &[f32],
    heads: usize,
    kv_heads: usize,
    d: usize,
    visible: &(dyn Fn(usize) -> usize + Sync),
    out: &mut [f32],
) {
    use rten_gemm::{GemmExecutor, GemmInputA, GemmInputB, GemmOptions};
    use rten_tensor::NdTensorView;
    thread_local! {
        // Not Send, so one per worker thread.
        static GEMM: GemmExecutor<f32, f32, f32> = GemmExecutor::default();
    }
    let rows = q.len() / (heads * d);
    let qw = heads * d;
    let kw = kv_heads * d;
    let group = heads / kv_heads;
    let scale = 1.0 / (d as f32).sqrt();
    let blocks = rows.div_ceil(BLOCK);
    let jobs: Vec<(usize, usize)> = (0..heads).flat_map(|h| (0..blocks).map(move |b| (h, b))).collect();
    let done: Vec<(usize, usize, Vec<f32>)> = jobs
        .into_par_iter()
        .map(|(h, b)| {
            GEMM.with(|gemm| {
                let kh = h / group;
                let (r0, r1) = (b * BLOCK, ((b + 1) * BLOCK).min(rows));
                let m = r1 - r0;
                let n = (r0..r1).map(visible).max().unwrap_or(0);
                let mut o = vec![0f32; m * d];
                if n == 0 {
                    return (h, r0, o);
                }
                let qv = NdTensorView::from_data_with_strides([m, d], &q[r0 * qw + h * d..], [qw, 1]).expect("q view");
                let kt = NdTensorView::from_data_with_strides([d, n], &k[kh * d..], [1, kw]).expect("k view");
                let mut p = vec![0f32; m * n];
                gemm.gemm(
                    &mut p,
                    GemmInputA::Unpacked(qv),
                    GemmInputB::Unpacked(kt),
                    GemmOptions { alpha: scale, ..Default::default() },
                )
                .expect("scores");
                for (i, row) in p.chunks_exact_mut(n).enumerate() {
                    let seen = visible(r0 + i).min(n);
                    softmax(&mut row[..seen]);
                    row[seen..].fill(0.0);
                }
                let pv = NdTensorView::from_data([m, n], &p[..]);
                let vv = NdTensorView::from_data_with_strides([n, d], &v[kh * d..], [kw, 1]).expect("v view");
                gemm.gemm(&mut o, GemmInputA::Unpacked(pv), GemmInputB::Unpacked(vv), GemmOptions::default())
                    .expect("values");
                (h, r0, o)
            })
        })
        .collect();
    for (h, r0, o) in done {
        for (i, row) in o.chunks_exact(d).enumerate() {
            out[(r0 + i) * qw + h * d..][..d].copy_from_slice(row);
        }
    }
}

/// A dot product in eight running sums, so it vectorizes.
#[inline]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let ((ca, ra), (cb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let tail: f32 = ra.iter().zip(rb).map(|(x, y)| x * y).sum();
    for (x, y) in ca.iter().zip(cb) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + tail
}

fn add(x: &mut [f32], y: &[f32]) {
    for (a, b) in x.iter_mut().zip(y) {
        *a += b;
    }
}

// --- the encoder ----------------------------------------------------------

#[derive(Debug)]
struct EncoderLayer {
    ln1: Norm,
    qkv: Linear,
    out: Linear,
    ln2: Norm,
    fc1: Linear,
    fc2: Linear,
}

#[derive(Debug)]
pub struct Encoder {
    convs: [Linear; 3],
    conv_out: Linear,
    layers: Vec<EncoderLayer>,
    ln_post: Norm,
    proj1: Linear,
    proj2: Linear,
    pub(crate) cfg: Config,
}

/// 3x3, stride 2, padding 1, over `[h][w][c]` (channels last), then GELU.
fn conv(k: &Kernel, l: &Linear, x: &[f32], h: usize, w: usize, c: usize, s: &mut Scratch) -> (Vec<f32>, usize, usize) {
    let (h2, w2) = ((h - 1) / 2 + 1, (w - 1) / 2 + 1);
    let mut cols = vec![0.0f32; h2 * w2 * c * 9];
    cols.par_chunks_mut(c * 9).enumerate().for_each(|(p, col)| {
        let (oy, ox) = (p / w2, p % w2);
        for ky in 0..3 {
            let Some(iy) = (2 * oy + ky).checked_sub(1).filter(|&y| y < h) else { continue };
            for kx in 0..3 {
                let Some(ix) = (2 * ox + kx).checked_sub(1).filter(|&x| x < w) else { continue };
                let src = &x[(iy * w + ix) * c..][..c];
                for (ci, &v) in src.iter().enumerate() {
                    col[ci * 9 + ky * 3 + kx] = v;
                }
            }
        }
    });
    let mut y = Vec::new();
    l.forward(k, &cols, h2 * w2, &mut y, s);
    gelu(&mut y);
    (y, h2, w2)
}

impl Encoder {
    pub fn load(k: &Kernel, src: &mut Source, cfg: &Config) -> Result<Self, String> {
        let p = "thinker.audio_tower";
        let mut lin = |name: String| src.linear(&name).map(|l| l.on_gpu(k));
        let convs = [lin(format!("{p}.conv2d1"))?, lin(format!("{p}.conv2d2"))?, lin(format!("{p}.conv2d3"))?];
        let conv_out = lin(format!("{p}.conv_out"))?;
        let layers = (0..cfg.enc_layers)
            .map(|i| {
                let l = format!("{p}.layers.{i}");
                Ok(EncoderLayer {
                    ln1: Norm::layer(src, &format!("{l}.self_attn_layer_norm"))?,
                    qkv: Linear::stack(vec![
                        src.linear(&format!("{l}.self_attn.q_proj"))?,
                        src.linear(&format!("{l}.self_attn.k_proj"))?,
                        src.linear(&format!("{l}.self_attn.v_proj"))?,
                    ])
                    .on_gpu(k),
                    out: src.linear(&format!("{l}.self_attn.out_proj"))?.on_gpu(k),
                    ln2: Norm::layer(src, &format!("{l}.final_layer_norm"))?,
                    fc1: src.linear(&format!("{l}.fc1"))?.on_gpu(k),
                    fc2: src.linear(&format!("{l}.fc2"))?.on_gpu(k),
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Encoder {
            convs,
            conv_out,
            layers,
            ln_post: Norm::layer(src, &format!("{p}.ln_post"))?,
            proj1: src.linear(&format!("{p}.proj1"))?.on_gpu(k),
            proj2: src.linear(&format!("{p}.proj2"))?.on_gpu(k),
            cfg: cfg.clone(),
        })
    }

    pub fn bytes(&self) -> usize {
        let l: usize = self.layers.iter().map(|l| l.qkv.bytes() + l.out.bytes() + l.fc1.bytes() + l.fc2.bytes()).sum();
        l + self.convs.iter().map(Linear::bytes).sum::<usize>()
            + self.conv_out.bytes()
            + self.proj1.bytes()
            + self.proj2.bytes()
    }

    /// The convolutions and positions: log-mel `[mels][frames]` to
    /// `[tokens][enc_dim]`, and the longest chunk's token count.
    pub fn front(&self, k: &Kernel, mel: &[f32], frames: usize) -> (Vec<f32>, usize) {
        let c = &self.cfg;
        let d = c.enc_dim;
        let mut s = Scratch::default();
        let mut x: Vec<f32> = Vec::with_capacity(c.tokens(frames) * d);
        let mut longest = 0;
        let mut start = 0;
        // A short last chunk is padded with silence (zeros) to the others'
        // length, as the reference batches them, and its extra vectors
        // dropped: the real ones see the padding through the convolutions.
        let width = c.chunk.min(frames);
        while start < frames {
            let len = c.chunk.min(frames - start);
            // [freq][time][1]
            let mut img = vec![0.0f32; c.mels * width];
            for f in 0..c.mels {
                img[f * width..][..len].copy_from_slice(&mel[f * frames + start..][..len]);
            }
            let (mut y, mut h, mut w) = (img, c.mels, width);
            let mut ch = 1;
            for l in &self.convs {
                (y, h, w) = conv(k, l, &y, h, w, ch, &mut s);
                ch = c.conv_dim;
            }
            // Per time step, channels then frequency: index c * h + f.
            let mut flat = vec![0.0f32; w * ch * h];
            for f in 0..h {
                for t in 0..w {
                    let src = &y[(f * w + t) * ch..][..ch];
                    for (ci, &v) in src.iter().enumerate() {
                        flat[t * ch * h + ci * h + f] = v;
                    }
                }
            }
            let w = if len == width { w } else { c.tokens(len) };
            flat.truncate(w * ch * h);
            let mut e = Vec::new();
            self.conv_out.forward(k, &flat, w, &mut e, &mut s);
            for (t, row) in e.chunks_exact_mut(d).enumerate() {
                position(t, row);
            }
            x.extend_from_slice(&e);
            longest = longest.max(w);
            start += len;
        }
        (x, longest)
    }

    /// Log-mel `[mels][frames]` to `[tokens][out_dim]`.
    pub fn forward(&self, k: &Kernel, mel: &[f32], frames: usize) -> Vec<f32> {
        let c = &self.cfg;
        let d = c.enc_dim;
        let mut s = Scratch::default();
        let (mut x, longest) = self.front(k, mel, frames);
        let tokens = x.len() / d;
        let window = longest * (c.span / c.chunk);
        let heads = c.enc_heads;
        let hd = d / heads;
        let (mut h, mut qkv, mut att, mut y, mut ff) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for l in &self.layers {
            l.ln1.apply(&x, &mut h);
            l.qkv.forward(k, &h, tokens, &mut qkv, &mut s);
            let (mut q, mut kk, mut v) = (vec![0.0; tokens * d], vec![0.0; tokens * d], vec![0.0; tokens * d]);
            for (t, row) in qkv.chunks_exact(3 * d).enumerate() {
                q[t * d..][..d].copy_from_slice(&row[..d]);
                kk[t * d..][..d].copy_from_slice(&row[d..2 * d]);
                v[t * d..][..d].copy_from_slice(&row[2 * d..]);
            }
            let mut joined = vec![0.0; tokens * d];
            for w0 in (0..tokens).step_by(window.max(1)) {
                let w1 = (w0 + window).min(tokens);
                let n = w1 - w0;
                attention(
                    &q[w0 * d..w1 * d],
                    &kk[w0 * d..w1 * d],
                    &v[w0 * d..w1 * d],
                    heads,
                    heads,
                    hd,
                    &|_| n,
                    &mut att,
                );
                joined[w0 * d..w1 * d].copy_from_slice(&att);
            }
            l.out.forward(k, &joined, tokens, &mut y, &mut s);
            add(&mut x, &y);
            l.ln2.apply(&x, &mut h);
            l.fc1.forward(k, &h, tokens, &mut ff, &mut s);
            gelu(&mut ff);
            l.fc2.forward(k, &ff, tokens, &mut y, &mut s);
            add(&mut x, &y);
        }
        self.ln_post.apply(&x, &mut h);
        self.proj1.forward(k, &h, tokens, &mut y, &mut s);
        gelu(&mut y);
        let mut out = Vec::new();
        self.proj2.forward(k, &y, tokens, &mut out, &mut s);
        out
    }
}

/// Whisper's sinusoids: sines over the first half, cosines over the second.
fn position(t: usize, row: &mut [f32]) {
    let half = row.len() / 2;
    let step = (10_000f64).ln() / (half - 1) as f64;
    for i in 0..half {
        let a = t as f64 * (-step * i as f64).exp();
        row[i] += a.sin() as f32;
        row[half + i] += a.cos() as f32;
    }
}

// --- the decoder ----------------------------------------------------------

#[derive(Debug)]
struct DecoderLayer {
    ln1: Norm,
    qkv: Linear,
    q_norm: Norm,
    k_norm: Norm,
    o: Linear,
    ln2: Norm,
    gate_up: Linear,
    down: Linear,
}

/// What earlier positions left for later ones to attend to.
#[derive(Debug, Default)]
pub struct Cache {
    k: Vec<Vec<f32>>,
    v: Vec<Vec<f32>>,
    pub len: usize,
    /// For a single pass: each layer's keys and values are let go as soon
    /// as it is done with them, and nothing is left for later calls.
    once: bool,
}

#[derive(Debug)]
pub struct Decoder {
    embed: Table,
    head: Option<Linear>,
    layers: Vec<DecoderLayer>,
    norm: Norm,
    inv_freq: Vec<f64>,
    pub cfg: Config,
}

impl Decoder {
    /// Without `layers`, only the embedding table, the head and the last norm: where an NPU runs the layers.
    pub fn load(k: &Kernel, src: &mut Source, cfg: &Config, layers: bool) -> Result<Self, String> {
        let p = "thinker.model";
        // The head is tiled for products. The embedding table, which a tied head shares, is read a row at a time
        // from a packed file; from a checkpoint, a tied one is kept in rows as well as tiled (and packed once).
        let embed_name = format!("{p}.embed_tokens");
        let head_name = "thinker.lm_head";
        let separate = cfg.classes > 0
            || src.has(head_name)
            || (src.has(&format!("{head_name}.weight")) && !src.same(head_name, &embed_name)?);
        let (embed, head) = match (separate, src.is_packed()) {
            (true, _) => (
                src.table(&embed_name)?,
                Some(src.linear(head_name)?.pipe(|l| if cfg.classes > 0 { l.on_gpu(k) } else { l.ready(k, false) })),
            ),
            (false, true) => (src.table(&embed_name)?, Some(src.linear(&embed_name)?.ready(k, false))),
            (false, false) => (Table::Memory(src.linear(&embed_name)?.ready(k, true)), None),
        };
        // The aligner reads everything in one pass, many rows a product: its layers suit the GPU. The recognizer
        // writes a word at a time, one row a product, which the CPU's kernels do with no round trip.
        let ready = |l: Linear| if cfg.classes > 0 { l.on_gpu(k) } else { l.ready(k, false) };
        let layers = (0..if layers { cfg.layers } else { 0 })
            .map(|i| {
                let l = format!("{p}.layers.{i}");
                Ok(DecoderLayer {
                    ln1: Norm::rms(src, &format!("{l}.input_layernorm"), cfg.eps)?,
                    qkv: Linear::stack(vec![
                        src.linear(&format!("{l}.self_attn.q_proj"))?,
                        src.linear(&format!("{l}.self_attn.k_proj"))?,
                        src.linear(&format!("{l}.self_attn.v_proj"))?,
                    ])
                    .pipe(ready),
                    q_norm: Norm::rms(src, &format!("{l}.self_attn.q_norm"), cfg.eps)?,
                    k_norm: Norm::rms(src, &format!("{l}.self_attn.k_norm"), cfg.eps)?,
                    o: src.linear(&format!("{l}.self_attn.o_proj"))?.pipe(ready),
                    ln2: Norm::rms(src, &format!("{l}.post_attention_layernorm"), cfg.eps)?,
                    gate_up: Linear::stack(vec![
                        src.linear(&format!("{l}.mlp.gate_proj"))?,
                        src.linear(&format!("{l}.mlp.up_proj"))?,
                    ])
                    .pipe(ready),
                    down: src.linear(&format!("{l}.mlp.down_proj"))?.pipe(ready),
                })
            })
            .collect::<Result<_, String>>()?;
        let hd = cfg.head_dim;
        let inv_freq = (0..hd / 2).map(|i| cfg.rope_theta.powf(-((2 * i) as f64) / hd as f64)).collect();
        Ok(Decoder {
            embed,
            head,
            layers,
            norm: Norm::rms(src, &format!("{p}.norm"), cfg.eps)?,
            inv_freq,
            cfg: cfg.clone(),
        })
    }

    pub fn bytes(&self) -> usize {
        let l: usize =
            self.layers.iter().map(|l| l.qkv.bytes() + l.o.bytes() + l.gate_up.bytes() + l.down.bytes()).sum();
        l + self.embed.bytes() + self.head.as_ref().map_or(0, Linear::bytes)
    }

    pub fn cache(&self) -> Cache {
        Cache { k: vec![Vec::new(); self.cfg.layers], v: vec![Vec::new(); self.cfg.layers], len: 0, once: false }
    }

    /// A [`Cache`] for one call to [`Decoder::forward`] and no more.
    pub fn single_pass(&self) -> Cache {
        Cache { once: true, ..self.cache() }
    }

    /// Token embeddings, `[ids][hidden]`.
    pub fn embed(&self, ids: &[u32], into: &mut Vec<f32>) {
        let h = self.cfg.hidden;
        let at = into.len();
        into.resize(at + ids.len() * h, 0.0);
        for (&id, row) in ids.iter().zip(into[at..].chunks_exact_mut(h)) {
            self.embed.row(id as usize, row);
        }
    }

    fn rope(&self, x: &mut [f32], heads: usize, pos: usize) {
        let hd = self.cfg.head_dim;
        let half = hd / 2;
        let rows = x.len() / (heads * hd);
        for r in 0..rows {
            let p = (pos + r) as f64;
            let cs: Vec<(f32, f32)> =
                self.inv_freq.iter().map(|f| ((p * f).cos() as f32, (p * f).sin() as f32)).collect();
            for v in x[r * heads * hd..][..heads * hd].chunks_exact_mut(hd) {
                for (i, &(c, s)) in cs.iter().enumerate() {
                    let (a, b) = (v[i], v[i + half]);
                    v[i] = a * c - b * s;
                    v[i + half] = b * c + a * s;
                }
            }
        }
    }

    /// Run `x` (`[rows][hidden]`, after what `cache` holds) through the layers, and return the final hidden states
    /// (normed) of the rows in `keep` (ascending). The last layer works only on those rows: the others are needed
    /// there only for the keys and values they leave in the cache.
    pub fn forward(&self, k: &Kernel, mut x: Vec<f32>, cache: &mut Cache, keep: &[usize]) -> Vec<f32> {
        let c = &self.cfg;
        let (h, hd) = (c.hidden, c.head_dim);
        let mut rows = x.len() / h;
        let total = rows;
        let (qw, kw) = (c.heads * hd, c.kv_heads * hd);
        let past = cache.len;
        let mut s = Scratch::default();
        let (mut n, mut qkv, mut att, mut y, mut gu, mut act) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (li, l) in self.layers.iter().enumerate() {
            l.ln1.apply(&x, &mut n);
            l.qkv.forward(k, &n, rows, &mut qkv, &mut s);
            let mut q = Vec::with_capacity(rows * qw);
            let mut kn = Vec::with_capacity(rows * kw);
            let ck = &mut cache.k[li];
            let cv = &mut cache.v[li];
            for row in qkv.chunks_exact(qw + 2 * kw) {
                q.extend_from_slice(&row[..qw]);
                kn.extend_from_slice(&row[qw..qw + kw]);
                cv.extend_from_slice(&row[qw + kw..]);
            }
            let mut tmp = vec![0.0; hd];
            for v in q.chunks_exact_mut(hd) {
                l.q_norm.row(v, &mut tmp);
                v.copy_from_slice(&tmp);
            }
            for v in kn.chunks_exact_mut(hd) {
                l.k_norm.row(v, &mut tmp);
                v.copy_from_slice(&tmp);
            }
            self.rope(&mut q, c.heads, past);
            self.rope(&mut kn, c.kv_heads, past);
            ck.extend_from_slice(&kn);
            let last = li + 1 == self.layers.len();
            if last && keep.len() < rows {
                q = keep.iter().flat_map(|&r| q[r * qw..][..qw].iter().copied()).collect();
                x = keep.iter().flat_map(|&r| x[r * h..][..h].iter().copied()).collect();
                rows = keep.len();
                attention(&q, ck, cv, c.heads, c.kv_heads, hd, &|r| past + keep[r] + 1, &mut att);
            } else {
                attention(&q, ck, cv, c.heads, c.kv_heads, hd, &|r| past + r + 1, &mut att);
            }
            if cache.once {
                drop((std::mem::take(ck), std::mem::take(cv)));
            }
            l.o.forward(k, &att, rows, &mut y, &mut s);
            add(&mut x, &y);
            l.ln2.apply(&x, &mut n);
            l.gate_up.forward(k, &n, rows, &mut gu, &mut s);
            act.clear();
            for row in gu.chunks_exact(2 * c.ffn) {
                let (g, u) = row.split_at(c.ffn);
                act.extend(g.iter().zip(u).map(|(&g, &u)| g / (1.0 + exp(-g)) * u));
            }
            l.down.forward(k, &act, rows, &mut y, &mut s);
            add(&mut x, &y);
        }
        cache.len += total;
        if rows == total && keep.len() < total {
            x = keep.iter().flat_map(|&r| x[r * h..][..h].iter().copied()).collect();
        }
        let mut out = Vec::new();
        self.norm.apply(&x, &mut out);
        out
    }

    /// Scores over the vocabulary (or the aligner's classes) for `[rows][hidden]`.
    pub fn logits(&self, k: &Kernel, hidden: &[f32]) -> Vec<f32> {
        let rows = hidden.len() / self.cfg.hidden;
        let mut y = Vec::new();
        let head = match (&self.head, &self.embed) {
            (Some(h), _) | (None, Table::Memory(h)) => h,
            (None, Table::File { .. }) => unreachable!("a tied head is kept in memory"),
        };
        head.forward(k, hidden, rows, &mut y, &mut Scratch::default());
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_attention_matches_the_sweep() {
        let (heads, kv, d, rows, past) = (4, 2, 16, 150, 30);
        let keys = past + rows;
        let f = |n: usize, m: usize| (0..n).map(|i| ((i * m) % 97) as f32 / 48.0 - 1.0).collect::<Vec<f32>>();
        let (q, k, v) = (f(rows * heads * d, 31), f(keys * kv * d, 17), f(keys * kv * d, 13));
        let visible = |r: usize| past + r + 1;
        let mut want = Vec::new();
        // One row at a time takes the sweep.
        for r in 0..rows {
            let mut o = Vec::new();
            attention(&q[r * heads * d..][..heads * d], &k, &v, heads, kv, d, &|_| visible(r), &mut o);
            want.extend(o);
        }
        let mut got = Vec::new();
        attention(&q, &k, &v, heads, kv, d, &visible, &mut got);
        let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(worst < 1e-4, "{worst}");
    }

    #[test]
    fn exp_is_accurate() {
        let mut worst = 0f64;
        for i in -87_000..88_000 {
            let x = i as f32 / 1000.0;
            let (got, want) = (f64::from(exp(x)), f64::from(x).exp());
            worst = worst.max((got - want).abs() / want);
        }
        assert!(worst < 3e-7, "{worst}");
        assert_eq!(exp(-1000.0), exp(-87.3));
        assert!(exp(-87.3) < 1e-37);
    }

    #[test]
    fn erf_is_accurate() {
        for (x, want) in [(0.0, 0.0), (0.5, 0.520_499_9), (1.0, 0.842_700_8), (-2.0, -0.995_322_3), (3.5, 0.999_999_3)]
        {
            assert!((erf(x) - want).abs() < 1e-6, "erf({x})");
        }
    }

    #[test]
    fn counts_encoder_tokens_as_the_reference() {
        let c = Config::parse(include_bytes!("../tests/config-0.6b.json")).unwrap();
        // 240820 samples -> 1505 frames -> 196 tokens (checked against qwen_asr).
        assert_eq!(c.tokens(1505), 196);
        assert_eq!(c.tokens(100), 13);
        assert_eq!(c.tokens(3000), 390);
    }
}
