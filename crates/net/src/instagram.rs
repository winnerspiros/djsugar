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

/// Instagram asked the app's way of asking to prove the account: not asked that way again, by any of the app's
/// handles on the account, until signed in anew.
static CHALLENGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
        // Signed in anew, the account may have passed Instagram's check: asked the app's way again.
        CHALLENGED.store(false, Ordering::Relaxed);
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
            Err(Error::Refused(first)) if self.signed_in() && !CHALLENGED.load(Ordering::Relaxed) => {
                self.ask_as(OWN_AGENT, OWN_APP, path, form).map_err(|second| match second {
                    Error::Refused(second) => {
                        // A checkpoint is passed only on Instagram's own page: asking again only adds to it.
                        if second.contains("challenge_required") && !CHALLENGED.swap(true, Ordering::Relaxed) {
                            crate::note(
                                "instagram: it asks the account to confirm itself, so it is asked only as the site \
                                 until signed in again on its page",
                            );
                        }
                        Error::Refused(format!("{first}; as the app: {second}"))
                    }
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
        self.found(query).map(|v| (self.read(&v), None))
    }

    /// Instagram's answer to a search of its music: the search the app makes now, and where that finds nothing or
    /// is turned away, the one it made before. Both are needed: each is refused by some accounts the other answers.
    fn found(&self, query: &str) -> Result<Value> {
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
        let first = self.ask(&global, None);
        let any = |v: &Value| {
            let mut found = Vec::new();
            tracks(v, &mut found);
            !found.is_empty()
        };
        match first {
            Ok(v) if any(&v) => Ok(v),
            first => match self.ask("music/search_v2/", Some(&form)) {
                Ok(v) => Ok(v),
                Err(e) => first.map_err(|f| match (f, e) {
                    (Error::Refused(f), Error::Refused(e)) => Error::Refused(format!("{f}; then {e}")),
                    (_, e) => e,
                }),
            },
        }
    }

    /// The timed lines Instagram shows under a song, as LRC: the track of this name that runs as long, to three
    /// seconds, with its lyrics where the search carried them and else asked for by the track. None where no such
    /// track or no lyrics; refused without an account.
    pub fn timed_words(&self, artist: &str, title: &str, seconds: f64) -> Result<Option<String>> {
        let answer = self.found(format!("{artist} {title}").trim())?;
        let Some(track) = same_track(&answer, title, seconds) else { return Ok(None) };
        if let Some(lrc) = phrases(&track["lyrics"]) {
            return Ok(Some(lrc));
        }
        if track["has_lyrics"].as_bool() == Some(false) {
            return Ok(None);
        }
        let ids = [&track["id"], &track["audio_asset_id"]]
            .into_iter()
            .filter_map(|i| i.as_str().map(str::to_owned).or_else(|| i.as_u64().map(|n| n.to_string())));
        for id in ids.filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())) {
            if let Some(lrc) = phrases(&self.ask(&format!("music/track/{id}/lyrics/"), None)?["lyrics"]) {
                return Ok(Some(lrc));
            }
        }
        Ok(None)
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

/// The track in an answer named `title` (folded, either holding the other) that runs `seconds`, to three.
fn same_track(v: &Value, title: &str, seconds: f64) -> Option<Value> {
    let fold = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let want = fold(title);
    let long = seconds.round() as u64;
    let mut found = None;
    /// Walks every object of an answer, not into those `f` says are a track.
    fn each(v: &Value, f: &mut dyn FnMut(&Value) -> bool) {
        if f(v) {
            return;
        }
        match v {
            Value::Object(o) => o.values().for_each(|inner| each(inner, f)),
            Value::Array(a) => a.iter().for_each(|inner| each(inner, f)),
            _ => {}
        }
    }
    each(v, &mut |v| {
        let (Some(t), Some(ms)) = (v["title"].as_str(), v["duration_in_ms"].as_u64()) else { return false };
        let t = fold(t);
        let named = !t.is_empty() && !want.is_empty() && (t.contains(&want) || want.contains(&t));
        if named && long > 0 && (ms / 1000).abs_diff(long) <= 3 && found.is_none() {
            found = Some(v.clone());
        }
        true
    });
    found
}

/// Instagram's lyric phrases (`{"phrases": [{"phrase", "start_time_in_ms"}]}`) as LRC lines; None for none.
fn phrases(lyrics: &Value) -> Option<String> {
    let lines: Vec<String> = lyrics["phrases"]
        .as_array()?
        .iter()
        .filter_map(|p| {
            let (text, ms) = (p["phrase"].as_str()?.trim(), p["start_time_in_ms"].as_u64()?);
            Some(format!("[{:02}:{:02}.{:02}]{text}", ms / 60_000, ms / 1000 % 60, ms % 1000 / 10))
        })
        .collect();
    (lines.iter().filter(|l| !l.ends_with(']')).count() >= 2).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_timed_phrases_of_the_track_that_runs_as_long() {
        // Cut from the shape the app's search gives: a track with its lyrics inline, and one of another length.
        let v = json!({"items": [
            {"track": {"id": "1", "title": "Levitating", "duration_in_ms": 120_000, "has_lyrics": true}},
            {"track": {"id": "756771613246540", "title": "Levitating", "display_artist": "Dua Lipa",
                "duration_in_ms": 203_064, "has_lyrics": true, "lyrics": {"phrases": [
                    {"phrase": "If you wanna run away with me", "start_time_in_ms": 61_250, "end_time_in_ms": 63_000},
                    {"phrase": "I know a galaxy", "start_time_in_ms": 63_100, "end_time_in_ms": 64_000}]}}}]});
        let track = same_track(&v, "Levitating (feat. DaBaby)", 203.4).expect("the one as long");
        assert_eq!(track["id"], "756771613246540");
        assert_eq!(
            phrases(&track["lyrics"]).as_deref(),
            Some("[01:01.25]If you wanna run away with me\n[01:03.10]I know a galaxy")
        );
        assert!(same_track(&v, "Physical", 203.0).is_none(), "another name is another song");
        assert!(phrases(&json!({"phrases": []})).is_none());
    }

    #[test]
    fn timed_words_take_an_account() {
        assert!(matches!(Account::default().timed_words("a", "b", 200.0), Err(Error::Refused(_))));
    }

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
