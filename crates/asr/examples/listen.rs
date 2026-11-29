//! Hear a 16 kHz mono WAV and place its words:
//! `listen RECOGNIZER WAV [ALIGNER] [SECONDS]` (models as files or checkpoint folders).
use djsugar_asr::aligner::{self, Aligner};
use djsugar_asr::{Plan, Recognizer, device::Device};
use std::time::Instant;

fn wav(path: &str) -> Vec<f32> {
    let b = std::fs::read(path).expect("wav");
    let data = b.windows(4).position(|w| w == b"data").expect("data chunk") + 8;
    b[data..].as_chunks::<2>().0.iter().map(|&c| f32::from(i16::from_le_bytes(c)) / 32768.0).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Device::probe();
    let plan = Plan::for_device(&d);
    println!("device: {d}\nplan: {plan:?}");
    let mut sound = wav(&a[2]);
    if let Some(s) = a.get(4).and_then(|s| s.parse::<f32>().ok()) {
        sound.truncate((s * 16_000.0) as usize);
    }
    let secs = sound.len() as f32 / 16_000.0;
    let t = Instant::now();
    let r = Recognizer::load(a[1].as_ref(), plan.threads).expect("load");
    println!("recognizer loaded in {:.1}s, {r:?}, {} MB", t.elapsed().as_secs_f32(), r.bytes() >> 20);
    let t = Instant::now();
    let heard = r.transcribe(&sound, None, &|| false);
    let w = heard.took;
    println!(
        "heard {secs:.1}s in {:.2}s (x{:.2} real time): encode {:.2}s, prompt {:.2}s, {} tokens in {:.2}s ({:.1}/s)",
        t.elapsed().as_secs_f32(),
        secs / t.elapsed().as_secs_f32(),
        w.encode,
        w.prompt,
        w.tokens,
        w.write,
        w.tokens as f32 / w.write
    );
    println!("{} | {}", heard.language, heard.text);
    drop(r);
    let Some(al) = a.get(3) else { return };
    let t = Instant::now();
    let al = Aligner::load(al.as_ref(), plan.threads).expect("aligner");
    println!("aligner loaded in {:.1}s, {al:?}, {} MB", t.elapsed().as_secs_f32(), al.bytes() >> 20);
    let words = aligner::words(&heard.text, &heard.language);
    let t = Instant::now();
    let placed = al.align(&sound, &words);
    println!("placed {} words in {:.2}s", placed.len(), t.elapsed().as_secs_f32());
    for p in &placed {
        println!("{:7.2} {:7.2}  {}", p.start, p.end, p.word);
    }
}
