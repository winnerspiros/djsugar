//! Times Spleeter on one window: `cargo run --profile ci -p djsugar-engine --example stems_speed -- MODEL [THREADS]`.
use djsugar_separation::spleeter::{self, Net as _};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bytes = djsugar_engine::packed::read(a[1].as_ref()).expect("model");
    let net = spleeter::cpu::Net::load(&bytes).expect("net");
    if let Some(n) = a.get(2).and_then(|n| n.parse().ok()) {
        spleeter::cpu::set_threads(n);
    }
    let n = 2 * spleeter::T * spleeter::F;
    let mut x = 1u32;
    let mags: Vec<f32> = (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x % 1000) as f32 / 100.0
        })
        .collect();
    let t = std::time::Instant::now();
    let out = net.estimate(mags.clone());
    let took = t.elapsed().as_secs_f64();
    let sum: f64 = out.iter().map(|v| f64::from(*v)).sum();
    println!("one 11.9 s window, four stems: {took:.2} s ({:.2}x real time), sum {sum:.3}", 11.89 / took);
}
