//! The words sung in a 16 kHz mono WAV with their times, as the app finds them for a track: given lyrics
//! (a text file) placed by the aligner, else written down by the recognizer and placed.
//! `DJSUGAR_MODELS=DIR words WAV [LYRICS]` (DIR holding the packed models).
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let b = std::fs::read(args.get(1).expect("words WAV [LYRICS]")).expect("wav");
    let data = b.windows(4).position(|w| w == b"data").expect("data chunk") + 8;
    let sound: Vec<f32> =
        b[data..].as_chunks::<2>().0.iter().map(|&c| f32::from(i16::from_le_bytes(c)) / 32768.0).collect();
    let t = Instant::now();
    let found: Vec<(f64, f64, String)> = match args.get(2) {
        Some(lyrics) => {
            let words: Vec<String> =
                std::fs::read_to_string(lyrics).expect("lyrics").split_whitespace().map(str::to_owned).collect();
            let times = djsugar_engine::aligner::times(&sound, None, 1.0, &words, &|| true, &|_| ())
                .expect("place")
                .expect("the aligner can be used");
            words.into_iter().zip(times).filter_map(|(w, t)| t.map(|(s, e)| (s, e, w))).collect()
        }
        None => djsugar_engine::aligner::write_down(&sound, None, 1.0, &|| true, &|p| eprint!("\r{p:3}%"))
            .expect("write down")
            .expect("the models are there and know the language")
            .into_iter()
            .map(|h| (h.start, h.end, h.text.trim().to_owned()))
            .collect(),
    };
    eprintln!();
    println!("{} words in {:.1}s of {:.1}s sound", found.len(), t.elapsed().as_secs_f32(), sound.len() as f32 / 16e3);
    for (start, end, word) in found {
        println!("{start:7.3} {end:7.3} {word}");
    }
}
