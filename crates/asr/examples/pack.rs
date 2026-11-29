//! Packs a published checkpoint folder into one model file:
//! `pack <checkpoint dir> <out file> [rules]`, where rules are comma-separated
//! `part=bits`: a layer takes the bits of the first rule whose part is in its
//! name, `*` matching any (default: 8 bits throughout).
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (Some(dir), Some(to)) = (a.get(1), a.get(2)) else {
        eprintln!("usage: pack <checkpoint dir> <out file> [part=bits,...]");
        std::process::exit(2);
    };
    let rules: Vec<(String, u8)> = a
        .get(3)
        .map(|r| {
            r.split(',')
                .filter_map(|x| x.split_once('='))
                .map(|(p, b)| (p.to_owned(), b.parse().expect("bits")))
                .collect()
        })
        .unwrap_or_default();
    let t = std::time::Instant::now();
    let bits = move |name: &str| rules.iter().find(|(p, _)| p == "*" || name.contains(p.as_str())).map_or(8, |r| r.1);
    djsugar_asr::pack(dir.as_ref(), to.as_ref(), Box::new(bits)).unwrap_or_else(|e| panic!("{e}"));
    println!("packed in {:.1}s, {} MB", t.elapsed().as_secs_f32(), std::fs::metadata(to).map_or(0, |m| m.len() >> 20));
}
