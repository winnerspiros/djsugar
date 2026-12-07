//! A song's 30-second preview, as Deezer gives one for nearly every song it has, free and with no account: enough
//! to measure a tempo and key from before the song itself is got.

use crate::http::agent;
use crate::soundcloud::encode;
use std::time::Duration;

/// Songs Deezer gave for what was last searched: a row among them needs no search of its own.
/// Each with its artist and title as [`crate::latin::bare`] reads them, worked out once.
static SEEDED: std::sync::Mutex<Vec<(String, String, serde_json::Value)>> = std::sync::Mutex::new(Vec::new());

/// Asks Deezer once for the words searched, its songs kept for the rows a search then shows.
pub fn seed(words: &str) {
    SEEDING.store(true, std::sync::atomic::Ordering::Release);
    seed_now(words);
    SEEDING.store(false, std::sync::atomic::Ordering::Release);
}

/// Whether a seeding search is under way: a row's own search waits a moment for it rather than ask twice.
static SEEDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn seed_now(words: &str) {
    let url = format!("https://api.deezer.com/search?q={}&limit=100", encode(&crate::latin::latin(words)));
    let Some(mut r) = agent().get(&url).config().timeout_global(Some(Duration::from_secs(10))).build().call().ok()
    else {
        return;
    };
    let Some(mut v) =
        r.body_mut().read_to_string().ok().and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
    else {
        return;
    };
    let hits = match v.get_mut("data").map(serde_json::Value::take) {
        Some(serde_json::Value::Array(a)) => a,
        _ => Vec::new(),
    };
    let bare = |v: &serde_json::Value| crate::latin::bare(v.as_str().unwrap_or_default());
    let hits: Vec<_> = hits.into_iter().map(|h| (bare(&h["artist"]["name"]), bare(&h["title"]), h)).collect();
    let mut seeded = SEEDED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if seeded.len() > 400 {
        seeded.clear();
    }
    seeded.extend(hits);
}

/// The seeded song by `artist` named `title`, as a search's answer.
fn seeded(artist: &str, title: &str) -> Option<serde_json::Value> {
    let (who, song) = (crate::latin::bare(artist), crate::latin::bare(title));
    if who.is_empty() || song.is_empty() {
        return None;
    }
    let seeded = SEEDED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let hit = seeded.iter().find(|(a, t, _)| {
        !a.is_empty() && !t.is_empty() && (who.contains(a) || a.contains(&who)) && (*t == song || t.starts_with(&song))
    })?;
    Some(serde_json::json!({ "data": [hit.2] }))
}

/// Deezer's answer to a search for `title` by `artist`, asked once: the genre's guess and the preview's share it.
pub fn search(artist: &str, title: &str) -> Option<serde_json::Value> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashMap<String, serde_json::Value>>> = Mutex::new(None);
    let waited = std::time::Instant::now();
    while SEEDING.load(std::sync::atomic::Ordering::Acquire) && waited.elapsed() < Duration::from_millis(1500) {
        std::thread::sleep(Duration::from_millis(25));
    }
    if let Some(v) = seeded(artist, title) {
        return Some(v);
    }
    let q = crate::latin::latin(&format!("{artist} {title}"));
    if let Some(v) = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_default().get(&q) {
        return Some(v.clone());
    }
    let url = format!("https://api.deezer.com/search?q={}&limit=8", encode(&q));
    let mut r = agent().get(&url).config().timeout_global(Some(Duration::from_secs(10))).build().call().ok()?;
    let v: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().ok()?).ok()?;
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let seen = seen.get_or_insert_default();
    if seen.len() > 256 {
        seen.clear();
    }
    seen.insert(q, v.clone());
    Some(v)
}

/// The preview's MP3 for `title` by `artist`, when Deezer has the song by that artist.
pub fn mp3(artist: &str, title: &str) -> Option<Vec<u8>> {
    // Deezer's own "artist:" and "track:" fields miss more than they find: the words alone, then the artist's.
    let v = search(artist, title)?;
    let bare = crate::latin::bare;
    let (who, song) = (bare(artist), bare(title));
    let hits = v["data"].as_array()?;
    let named = |h: &&serde_json::Value| {
        let n = bare(h["title"].as_str().unwrap_or_default());
        !n.is_empty() && (song.contains(&n) || n.contains(&song))
    };
    let by = |h: &&serde_json::Value| {
        let n = bare(h["artist"]["name"].as_str().unwrap_or_default());
        !n.is_empty() && (who.contains(&n) || n.contains(&who))
    };
    let hit = hits.iter().find(|h| named(h) && by(h)).or_else(|| hits.iter().find(named))?;
    let url = hit["preview"].as_str().filter(|u| !u.is_empty())?;
    // Only the first twelve seconds or so (128 kbit/s): a third of the download and of the decoding.
    let mut r = agent()
        .get(url)
        .header("Range", "bytes=0-199999")
        .config()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .call()
        .ok()?;
    r.body_mut().with_config().limit(1 << 20).read_to_vec().ok()
}
