//! A Beatport account, signed in on its own page inside the app: the session that page leaves is traded for the
//! pass its own site uses, then the account's playlists and the tracks it bought. The sound is the match elsewhere.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, read};
use crate::{Error, Hit, Result};

/// Signing in to Beatport: its page, the site, and the cookie that is the session.
pub const SIGN_IN: (&str, &str, &str) =
    ("https://www.beatport.com/account/login", "www.beatport.com", "__Secure-next-auth.session-token");
const SESSION: &str = "https://www.beatport.com/api/auth/session";
const API: &str = "https://api.beatport.com/v4";
pub const LIST: &str = "playlist:";
pub const LIKED: &str = "liked";
pub const LISTS: &str = "playlists";
const PAGE: usize = 100;
const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Default)]
pub struct Account {
    /// The site's cookies, and the pass they were last traded for.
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
        *self.lock() = Default::default();
    }

    pub fn restore(&self, cookies: &str) {
        self.lock().0 = cookies.trim().to_owned();
    }

    /// Takes the sign-in page's cookies; the account's name.
    pub fn sign_in(&self, cookies: &str) -> Result<String> {
        self.restore(cookies);
        match self.renew() {
            Ok(name) => Ok(name),
            Err(e) => {
                self.sign_out();
                Err(e)
            }
        }
    }

    /// Trades the session for a fresh pass; the account's name.
    fn renew(&self) -> Result<String> {
        let cookies = self.lock().0.clone();
        let sent =
            agent().get(SESSION).header("Cookie", &cookies).config().timeout_global(Some(TIMEOUT)).build().call();
        let v: Value = match read(sent)? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?,
            (s, _) => return Err(Error::Status(s)),
        };
        let token = pass_of(&v).ok_or_else(|| Error::Refused("Beatport did not accept the sign-in".into()))?;
        self.lock().1 = token;
        Ok(v["user"]["name"].as_str().or(v["user"]["username"].as_str()).unwrap_or_default().to_owned())
    }

    fn get(&self, url: &str) -> Result<Value> {
        if self.lock().1.is_empty() {
            self.renew()?;
        }
        for first in [true, false] {
            let pass = self.lock().1.clone();
            let sent = agent()
                .get(url)
                .header("Authorization", &format!("Bearer {pass}"))
                .config()
                .timeout_global(Some(TIMEOUT))
                .build()
                .call();
            match read(sent)? {
                (200..=299, body) => return serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
                (401 | 403, _) if first => {
                    self.renew()?;
                }
                (401 | 403, _) => break,
                (s, _) => return Err(Error::Status(s)),
            }
        }
        Err(Error::Refused("Beatport signed you out. Sign in again".into()))
    }

    /// A page of the bought tracks, the playlists, or one playlist; `more` is the next page's number.
    pub fn list(&self, list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let page: usize = more.and_then(|m| m.parse().ok()).unwrap_or(1);
        let path = match list.strip_prefix(LIST) {
            Some(id) => format!("/my/playlists/{id}/tracks/"),
            None if list == LISTS => "/my/playlists/".to_owned(),
            None => "/my/downloads/".to_owned(),
        };
        let v = self.get(&format!("{API}{path}?page={page}&per_page={PAGE}"))?;
        let all = v["results"].as_array().map_or(&[][..], Vec::as_slice);
        let hits = all.iter().filter_map(if list == LISTS { playlist } else { track }).collect();
        Ok((hits, v["next"].as_str().is_some().then(|| (page + 1).to_string())))
    }
}

/// The pass in the site's session answer, wherever this version of the site puts it.
fn pass_of(v: &Value) -> Option<String> {
    [&v["token"]["accessToken"], &v["token"]["access_token"], &v["accessToken"], &v["access_token"]]
        .into_iter()
        .find_map(|t| t.as_str().filter(|t| !t.is_empty()))
        .map(str::to_owned)
}

fn track(item: &Value) -> Option<Hit> {
    // A playlist's entry holds its track; a bought one is the track.
    let t = if item["track"].is_object() { &item["track"] } else { item };
    let mut title = t["name"].as_str()?.to_owned();
    if let Some(mix) = t["mix_name"].as_str().filter(|m| !m.is_empty()) {
        title = format!("{title} ({mix})");
    }
    let artists: Vec<&str> = t["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
    Some(Hit {
        id: t["id"].as_u64()?.to_string(),
        title,
        artist: artists.join(", "),
        seconds: (t["length_ms"].as_u64().unwrap_or(0) / 1000) as u32,
        art: t["release"]["image"]["uri"].as_str().unwrap_or_default().to_owned(),
        isrc: crate::code(t["isrc"].as_str()),
    })
}

fn playlist(p: &Value) -> Option<Hit> {
    Some(Hit {
        id: format!("{LIST}{}", p["id"].as_u64()?),
        title: p["name"].as_str().unwrap_or("Playlist").to_owned(),
        artist: format!("{} tracks", p["track_count"].as_u64().unwrap_or(0)),
        seconds: 0,
        art: String::new(),
        isrc: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_answers() {
        assert_eq!(pass_of(&json!({"token": {"accessToken": "x"}})).as_deref(), Some("x"));
        assert_eq!(pass_of(&json!({})), None);
        let t = json!({"track": {"id": 5, "name": "N", "mix_name": "Extended Mix", "length_ms": 360500,
            "artists": [{"name": "A"}, {"name": "B"}]}});
        let h = track(&t).unwrap();
        assert_eq!((h.title.as_str(), h.artist.as_str(), h.seconds), ("N (Extended Mix)", "A, B", 360));
        assert_eq!(playlist(&json!({"id": 3, "name": "P", "track_count": 2})).unwrap().id, "playlist:3");
    }
}
