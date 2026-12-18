//! Place known words in a 16 kHz mono WAV: `align ALIGNER WAV TEXT_FILE [LANGUAGE]`.
use djsugar_asr::aligner::{self, Aligner};
use std::time::Instant;

fn wav(path: &str) -> Vec<f32> {
    let b = std::fs::read(path).expect("wav");
    let data = b.windows(4).position(|w| w == b"data").expect("data chunk") + 8;
    b[data..].as_chunks::<2>().0.iter().map(|&c| f32::from(i16::from_le_bytes(c)) / 32768.0).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let sound = wav(&a[2]);
    let text = std::fs::read_to_string(&a[3]).expect("text");
    let words: Vec<String> = aligner::words(&text, a.get(4).map_or("English", String::as_str))
        .iter()
        .map(|w| aligner::romanize(w))
        .collect();
    let t = Instant::now();
    let al = Aligner::load(a[1].as_ref(), 1, true).expect("aligner");
    println!("loaded in {:.1}s, {al:?}, {} MB, {}", t.elapsed().as_secs_f32(), al.bytes() >> 20, memory());
    let t = Instant::now();
    let placed = al.align(&sound, &words).expect("placed");
    println!(
        "placed {} words in {:.2}s of {:.1}s sound, {}",
        placed.len(),
        t.elapsed().as_secs_f32(),
        sound.len() as f32 / 16e3,
        memory()
    );
    for p in &placed {
        println!("{:7.2} {:7.2}  {}", p.start, p.end, p.word);
    }
}

/// Resident and peak memory, from /proc (Linux).
fn memory() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |k: &str| {
        status
            .lines()
            .find(|l| l.starts_with(k))
            .map_or(0, |l| l.split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) >> 10)
    };
    format!("{} MB resident, {} MB peak", field("VmRSS:"), field("VmHWM:"))
}
