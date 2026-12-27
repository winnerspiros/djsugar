//! An Apple Music account, signed in by the `media-user-token` cookie music.apple.com leaves: its library's songs
//! and playlists, public playlists by their links and a song's own half minute, all through the web player's pass;
//! the sound of a track is its match elsewhere.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, read};
use crate::{Error, Hit, Result};

/// Signing in to Apple Music: its page, the site, and the cookie that is the account.
pub const SIGN_IN: (&str, &str, &str) = ("https://music.apple.com/login", "music.apple.com", "media-user-token");
/// The account's lists among hits: a playlist's ID starts with [`LIST`], a track's is bare.
pub const LIST: &str = "playlist:";
pub const LIKED: &str = "liked";
pub const LISTS: &str = "playlists";
const SITE: &str = "https://music.apple.com";
const API: &str = "https://amp-api.music.apple.com";
const PAGE: usize = 100;
const TIMEOUT: Duration = Duration::from_secs(12);

/// The web player's pass, read from its script once and kept for every ask after.
static PASS: Mutex<String> = Mutex::new(String::new());

/// The pass the web player itself shows, from its script; asked once, the rest wait for the answer.
fn web_pass() -> Result<String> {
    let mut pass = PASS.lock().unwrap_or_else(PoisonError::into_inner);
    if !pass.is_empty() {
        return Ok(pass.clone());
    }
    let page = text(&format!("{SITE}/us/browse"))?;
    let script = page
        .split('"')
        .find(|s| s.starts_with("/assets/index") && s.ends_with(".js"))
        .ok_or(Error::Parse("no player script"))?;
    let found = jwt(&text(&format!("{SITE}{script}"))?).ok_or(Error::Parse("no pass in the player script"))?;
    *pass = found.clone();
    Ok(found)
}

/// An ask of the player's API at `url`, as `pass` says, with the account's `user` cookie where there is one.
fn ask(url: &str, pass: &str, user: &str) -> Result<Value> {
    let req = agent().get(url).header("Authorization", &format!("Bearer {pass}")).header("Origin", SITE);
    let req = if user.is_empty() { req } else { req.header("Media-User-Token", user) };
    let sent = req.config().timeout_global(Some(TIMEOUT)).build().call();
    match read(sent)? {
        (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
        (401 | 403, _) => {
            Err(Error::Refused("Apple Music did not accept the sign-in. Sign out, then sign in again".into()))
        }
        (s, _) => Err(Error::Status(s)),
    }
}

/// The songs of a public playlist, no account: `country` is the shop its link names, `id` its `pl.` number,
/// and `more` the path the last page's answer gave for the next.
pub fn public_playlist(country: &str, id: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
    let url = match more {
        Some(p) if p.starts_with('/') => format!("{API}{p}"),
        Some(p) if p.starts_with("http") => p.to_owned(),
        _ => format!("{API}/v1/catalog/{country}/playlists/{id}?include=tracks"),
    };
    Ok(songs_of(&ask(&url, &web_pass()?, "")?))
}

/// The songs in a playlist's answer, and the path of the next page where there is one.
fn songs_of(v: &Value) -> (Vec<Hit>, Option<String>) {
    let tracks = &v["data"][0]["relationships"]["tracks"];
    let hits = tracks["data"].as_array().map_or(&[][..], Vec::as_slice).iter().filter_map(song).collect();
    (hits, tracks["next"].as_str().map(str::to_owned))
}

/// The likeliest of `hits` for `title` by `artist`: named and by them, else any named.
fn pick<'a>(hits: &'a [Value], artist: &str, title: &str) -> Option<&'a Value> {
    let bare = crate::latin::bare;
    let (who, song) = (bare(artist), bare(title));
    let named = |h: &Value| {
        let n = bare(h["attributes"]["name"].as_str().unwrap_or_default());
        !n.is_empty() && (song.contains(&n) || n.contains(&song))
    };
    let by = |h: &Value| {
        let n = bare(h["attributes"]["artistName"].as_str().unwrap_or_default());
        !n.is_empty() && (who.contains(&n) || n.contains(&who))
    };
    hits.iter().find(|h| named(h) && by(h)).or_else(|| hits.iter().find(|h| named(h)))
}

/// A song's own half minute as its catalogue gives one, no account: an M4A for the songs Deezer has no
/// preview of, to measure a tempo and key from before the song itself is got.
pub fn preview(artist: &str, title: &str) -> Option<Vec<u8>> {
    let q = crate::latin::latin(&format!("{artist} {title}"));
    let url = format!("{API}/v1/catalog/us/search?term={}&types=songs&limit=8", crate::soundcloud::encode(&q));
    let v = ask(&url, &web_pass().ok()?, "").ok()?;
    let hits = v["results"]["songs"]["data"].as_array()?;
    let url = pick(hits, artist, title)?["attributes"]["previews"][0]["url"].as_str().filter(|u| !u.is_empty())?;
    // A preview runs thirty seconds and is small whole; no part of it is left out.
    let mut r = agent().get(url).config().timeout_global(Some(TIMEOUT)).build().call().ok()?;
    r.body_mut().with_config().limit(1 << 23).read_to_vec().ok()
}

/// A picture of the artist named `name` from the public catalogue, no account: for the artists Deezer has none
/// of. Only one whose name is theirs, so no stranger's face is taken for them.
pub fn face(name: &str) -> Result<Option<String>> {
    let q = crate::latin::latin(name);
    let url = format!("{API}/v1/catalog/us/search?term={}&types=artists&limit=5", crate::soundcloud::encode(&q));
    Ok(face_in(&ask(&url, &web_pass()?, "")?, name))
}

fn face_in(v: &Value, name: &str) -> Option<String> {
    let who = crate::latin::bare(name);
    let hits = v["results"]["artists"]["data"].as_array()?;
    hits.iter()
        .filter(|h| crate::latin::bare(h["attributes"]["name"].as_str().unwrap_or_default()) == who)
        .map(|h| art(&h["attributes"]))
        .find(|a| !a.is_empty())
}

#[derive(Debug, Default)]
pub struct Account {
    /// The account's cookie.
    pass: Mutex<String>,
}

impl Account {
    fn lock(&self) -> std::sync::MutexGuard<'_, String> {
        self.pass.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn signed_in(&self) -> bool {
        !self.lock().is_empty()
    }

    pub fn sign_out(&self) {
        self.lock().clear();
    }

    /// Takes a cookie kept from an earlier sign-in, unchecked: the first list asked checks it.
    pub fn restore(&self, token: &str) {
        *self.lock() = token.trim().to_owned();
    }

    /// Takes the account's cookie, if Apple accepts it.
    pub fn sign_in(&self, token: &str) -> Result<()> {
        self.restore(token);
        let r = self.get("/v1/me/storefront").map(drop);
        if r.is_err() {
            self.sign_out();
        }
        r
    }

    fn get(&self, path: &str) -> Result<Value> {
        ask(&format!("{API}{path}"), &web_pass()?, &self.lock().clone())
    }

    /// A page of the library's songs, its playlists, or one playlist; `more` is how many were given already.
    pub fn list(&self, list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let from: usize = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let path = match list.strip_prefix(LIST) {
            Some(id) => format!("/v1/me/library/playlists/{id}/tracks"),
            None if list == LISTS => "/v1/me/library/playlists".to_owned(),
            None => "/v1/me/library/songs".to_owned(),
        };
        let v = self.get(&format!("{path}?limit={PAGE}&offset={from}"))?;
        let all = v["data"].as_array().map_or(&[][..], Vec::as_slice);
        let hits = all.iter().filter_map(if list == LISTS { playlist } else { song }).collect();
        let more = v["next"].as_str().is_some().then(|| (from + all.len()).to_string());
        Ok((hits, more))
    }
}

fn text(url: &str) -> Result<String> {
    match read(agent().get(url).config().timeout_global(Some(TIMEOUT)).build().call())? {
        (200..=299, body) => Ok(body),
        (s, _) => Err(Error::Status(s)),
    }
}

/// The first signed pass (three dotted parts, a JSON header) in a script.
fn jwt(script: &str) -> Option<String> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    script.match_indices("eyJ").find_map(|(at, _)| {
        let t: String = script[at..].chars().take_while(|&c| ok(c)).collect();
        (t.len() > 100 && t.matches('.').count() == 2).then_some(t)
    })
}

fn art(a: &Value) -> String {
    a["artwork"]["url"].as_str().unwrap_or_default().replace("{w}x{h}", "600x600")
}

/// The recording codes of the catalogue's songs listed this session, by song ID.
static CODES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The recording code (ISRC) of Apple Music's song `id`: as its list gave it, else asked of the catalogue once.
/// TIDAL is asked for that very recording at once, before any match by name.
pub fn isrc(id: &str) -> Option<String> {
    let kept = |id: &str| {
        let codes = CODES.lock().unwrap_or_else(PoisonError::into_inner);
        codes.iter().find(|(i, _)| i == id).map(|(_, c)| c.clone())
    };
    if let Some(code) = kept(id) {
        return Some(code);
    }
    // A song of the account's library is asked by its catalogue ID, which a library ID ("i.") is not.
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v = ask(&format!("{API}/v1/catalog/us/songs/{id}"), &web_pass().ok()?, "").ok()?;
    keep_code(id, &v["data"][0]["attributes"]);
    kept(id)
}

fn keep_code(id: &str, a: &Value) {
    let code = a["isrc"].as_str().or(a["playParams"]["isrc"].as_str()).filter(|c| !c.is_empty());
    if let Some(code) = code {
        let mut codes = CODES.lock().unwrap_or_else(PoisonError::into_inner);
        if codes.len() >= 4096 {
            codes.drain(..1024);
        }
        codes.push((id.to_owned(), code.to_owned()));
    }
}

fn song(t: &Value) -> Option<Hit> {
    let a = &t["attributes"];
    keep_code(t["id"].as_str()?, a);
    Some(Hit {
        id: t["id"].as_str()?.to_owned(),
        title: a["name"].as_str()?.to_owned(),
        artist: a["artistName"].as_str().unwrap_or_default().to_owned(),
        seconds: (a["durationInMillis"].as_u64().unwrap_or(0) / 1000) as u32,
        art: art(a),
        isrc: crate::code(a["isrc"].as_str().or(a["playParams"]["isrc"].as_str())),
    })
}

fn playlist(p: &Value) -> Option<Hit> {
    let a = &p["attributes"];
    Some(Hit {
        id: format!("{LIST}{}", p["id"].as_str()?),
        title: a["name"].as_str()?.to_owned(),
        artist: "Playlist".to_owned(),
        seconds: 0,
        art: art(a),
        isrc: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_artists_face_is_theirs_by_name_only() {
        let v = json!({"results": {"artists": {"data": [
            {"attributes": {"name": "Stan Getz", "artwork": {"url": "https://x/getz/{w}x{h}bb.jpg"}}},
            {"attributes": {"name": "Stan"}},
            {"attributes": {"name": "STAN", "artwork": {"url": "https://x/stan/{w}x{h}bb.jpg"}}}]}}});
        assert_eq!(face_in(&v, "Stan").as_deref(), Some("https://x/stan/600x600bb.jpg"));
        assert_eq!(face_in(&v, "Alexandra Stan"), None, "no stranger's face");
    }

    #[test]
    fn reads_library() {
        let s = json!({"id": "i.1", "attributes": {"name": "T", "artistName": "A", "durationInMillis": 201500,
            "artwork": {"url": "https://x/{w}x{h}bb.jpg"}}});
        let h = song(&s).unwrap();
        assert_eq!((h.id.as_str(), h.seconds, h.art.as_str()), ("i.1", 201, "https://x/600x600bb.jpg"));
        let p = playlist(&json!({"id": "p.9", "attributes": {"name": "P"}})).unwrap();
        assert_eq!(p.id, "playlist:p.9");
        let pass = format!("x = \"eyJ{}.{}.{}\";", "a".repeat(40), "b".repeat(40), "c".repeat(40));
        assert!(jwt(&pass).is_some_and(|t| t.starts_with("eyJ") && t.ends_with('c')));
        assert_eq!(jwt("eyJshort.a.b"), None);
    }

    #[test]
    fn reads_a_public_playlist() {
        let v = json!({"data": [{"relationships": {"tracks": {
            "data": [{"id": "697195462", "attributes": {"name": "S", "artistName": "W", "durationInMillis": 9000,
                "artwork": {"url": "https://x/{w}x{h}bb.jpg"}, "previews": [{"url": "u"}]}}],
            "next": "/v1/catalog/us/playlists/pl.x?include=tracks&offset=100"}}}]});
        let (hits, more) = songs_of(&v);
        assert_eq!((hits.len(), hits[0].title.as_str(), hits[0].seconds), (1, "S", 9));
        assert_eq!(more.as_deref(), Some("/v1/catalog/us/playlists/pl.x?include=tracks&offset=100"));
        // An answer with no list in it reads as an empty page, not a panic.
        let (none, more) = songs_of(&json!({}));
        assert!(none.is_empty() && more.is_none());
    }

    #[test]
    fn picks_the_song_named_by_the_artist() {
        let s = |name: &str, who: &str| json!({"attributes": {"name": name, "artistName": who}});
        let hits = vec![s("One More Time", "Someone Else"), s("One More Time", "Daft Punk")];
        assert_eq!(pick(&hits, "daft punk", "one more time").unwrap()["attributes"]["artistName"], "Daft Punk");
        // With nobody by that name, the song named still goes.
        assert_eq!(pick(&hits, "unknown", "one more time").unwrap()["attributes"]["artistName"], "Someone Else");
        assert!(pick(&hits, "daft punk", "harder better").is_none());
        assert!(pick(&[], "daft punk", "one more time").is_none());
    }

    #[test]
    #[ignore = "network: talks to Apple Music"]
    fn live_preview() {
        let bytes = preview("Daft Punk", "One More Time").unwrap();
        assert!(bytes.len() > 10_000);
    }

    #[test]
    #[ignore = "network: talks to Apple Music"]
    fn live_public_playlist() {
        let (hits, _) = public_playlist("us", "pl.b0e04e25887741ea845e1d5c88397fd4", None).unwrap();
        assert!(hits.len() > 10 && hits.iter().all(|h| !h.title.is_empty() && h.seconds > 0));
    }
}
