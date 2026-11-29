//! Compare against dumps from the Python reference:
//! `check MODEL_DIR WAV16K REF_PREFIX` (REF_PREFIX.json, REF_PREFIX.enc.f32 ...)
use djsugar_asr::{Plan, Recognizer, device::Device};
use std::time::Instant;

fn wav(path: &str) -> Vec<f32> {
    let b = std::fs::read(path).expect("wav");
    let data = b.windows(4).position(|w| w == b"data").expect("data chunk") + 8;
    b[data..].as_chunks::<2>().0.iter().map(|&c| f32::from(i16::from_le_bytes(c)) / 32768.0).collect()
}

fn read_f32(path: &str) -> Vec<f32> {
    std::fs::read(path).expect("ref").as_chunks::<4>().0.iter().map(|&c| f32::from_le_bytes(c)).collect()
}

fn compare(name: &str, got: &[f32], want: &[f32]) {
    assert_eq!(got.len(), want.len(), "{name} length");
    let dot: f64 = got.iter().zip(want).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
    let na: f64 = got.iter().map(|a| f64::from(*a).powi(2)).sum::<f64>().sqrt();
    let nb: f64 = want.iter().map(|a| f64::from(*a).powi(2)).sum::<f64>().sqrt();
    let worst = got.iter().zip(want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    println!("{name}: cosine {:.6}, worst {worst:.4}", dot / (na * nb));
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = Device::probe();
    let plan = Plan::for_device(&d);
    println!("device: {d}\nplan: {plan:?}");
    let t = Instant::now();
    let r = Recognizer::load(a[1].as_ref(), plan.threads).expect("load");
    println!("loaded in {:.1}s, {r:?}, {} MB", t.elapsed().as_secs_f32(), r.bytes() >> 20);
    let mut sound = wav(&a[2]);
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(format!("{}.json", a[3])).unwrap()).unwrap();
    sound.truncate(meta["samples"].as_u64().unwrap() as usize);
    let mel = djsugar_asr::features::Mel::new(128).picture(&sound);
    compare("mel", &mel, &read_f32(&format!("{}.mel.f32", a[3])));
    let want_ids: Vec<u32> = meta["input_ids"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u32).collect();
    let audio = want_ids.iter().filter(|&&i| i == 151_676).count();
    assert_eq!(r.prompt_ids(audio, None), want_ids, "prompt ids");
    println!("prompt ids match");
    if let Ok(dump) = std::env::var("FRONT_DUMP") {
        let front = r.encode_front(&sound);
        std::fs::write(dump, front.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    }
    let t = Instant::now();
    let enc = r.encode(&sound);
    println!("encoder {:.2}s", t.elapsed().as_secs_f32());
    compare("encoder", &enc, &read_f32(&format!("{}.enc.f32", a[3])));
    let t = Instant::now();
    let heard = r.transcribe(&sound, None, &|| false);
    let secs = t.elapsed().as_secs_f32();
    println!(
        "{:.2}s for {:.1}s of sound (x{:.2} real time)",
        secs,
        sound.len() as f32 / 16000.0,
        sound.len() as f32 / 16000.0 / secs
    );
    let w = heard.took;
    println!(
        "encode {:.2}s, prompt {:.2}s, {} tokens in {:.2}s ({:.1}/s)",
        w.encode,
        w.prompt,
        w.tokens,
        w.write,
        w.tokens as f32 / w.write
    );
    println!("got : {} | {}", heard.language, heard.text);
    println!("want: {}", meta["text"].as_str().unwrap());
}
