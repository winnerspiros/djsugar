//! Scores Spleeter on tracks with known stems: `stems_score MODEL DIR`, where each folder in DIR holds
//! `0.f32` (the mix) and `1.f32` to `4.f32` (drums, bass, other, vocals), stereo 44.1 kHz f32 interleaved.
//! Prints each stem's mean SDR in dB and the time taken.
use djsugar_separation::spleeter;

fn read(path: &std::path::Path) -> [Vec<f32>; 2] {
    let b = std::fs::read(path).expect("stem");
    let v: Vec<f32> = b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
    [v.iter().step_by(2).copied().collect(), v.iter().skip(1).step_by(2).copied().collect()]
}

fn sdr(truth: &[f32], guess: &[f32]) -> f64 {
    let (mut s, mut e) = (1e-9f64, 1e-9f64);
    for (t, g) in truth.iter().zip(guess) {
        s += f64::from(*t).powi(2);
        e += f64::from(t - g).powi(2);
    }
    10.0 * (s / e).log10()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bytes = djsugar_engine::packed::read(a[1].as_ref()).expect("model");
    let net = spleeter::cpu::Net::load(&bytes).expect("net");
    // Spleeter's order is vocals, drums, bass, other; the folders' drums, bass, other, vocals.
    let file = [4, 1, 2, 3];
    let names = ["vocals", "drums", "bass", "other"];
    let mut dirs: Vec<_> = std::fs::read_dir(&a[2]).expect("dir").flatten().map(|e| e.path()).collect();
    dirs.sort();
    let mut sum = [0.0f64; 4];
    let t = std::time::Instant::now();
    for d in &dirs {
        let mix = read(&d.join("0.f32"));
        let stems = spleeter::separate(&net, [&mix[0], &mix[1]], 0, |_, _| {});
        for (s, f) in file.iter().enumerate() {
            let truth = read(&d.join(format!("{f}.f32")));
            sum[s] += (sdr(&truth[0], &stems[s][0]) + sdr(&truth[1], &stems[s][1])) / 2.0;
        }
    }
    let n = dirs.len() as f64;
    let mean = sum.map(|v| v / n);
    let each: Vec<String> = names.iter().zip(mean).map(|(n, v)| format!("{n} {v:.2}")).collect();
    println!(
        "{} tracks: {} dB, mean {:.2}, {:.1} s",
        dirs.len(),
        each.join(" "),
        mean.iter().sum::<f64>() / 4.0,
        t.elapsed().as_secs_f64()
    );
}
