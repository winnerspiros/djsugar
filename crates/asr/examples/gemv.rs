//! Kernel timings at the 1.7B's shapes: int8 packed vs 4-bit blocks.
use rten_gemm::{
    BlockQuantizedGemm, BlockQuantizedMatrix, ComputeMode, GemmExecutor, GemmInputA, GemmInputB, GemmOptions,
};
use rten_tensor::{Contiguous, NdTensorView};
use std::mem::MaybeUninit;
use std::time::Instant;

fn main() {
    let ex: GemmExecutor<u8, i8, i32> = GemmExecutor::new();
    let fx: GemmExecutor<f32, f32, f32> = GemmExecutor::default();
    let bq = BlockQuantizedGemm::new().with_compute(ComputeMode::Int8);
    println!("int8-compute 4-bit optimized here: {}", BlockQuantizedGemm::is_compute_optimized(ComputeMode::Int8));
    for (out, inp, rows) in [
        (4096usize + 2048, 2048usize, 1usize),
        (12288, 2048, 1),
        (2048, 6144, 1),
        (151_936, 2048, 1),
        (12288, 2048, 256),
    ] {
        let q: Vec<i8> = (0..out * inp).map(|i| (i % 251) as i8).collect();
        let a: Vec<u8> = (0..inp * rows).map(|i| (i % 253) as u8).collect();
        let af: Vec<f32> = (0..inp * rows).map(|i| (i % 253) as f32 / 100.0).collect();
        let mut acc = vec![0i32; out * rows];
        let av = NdTensorView::from_data([rows, inp], &a[..]);
        let bt = NdTensorView::from_data_with_strides([inp, out], &q[..], [1, inp]).unwrap();
        let packed = ex.prepack_b(bt);
        let reps = (4_000_000_000 / (out * inp * rows)).clamp(2, 200);
        let t = Instant::now();
        for _ in 0..reps {
            ex.gemm(&mut acc, GemmInputA::Unpacked(av), GemmInputB::Packed(&packed), GemmOptions::default()).unwrap();
        }
        let i8t = t.elapsed().as_secs_f64() / reps as f64;
        let block = 32;
        let q4: Vec<u8> = (0..out * inp / 2).map(|i| (i % 255) as u8).collect();
        let sc: Vec<f32> = vec![0.01; out * inp / block];
        let qv = Contiguous::new(NdTensorView::from_data([out, inp / block, block / 2], &q4[..])).unwrap();
        let sv = Contiguous::new(NdTensorView::from_data([out, inp / block], &sc[..])).unwrap();
        let m = BlockQuantizedMatrix::new(qv, sv, 4).unwrap();
        let mut o = vec![MaybeUninit::<f32>::uninit(); out * rows];
        let lhs = NdTensorView::from_data([1, rows, inp], &af[..]);
        let t = Instant::now();
        for _ in 0..reps {
            bq.batched_gemm_uninit(&mut o, lhs, m).unwrap();
        }
        let q4t = t.elapsed().as_secs_f64() / reps as f64;
        let mut of = vec![0f32; out * rows];
        let afv = NdTensorView::from_data([rows, inp], &af[..]);
        let t = Instant::now();
        for _ in 0..reps.min(5) {
            fx.gemm(&mut of, GemmInputA::Unpacked(afv), GemmInputB::BlockQuantized(m), GemmOptions::default()).unwrap();
        }
        let fq = t.elapsed().as_secs_f64() / reps.min(5) as f64;
        println!(
            "{out}x{inp} rows {rows}: int8 packed {:.2}ms | 4-bit int8-compute {:.2}ms | f32 gemm on 4-bit {:.2}ms",
            i8t * 1e3,
            q4t * 1e3,
            fq * 1e3
        );
    }
}
