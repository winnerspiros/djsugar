//! Checks the SCNet port against PyTorch's output: `scnet_check WEIGHTS IN OUT`, the last two stereo f32 files
//! written by the converter (input `[2][n]`, output `[4][2][n]`). Prints the worst and mean difference and the time.
use djsugar_separation::scnet;

fn read(path: &str) -> Vec<f32> {
    std::fs::read(path).expect("file").as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let net = scnet::Net::load(&std::fs::read(&a[1]).expect("weights")).expect("net");
    let mix = read(&a[2]);
    let want = read(&a[3]);
    let n = mix.len() / 2;
    let t = std::time::Instant::now();
    let got = net.forward([&mix[..n], &mix[n..]]);
    let took = t.elapsed();
    let (mut worst, mut sum, mut size) = (0.0f32, 0.0f64, 0.0f64);
    for (s, stem) in got.iter().enumerate() {
        for (c, ch) in stem.iter().enumerate() {
            for (i, v) in ch.iter().enumerate() {
                let w = want[(s * 2 + c) * n + i];
                worst = worst.max((v - w).abs());
                sum += f64::from((v - w).abs());
                size += f64::from(w.abs());
            }
        }
    }
    // Stretches handed out while separating are the whole run's, and cover the track once.
    let mut streamed: [[Vec<f32>; 2]; 4] = Default::default();
    let whole = scnet::separate_with(
        &net,
        [&mix[..n], &mix[n..]],
        3.0,
        |_, _| true,
        |at, parts| {
            for (s, p) in parts.iter().enumerate() {
                for c in 0..2 {
                    assert_eq!(streamed[s][c].len(), at);
                    streamed[s][c].extend_from_slice(p[c]);
                }
            }
        },
    )
    .expect("ran");
    assert!(streamed == whole, "streamed stems differ from the whole run's");
    println!("streamed stems match the whole run's");
    println!(
        "worst {worst:.2e}, mean {:.2e} of mean size {:.2e}, {:.2} s for {:.1} s",
        sum / (8 * n) as f64,
        size / (8 * n) as f64,
        took.as_secs_f64(),
        n as f64 / 44100.0
    );
}
