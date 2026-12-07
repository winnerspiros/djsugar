//! An Apple Music account, signed in by the `media-user-token` cookie music.apple.com leaves: the songs of its
//! library and its playlists. The pass the web player itself shows is read from its script; the sound of a track
//! is its match elsewhere.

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

#[derive(Debug, Default)]
pub struct Account {
    /// The account's cookie, and the web player's pass, read when first needed.
    pass: Mutex<(String, String)>,
}

impl Account {
    fn lock(&self) -> std::sync::MutexGuard<'_, (String, String)> {
        self.pass.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn signed_in(&self) -> bool {
        !self.lock().0.is_empty()
    }

    pub fn sign_out(&self) {
        self.lock().0.clear();
    }

    /// Takes a cookie kept from an earlier sign-in, unchecked: the first list asked checks it.
    pub fn restore(&self, token: &str) {
        self.lock().0 = token.trim().to_owned();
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

    /// The web player's pass, from its script; read once.
    fn player_pass(&self) -> Result<String> {
        let kept = self.lock().1.clone();
        if !kept.is_empty() {
            return Ok(kept);
        }
        let page = text(&format!("{SITE}/us/browse"))?;
        let script = page
            .split('"')
            .find(|s| s.starts_with("/assets/index") && s.ends_with(".js"))
            .ok_or(Error::Parse("no player script"))?;
        let pass = jwt(&text(&format!("{SITE}{script}"))?).ok_or(Error::Parse("no pass in the player script"))?;
        self.lock().1.clone_from(&pass);
        Ok(pass)
    }

    fn get(&self, path: &str) -> Result<Value> {
        let pass = self.player_pass()?;
        let user = self.lock().0.clone();
        let sent = agent()
            .get(&format!("{API}{path}"))
            .header("Authorization", &format!("Bearer {pass}"))
            .header("Media-User-Token", &user)
            .header("Origin", SITE)
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .call();
        match read(sent)? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
            (401 | 403, _) => {
                Err(Error::Refused("Apple Music did not accept the sign-in. Sign out, then sign in again".into()))
            }
            (s, _) => Err(Error::Status(s)),
        }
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

fn song(t: &Value) -> Option<Hit> {
    let a = &t["attributes"];
    Some(Hit {
        id: t["id"].as_str()?.to_owned(),
        title: a["name"].as_str()?.to_owned(),
        artist: a["artistName"].as_str().unwrap_or_default().to_owned(),
        seconds: (a["durationInMillis"].as_u64().unwrap_or(0) / 1000) as u32,
        art: art(a),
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
