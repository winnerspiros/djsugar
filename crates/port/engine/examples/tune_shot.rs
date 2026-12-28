//! Reads the tune of real vocal stems and draws it: `cargo run --release -p djsugar-engine --example tune_shot
//! -- OUT_DIR FILE...`, each FILE a stem file (its vocal stream is used) or a vocal track. Prints how
//! the notes fit the pitch heard and writes an SVG of both per file.

use std::path::Path;
use std::time::Instant;

use djsugar_engine::karaoke::melody::{self, Kind};
use djsugar_engine::karaoke::pitch;
use djsugar_engine::stems::{Decode, StemSource, is_ni_stem};

fn vocal(path: &Path) -> Result<(Vec<f32>, u32), String> {
    if is_ni_stem(path) {
        let stems = Decode::open(&StemSource::NiStem(path.to_owned()))?.run(|| true)?;
        let v = stems.vocal(|_| [0.0; 2]).ok_or("no vocal stem")?;
        return Ok((v, stems.sample_rate));
    }
    let a = djsugar_engine::decode::decode(path)?;
    Ok((a.decoded_chunks().flatten().map(|f| (f[0] + f[1]) * 0.5).collect(), a.sample_rate))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((out, files)) = args.split_first() else { return eprintln!("tune_shot OUT_DIR FILE...") };
    for f in files {
        let (v, rate) = match vocal(Path::new(f)) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("{f}: {e}");
                continue;
            }
        };
        let clock = Instant::now();
        let (track, levels) = pitch::take(&v, rate, &mut |_| {});
        let t = melody::tune(&track, &levels);
        let took = clock.elapsed().as_secs_f64();
        // Each voiced frame against the note over it: covered, and within 50 cents (any octave).
        let (mut voiced, mut covered, mut near) = (0, 0, 0);
        for (i, m) in track.iter().enumerate() {
            let Some(m) = m else { continue };
            voiced += 1;
            let at = pitch::frame_seconds(i as u64);
            let over = t.notes.iter().find(|n| n.kind != Kind::Rap && at >= n.start && at < n.end());
            if let Some(n) = over {
                covered += 1;
                let off = (m - t.tuning - n.pitch as f32 + 6.0).rem_euclid(12.0) - 6.0;
                near += usize::from(off.abs() <= 0.5);
            }
        }
        let secs = v.len() as f64 / f64::from(rate);
        let share = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
        println!(
            "{f}\n  {secs:.0} s, read in {took:.2} s ({:.0}x), {} notes, {} rap, tuning {:+.0} cents",
            secs / took.max(1e-6),
            t.notes.iter().filter(|n| n.kind != Kind::Rap).count(),
            t.notes.iter().filter(|n| n.kind == Kind::Rap).count(),
            t.tuning * 100.0
        );
        println!(
            "  voiced frames {:.0}%, under a note {:.0}%, of those within 50 cents {:.1}%",
            share(voiced, track.len()),
            share(covered, voiced),
            share(near, covered)
        );
        // The first 30 s with a voice: frames as dots, notes as bars.
        let from = t.notes.first().map_or(0.0, |n| n.start.floor());
        let (w, h, span) = (1800.0, 500.0, 30.0);
        let (lo, hi) = (36.0, 84.0);
        let x = |s: f64| (s - from) / span * w;
        let y = |m: f64| h - (m - lo) / (hi - lo) * h;
        let mut svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'>");
        svg += &format!("<rect width='{w}' height='{h}' fill='#0d0b13'/>");
        for n in t.notes.iter().filter(|n| n.start >= from && n.start < from + span) {
            let fill = match n.kind {
                Kind::Golden => "#ffc94a",
                Kind::Rap => "#5a5a6a",
                _ => "#ff4f9a",
            };
            let (x0, y0) = (x(n.start), y(f64::from(n.pitch)) - 4.0);
            svg += &format!(
                "<rect x='{x0:.1}' y='{y0:.1}' width='{:.1}' height='8' rx='4' fill='{fill}'/>",
                x(n.end()) - x0
            );
        }
        for (i, m) in track.iter().enumerate() {
            let at = pitch::frame_seconds(i as u64);
            if let Some(m) = m.filter(|_| at >= from && at < from + span) {
                let m = f64::from(m - t.tuning);
                svg += &format!("<circle cx='{:.1}' cy='{:.1}' r='1.3' fill='#43e0ff'/>", x(at), y(m));
            }
        }
        svg += "</svg>";
        let name = Path::new(f).file_name().and_then(|n| n.to_str()).unwrap_or("tune");
        let file = Path::new(out).join(format!("{name}.svg"));
        if let Err(e) = std::fs::write(&file, svg) {
            eprintln!("{}: {e}", file.display());
        }
    }
}
