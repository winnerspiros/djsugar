//! Weights as 8-bit integers with one scale per output, multiplied by rten-gemm's int8 kernels (NEON, dot
//! product, i8mm, AVX2, AVX-512 VNNI: whichever this CPU has, picked once). The input is quantized per row on
//! the fly; a quarter of the bytes of f32 to stream through memory, which is what bounds decoding speed.

use rayon::prelude::*;
use rten_gemm::{GemmExecutor, GemmInputA, GemmInputB, GemmOptions, PackedBMatrix};
use rten_tensor::NdTensorView;

/// The int8 kernel, chosen once for this CPU.
pub struct Kernel(GemmExecutor<u8, i8, i32>);

impl std::fmt::Debug for Kernel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.kernel_name())
    }
}

impl Default for Kernel {
    fn default() -> Self {
        Kernel(GemmExecutor::new())
    }
}

impl Kernel {
    pub fn name(&self) -> &str {
        self.0.kernel_name()
    }

    /// AVX2's int8 products add pairs into 16 bits, which full 8-bit weights
    /// can overflow; 7-bit weights keep every sum in range.
    pub fn weight_limit(&self) -> f32 {
        if self.0.may_saturate() { 63.0 } else { 127.0 }
    }
}

/// `y = x Wᵀ + b`, `W` stored `[out][inp]`; zero points taken out by hand (`Σ(a - z)w = Σaw - zΣw`), as rten-gemm
/// 0.24's own handling gives wrong sums from the fifth row on. Once [`Linear::ready`], the weights are in the
/// kernel's tiled layout, which one input row streams through at memory speed (the plain layout is ten times slower).
pub struct Linear {
    pub out: usize,
    pub inp: usize,
    /// Plain rows: kept for packing, stacking and embedding lookups.
    q: Vec<i8>,
    packed: Option<PackedBMatrix<i8>>,
    /// On the GPU in place of `packed`, for layers that always see many rows.
    gpu: Option<Box<crate::gpu::Weights>>,
    sums: Vec<i32>,
    scale: Vec<f32>,
    bias: Option<Vec<f32>>,
}

impl Linear {
    /// Quantize `w` (`[out][inp]`, row-major, as checkpoints store it) to
    /// full 8 bits, whatever the kernel: [`Linear::ready`] narrows them
    /// where it must, so one packed file serves every machine.
    pub fn new(w: &[f32], out: usize, inp: usize, bias: Option<Vec<f32>>) -> Self {
        Self::quantized(w, out, inp, bias, 8)
    }

    /// As [`Linear::new`], on a grid of `bits` (see [`crate::quant`]).
    pub fn quantized(w: &[f32], out: usize, inp: usize, bias: Option<Vec<f32>>, bits: u8) -> Self {
        assert_eq!(w.len(), out * inp);
        let mut q = vec![0i8; out * inp];
        let mut scale = vec![0f32; out];
        q.par_chunks_mut(inp)
            .zip(w.par_chunks(inp))
            .zip(scale.par_iter_mut())
            .for_each(|((qrow, row), s)| *s = crate::quant::row(row, bits, qrow));
        Self::from_parts(out, inp, q, scale, bias)
    }

    pub fn from_parts(out: usize, inp: usize, q: Vec<i8>, scale: Vec<f32>, bias: Option<Vec<f32>>) -> Self {
        assert_eq!(q.len(), out * inp);
        assert_eq!(scale.len(), out);
        let sums = q.chunks_exact(inp).map(|r| r.iter().map(|&v| i32::from(v)).sum()).collect();
        Linear { out, inp, q, packed: None, gpu: None, sums, scale, bias }
    }

    /// `f(self)`, for choosing how a layer is readied in a chain.
    pub fn pipe(self, f: impl FnOnce(Self) -> Self) -> Self {
        f(self)
    }

    /// For a layer whose products all have many rows (an encoder's, a single pass's): its weights go to the GPU
    /// when there is one, else as [`Linear::ready`].
    pub fn on_gpu(self, k: &Kernel) -> Self {
        match crate::gpu::get() {
            Some(g) => {
                let gpu = Some(Box::new(g.weights(&self.q, self.out, self.inp, &self.scale, self.bias.as_deref())));
                Linear { gpu, q: Vec::new(), packed: None, ..self }
            }
            None => self.ready(k, false),
        }
    }

    /// Tile the weights for the kernel. Plain rows are dropped unless
    /// `lookup` asks to keep them (an embedding table read row by row).
    pub fn ready(mut self, k: &Kernel, lookup: bool) -> Self {
        if k.weight_limit() < 127.0 {
            for v in &mut self.q {
                *v = ((f32::from(*v) / 2.0).round() as i8).clamp(-63, 63);
            }
            for s in &mut self.scale {
                *s *= 2.0;
            }
            self.sums = self.q.chunks_exact(self.inp).map(|r| r.iter().map(|&v| i32::from(v)).sum()).collect();
        }
        let b = NdTensorView::from_data_with_strides([self.inp, self.out], &self.q[..], [1, self.inp])
            .expect("weights cover the matrix");
        self.packed = Some(k.0.prepack_b(b));
        if !lookup {
            self.q = Vec::new();
        }
        self
    }

    pub fn parts(&self) -> (&[i8], &[f32], Option<&[f32]>) {
        (&self.q, &self.scale, self.bias.as_deref())
    }

    /// Several layers that read the same input, as one (q, k and v; gate and
    /// up): one pass over the input feeds them all.
    pub fn stack(parts: Vec<Linear>) -> Linear {
        let inp = parts[0].inp;
        let out = parts.iter().map(|p| p.out).sum();
        let mut bias = parts.iter().any(|p| p.bias.is_some()).then(|| Vec::with_capacity(out));
        let (mut q, mut scale, mut sums) =
            (Vec::with_capacity(out * inp), Vec::with_capacity(out), Vec::with_capacity(out));
        for p in parts {
            assert_eq!(p.inp, inp);
            if let Some(b) = &mut bias {
                b.extend(p.bias.unwrap_or_else(|| vec![0.0; p.out]));
            }
            q.extend(p.q);
            sums.extend(p.sums);
            scale.extend(p.scale);
        }
        Linear { out, inp, q, packed: None, gpu: None, sums, scale, bias }
    }

    /// One dequantized row (an embedding lookup).
    pub fn row(&self, r: usize, into: &mut [f32]) {
        let s = self.scale[r];
        for (d, &v) in into.iter_mut().zip(&self.q[r * self.inp..][..self.inp]) {
            *d = f32::from(v) * s;
        }
    }

    pub fn bytes(&self) -> usize {
        let tiled = self.packed.is_some() || self.gpu.is_some();
        (if tiled { self.out * self.inp + self.q.len() } else { self.q.len() })
            + 4 * (self.scale.len() + self.bias.as_ref().map_or(0, Vec::len))
    }

    /// `x` is `[rows][inp]`; `y` becomes `[rows][out]`.
    pub fn forward(&self, k: &Kernel, x: &[f32], rows: usize, y: &mut Vec<f32>, s: &mut Scratch) {
        debug_assert_eq!(x.len(), rows * self.inp);
        y.clear();
        y.resize(rows * self.out, 0.0);
        if rows == 0 {
            return;
        }
        if let Some(w) = &self.gpu {
            let g = crate::gpu::get().expect("weights on the GPU were put there by it");
            g.product(w, x, rows, y).unwrap_or_else(|| crate::gpu::failed());
            return;
        }
        s.quantize(x, rows, self.inp);
        self.product(k, rows, y, s);
        if let Some(b) = &self.bias {
            for yr in y.chunks_exact_mut(self.out) {
                for (d, &v) in yr.iter_mut().zip(b) {
                    *d += v;
                }
            }
        }
    }

    /// `y += x * self`, x as [`Scratch::quantize`] left it.
    fn product(&self, k: &Kernel, rows: usize, y: &mut [f32], s: &mut Scratch) {
        s.acc.clear();
        s.acc.resize(rows * self.out, 0);
        let a = NdTensorView::from_data([rows, self.inp], &s.bytes[..]);
        let b = match &self.packed {
            Some(p) => GemmInputB::Packed(p),
            None => GemmInputB::Unpacked(
                NdTensorView::from_data_with_strides([self.inp, self.out], &self.q[..], [1, self.inp])
                    .expect("weights cover the matrix"),
            ),
        };
        k.0.gemm(&mut s.acc, GemmInputA::Unpacked(a), b, GemmOptions::default()).expect("shapes agree");
        for (((yr, ar), &sa), &z) in
            y.chunks_exact_mut(self.out).zip(s.acc.chunks_exact(self.out)).zip(&s.scale).zip(&s.zero)
        {
            let z = i32::from(z);
            for (((d, &a), &sw), &sum) in yr.iter_mut().zip(ar).zip(&self.scale).zip(&self.sums) {
                *d += (a - z * sum) as f32 * (sa * sw);
            }
        }
    }
}
impl std::fmt::Debug for Linear {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let on = if self.gpu.is_some() {
            ", GPU"
        } else if self.packed.is_some() {
            ", packed"
        } else {
            ""
        };
        write!(f, "Linear({}x{}{on})", self.out, self.inp)
    }
}

/// Buffers kept between products.
#[derive(Debug, Default)]
pub struct Scratch {
    bytes: Vec<u8>,
    zero: Vec<u8>,
    scale: Vec<f32>,
    acc: Vec<i32>,
}

impl Scratch {
    /// Each row to u8 over its own range, zero exactly representable.
    fn quantize(&mut self, x: &[f32], rows: usize, cols: usize) {
        self.bytes.clear();
        self.bytes.resize(rows * cols, 0);
        self.zero.clear();
        self.scale.clear();
        for (row, q) in x.chunks_exact(cols).zip(self.bytes.chunks_exact_mut(cols)) {
            let (lo, hi) = row.iter().fold((0f32, 0f32), |(l, h), &v| (l.min(v), h.max(v)));
            let s = if hi > lo { (hi - lo) / 255.0 } else { 1.0 };
            let z = (-lo / s).round().clamp(0.0, 255.0);
            let inv = 1.0 / s;
            for (d, &v) in q.iter_mut().zip(row) {
                *d = (v * inv + z).round().clamp(0.0, 255.0) as u8;
            }
            self.zero.push(z as u8);
            self.scale.push(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_float_products() {
        check(37, 96, 5);
    }

    #[test]
    fn matches_float_products_at_model_sizes() {
        check(480, 4320, 64);
        check(480, 9, 800);
        check(1024, 2048, 211);
        check(896, 7680, 13);
    }

    fn check(out: usize, inp: usize, rows: usize) {
        let k = Kernel::default();
        let w: Vec<f32> = (0..out * inp).map(|i| ((i * 7919) % 113) as f32 / 56.0 - 1.0).collect();
        let x: Vec<f32> = (0..rows * inp).map(|i| ((i * 104_729) % 97) as f32 / 30.0 - 1.5).collect();
        let bias: Vec<f32> = (0..out).map(|i| i as f32 * 0.01).collect();
        let l = Linear::new(&w, out, inp, Some(bias.clone())).ready(&k, false);
        for rows in [1, rows] {
            let mut y = Vec::new();
            l.forward(&k, &x[..rows * inp], rows, &mut y, &mut Scratch::default());
            for r in 0..rows {
                for o in 0..out {
                    let want: f32 = (0..inp).map(|i| x[r * inp + i] * w[o * inp + i]).sum::<f32>() + bias[o];
                    let got = y[r * out + o];
                    assert!(
                        (got - want).abs() < 0.02 * (1.0 + want.abs()) + 0.01 * (inp as f32).sqrt(),
                        "{r},{o}: {got} vs {want}"
                    );
                }
            }
        }
    }
}
