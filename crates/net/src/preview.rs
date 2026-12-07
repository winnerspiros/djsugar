//! A song's 30-second preview, as Deezer gives one for nearly every song it has, free and with no account: enough
//! to measure a tempo and key from before the song itself is got.

use crate::http::agent;
use crate::soundcloud::encode;
use std::time::Duration;

/// Deezer's answer to a search for `title` by `artist`, asked once: the genre's guess and the preview's share it.
pub fn search(artist: &str, title: &str) -> Option<serde_json::Value> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashMap<String, serde_json::Value>>> = Mutex::new(None);
    let q = format!("{artist} {title}");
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
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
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
