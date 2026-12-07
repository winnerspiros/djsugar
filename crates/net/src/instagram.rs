//! The music library Instagram lays under its reels, asked as its site asks it: a search, the sounds the account
//! saved, each track's own sound and picture. All of it takes an account, signed in on Instagram's page in the app.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::http::{agent, net, read};
use crate::{Error, Hit, Result};

/// Signing in to Instagram: its page, the site, and the cookie that is the session.
pub const SIGN_IN: (&str, &str, &str) = ("https://www.instagram.com/accounts/login/", "www.instagram.com", "sessionid");
pub const LIKED: &str = "liked";
/// Where the music library answers: the site itself has none of it.
const API: &str = "https://i.instagram.com/api/v1";
/// Instagram's own site, as which it is asked.
const APP: &str = "936619743392459";
/// The phone browser the sign-in page is, as which the session was made.
const AGENT: &str = "Mozilla/5.0 (Linux; Android 14; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
/// Instagram's own app on a phone, which its music library may answer where it will not answer a browser.
const OWN_APP: &str = "567067343352427";
const OWN_AGENT: &str =
    "Instagram 361.0.0.46.88 Android (34/14; 480dpi; 1080x2340; samsung; SM-S918B; dm3q; qcom; en_US; 674675155)";
const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Default)]
pub struct Account {
    cookies: Mutex<String>,
    /// Where each track seen had its sound: the links run out, so they are asked again when they fail.
    sounds: Mutex<HashMap<String, String>>,
}

impl Account {
    fn held(&self) -> String {
        self.cookies.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn signed_in(&self) -> bool {
        !self.held().is_empty()
    }

    pub fn sign_out(&self) {
        self.restore("");
    }

    pub fn restore(&self, cookies: &str) {
        *self.cookies.lock().unwrap_or_else(PoisonError::into_inner) = cookies.trim().to_owned();
    }

    /// Takes the sign-in page's cookies; the account's name, where Instagram tells it.
    pub fn sign_in(&self, cookies: &str) -> Result<String> {
        if !cookies.split(';').any(|p| p.trim().strip_prefix("sessionid=").is_some_and(|id| !id.is_empty())) {
            return Err(Error::Refused("Instagram gave no session".into()));
        }
        self.restore(cookies);
        // The session is what was come for; the name is told only where Instagram cares to.
        let named = self.ask("accounts/current_user/?edit=true", None).ok();
        Ok(named.and_then(|v| v["user"]["username"].as_str().map(str::to_owned)).unwrap_or_default())
    }

    /// Asks `path` as the account, with `form` posted when there is one: as the browser the session was made
    /// in, and where that is turned away, as Instagram's own app.
    fn ask(&self, path: &str, form: Option<&[(&str, &str)]>) -> Result<Value> {
        match self.ask_as(AGENT, APP, path, form) {
            Err(Error::Refused(first)) if self.signed_in() => {
                self.ask_as(OWN_AGENT, OWN_APP, path, form).map_err(|second| match second {
                    Error::Refused(second) => Error::Refused(format!("{first}; as the app: {second}")),
                    other => other,
                })
            }
            answer => answer,
        }
    }

    fn ask_as(&self, agent_name: &str, app: &str, path: &str, form: Option<&[(&str, &str)]>) -> Result<Value> {
        let cookies = self.held();
        if cookies.is_empty() {
            return Err(Error::Refused("Sign in to Instagram to use its music".into()));
        }
        let csrf = cookies.split(';').find_map(|p| p.trim().strip_prefix("csrftoken=")).unwrap_or_default();
        let url = format!("{API}/{path}");
        let mid = cookies.split(';').find_map(|p| p.trim().strip_prefix("mid=")).unwrap_or_default();
        // What only the app's own requests carry is made only for them.
        let own = app == OWN_APP;
        let android = if own { format!("android-{}", &device().replace('-', "")[..16]) } else { String::new() };
        let user = cookies.split(';').find_map(|p| p.trim().strip_prefix("ds_user_id=")).unwrap_or_default();
        let session = cookies.split(';').find_map(|p| p.trim().strip_prefix("sessionid=")).unwrap_or_default();
        // The app carries its session as a token rather than cookies; the site's session makes one.
        let bearer = if own {
            let token =
                serde_json::json!({"ds_user_id": user, "sessionid": session, "should_use_header_over_cookies": true});
            format!("Bearer IGT:2:{}", crate::audiomack::base64(token.to_string().as_bytes()))
        } else {
            String::new()
        };
        let mut headers = vec![("User-Agent", agent_name), ("X-IG-App-ID", app), ("X-CSRFToken", csrf)];
        if app == OWN_APP {
            headers.extend([
                ("Authorization", bearer.as_str()),
                ("IG-U-DS-USER-ID", user),
                ("IG-INTENDED-USER-ID", user),
            ]);
        } else {
            headers.push(("Cookie", cookies.as_str()));
        }
        if app == OWN_APP {
            // What the app says of the phone it is on, without which its library gives no answer.
            headers.extend([
                ("X-IG-Device-ID", device()),
                ("X-IG-Android-ID", android.as_str()),
                ("X-IG-Capabilities", "3brTv10="),
                ("X-IG-Connection-Type", "WIFI"),
                ("X-IG-App-Locale", "en_US"),
                ("X-IG-Device-Locale", "en_US"),
                ("X-IG-WWW-Claim", "0"),
                ("X-MID", mid),
                ("Accept-Language", "en-US"),
            ]);
        } else {
            headers.extend([
                ("X-Requested-With", "XMLHttpRequest"),
                ("Referer", "https://www.instagram.com/"),
                ("Origin", "https://www.instagram.com"),
            ]);
        }
        let sent = match form {
            Some(form) => {
                let body: Vec<String> =
                    form.iter().map(|(k, v)| format!("{k}={}", crate::soundcloud::encode(v))).collect();
                let mut ask = agent().post(&url).header("Content-Type", "application/x-www-form-urlencoded");
                for (k, v) in headers {
                    ask = ask.header(k, v);
                }
                ask.config().timeout_global(Some(TIMEOUT)).build().send(body.join("&").as_str())
            }
            None => {
                let mut ask = agent().get(&url);
                for (k, v) in headers {
                    ask = ask.header(k, v);
                }
                ask.config().timeout_global(Some(TIMEOUT)).build().call()
            }
        };
        let told = |body: &str| {
            let v: Value = serde_json::from_str(body).unwrap_or_default();
            v["message"].as_str().filter(|m| !m.is_empty()).map(str::to_owned)
        };
        match read(sent)? {
            (200..=299, body) => {
                let v: Value = serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?;
                match v["status"].as_str() {
                    Some("fail") => Err(Error::Refused(format!("200 to {path}: {}", told(&body).unwrap_or_default()))),
                    _ => Ok(v),
                }
            }
            (s @ 400..=499, body) => {
                let why = told(&body).unwrap_or_default();
                Err(Error::Refused(format!("{s} to {path}: {why}")))
            }
            (s, _) => Err(Error::Status(s)),
        }
    }

    /// Reads the tracks in an answer, and keeps where their sounds are.
    fn read(&self, v: &Value) -> Vec<Hit> {
        let mut found = Vec::new();
        tracks(v, &mut found);
        let mut sounds = self.sounds.lock().unwrap_or_else(PoisonError::into_inner);
        let mut hits: Vec<Hit> = Vec::new();
        for (hit, sound) in found {
            if hits.iter().any(|h| h.id == hit.id) {
                continue;
            }
            if !sound.is_empty() {
                sounds.insert(hit.id.clone(), sound);
            }
            hits.push(hit);
        }
        hits
    }

    pub fn search(&self, query: &str, _more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let (search, browse) = (session(), session());
        let form = [
            ("from_typeahead", "false"),
            ("search_session_id", search.as_str()),
            ("product", "story_camera_music_overlay_post_capture"),
            ("q", query),
            ("_uuid", device()),
            ("browse_session_id", browse.as_str()),
        ];
        // The search the app makes now, and where that finds nothing or is turned away, the one it made before.
        let global = format!(
            "music/audio_global_search/?query={}&browse_session_id={}&search_session_id={}",
            crate::soundcloud::encode(query),
            browse,
            search
        );
        let first = self.ask(&global, None).map(|v| self.read(&v));
        match first {
            Ok(hits) if !hits.is_empty() => Ok((hits, None)),
            first => match self.ask("music/search_v2/", Some(&form)) {
                Ok(v) => Ok((self.read(&v), None)),
                Err(e) => first.map(|h| (h, None)).map_err(|f| match (f, e) {
                    (Error::Refused(f), Error::Refused(e)) => Error::Refused(format!("{f}; then {e}")),
                    (_, e) => e,
                }),
            },
        }
    }

    /// The sounds the account saved.
    pub fn list(&self, _list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let mut form = vec![("_uuid", device()), ("product", "story_camera_music_overlay_post_capture")];
        if let Some(from) = more {
            form.push(("max_id", from));
        }
        let v = self.ask("music/playlist/bookmarked/", Some(&form))?;
        let next = v["page_info"]["next_max_id"].as_str().filter(|n| !n.is_empty()).map(str::to_owned);
        Ok((self.read(&v), next))
    }

    /// Downloads the track's own sound.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Refused("Not an Instagram track".into()));
        }
        let to = dir.join(format!("ig-{id}.m4a"));
        if to.is_file() {
            return Ok(to);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let known = || self.sounds.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned();
        let get = |url: &str| crate::http::download(url, &[("User-Agent", AGENT)], &to, None, 4, progress);
        if let Some(url) = known()
            && get(&url).is_ok()
        {
            return Ok(to);
        }
        let form = [("audio_cluster_id", id), ("original_sound_audio_asset_id", id)];
        self.read(&self.ask("clips/music/", Some(&form))?);
        let url = known().ok_or(Error::Parse("no stream"))?;
        get(&url).map(|_| to)
    }
}

/// The name this phone goes by for as long as the app runs.
fn device() -> &'static str {
    static DEVICE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DEVICE.get_or_init(session)
}

/// A name for one round of asking, as the site makes them.
fn session() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let (a, b) = (now as u64, (now >> 64) as u64 ^ COUNT.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed));
    let mixed = a.rotate_left(17) ^ b.wrapping_mul(0xff51_afd7_ed55_8ccd);
    format!(
        "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
        a as u32,
        (a >> 32) as u16,
        mixed as u16 & 0xfff,
        (mixed >> 16) as u16 & 0xfff,
        mixed >> 16 & 0xffff_ffff_ffff
    )
}

/// Every track anywhere in an answer, with where its sound is: the answers nest them differently.
fn tracks(v: &Value, out: &mut Vec<(Hit, String)>) {
    match v {
        Value::Object(o) => {
            let id = [&v["audio_cluster_id"], &v["audio_asset_id"], &v["id"]]
                .into_iter()
                .find_map(|i| i.as_str().map(str::to_owned).or_else(|| i.as_u64().map(|n| n.to_string())));
            if let (Some(id), Some(title), true) = (id, v["title"].as_str(), o.contains_key("duration_in_ms")) {
                let sound = [&v["progressive_download_url"], &v["fast_start_progressive_download_url"]]
                    .into_iter()
                    .find_map(|u| u.as_str().filter(|u| u.starts_with("https://")));
                let art =
                    [&v["cover_artwork_uri"], &v["cover_artwork_thumbnail_uri"]].into_iter().find_map(Value::as_str);
                let hit = Hit {
                    id,
                    title: title.to_owned(),
                    artist: v["display_artist"].as_str().unwrap_or_default().to_owned(),
                    seconds: (v["duration_in_ms"].as_u64().unwrap_or(0) / 1000) as u32,
                    art: art.unwrap_or_default().to_owned(),
                };
                out.push((hit, sound.unwrap_or_default().to_owned()));
                return;
            }
            o.values().for_each(|inner| tracks(inner, out));
        }
        Value::Array(a) => a.iter().for_each(|inner| tracks(inner, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_tracks_wherever_they_lie() {
        let track = json!({"audio_cluster_id": "77", "id": "9", "title": "N", "display_artist": "A",
            "duration_in_ms": 201_900, "cover_artwork_uri": "https://x/c.jpg",
            "progressive_download_url": "https://x/s.m4a"});
        let v = json!({"items": [{"track": track}, {"metadata": {"music_info": {"music_asset_info": track}}}],
            "user": {"id": "1", "title": "not a track"}});
        let account = Account::default();
        let hits = account.read(&v);
        assert_eq!(hits.len(), 1, "the same track twice is one");
        assert_eq!((hits[0].id.as_str(), hits[0].seconds, hits[0].art.as_str()), ("77", 201, "https://x/c.jpg"));
        assert_eq!(account.sounds.lock().unwrap().get("77").map(String::as_str), Some("https://x/s.m4a"));
        let (a, b) = (session(), session());
        assert!(a != b && a.len() == 36 && a.split('-').count() == 5, "{a}");
    }

    #[test]
    fn unsigned_it_asks_nothing() {
        assert!(matches!(Account::default().search("x", None), Err(Error::Refused(_))));
    }
}
