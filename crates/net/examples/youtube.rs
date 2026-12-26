//! Live check: search YouTube and download the first result's audio: `-- "query" dir`; `--id <id> <dir>` fetches
//! one video, `--search <query>` prints `id\tseconds\tartist\ttitle` lines (the audio farm uses both).
fn main() {
    let mut args = std::env::args().skip(1);
    let q = args.next().unwrap_or_else(|| "daft punk around the world".into());
    if q == "--id" || q == "--search" {
        let what = args.next().unwrap_or_default();
        let yt = sugar_net::youtube::YouTube::new("US", "");
        if q == "--search" {
            match yt.search(&what, None) {
                Ok(p) => p.hits.iter().for_each(|h| println!("{}\t{}\t{}\t{}", h.id, h.seconds, h.artist, h.title)),
                Err(e) => {
                    eprintln!("search failed: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        let dir = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
        match yt.fetch(&what, &dir, &|_, _| true) {
            Ok(f) => println!("{}", f.display()),
            Err(e) => {
                eprintln!("fetch failed: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let dir = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let yt = sugar_net::youtube::YouTube::new("US", "");
    let page = match yt.search(&q, None) {
        Ok(p) => p,
        Err(e) => return println!("search failed: {e}"),
    };
    println!("{} hits, more: {}", page.hits.len(), page.more.is_some());
    for h in page.hits.iter().take(3) {
        println!("  {} | {} - {} ({} s)", h.id, h.artist, h.title, h.seconds);
    }
    let t = std::time::Instant::now();
    match yt.fetch(&page.hits[0].id, &dir, &|_, _| true) {
        Ok(f) => println!(
            "downloaded {} ({} bytes) in {:?}",
            f.display(),
            std::fs::metadata(&f).map_or(0, |m| m.len()),
            t.elapsed()
        ),
        Err(e) => println!("fetch failed: {e}; resting: {}", yt.resting()),
    }
}
