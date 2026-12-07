//! A song's 30-second preview, as Deezer gives one for nearly every song it has, free and with no account: enough
//! to measure a tempo and key from before the song itself is got.

use crate::http::agent;
use crate::soundcloud::encode;
use std::time::Duration;

/// The preview's MP3 for `title` by `artist`, when Deezer has the song by that artist.
pub fn mp3(artist: &str, title: &str) -> Option<Vec<u8>> {
    let q = encode(&format!("artist:\"{artist}\" track:\"{title}\""));
    let get = |url: &str| agent().get(url).config().timeout_global(Some(Duration::from_secs(10))).build().call().ok();
    let mut r = get(&format!("https://api.deezer.com/search?q={q}&limit=5"))?;
    let v: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().ok()?).ok()?;
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let want = bare(artist);
    let by_artist = v["data"].as_array().into_iter().flatten().find(|h| {
        let n = bare(h["artist"]["name"].as_str().unwrap_or_default());
        !n.is_empty() && (want.contains(&n) || n.contains(&want))
    });
    // A video's channel is often not its artist: the words alone, the first song that has all of the title's.
    let loose;
    let hit = match by_artist {
        Some(h) => h,
        None => {
            let mut r =
                get(&format!("https://api.deezer.com/search?q={}&limit=5", encode(&format!("{artist} {title}"))))?;
            loose = serde_json::from_str::<serde_json::Value>(&r.body_mut().read_to_string().ok()?).ok()?;
            let t = bare(title);
            loose["data"].as_array()?.iter().find(|h| {
                let n = bare(h["title"].as_str().unwrap_or_default());
                !n.is_empty() && t.contains(&n)
            })?
        }
    };
    let url = hit["preview"].as_str().filter(|u| !u.is_empty())?;
    let mut r = get(url)?;
    r.body_mut().with_config().limit(4 << 20).read_to_vec().ok()
}
