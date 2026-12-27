//! Deezer: lyrics without an account. A search by artist and title, the hit of the track's length, then that song's
//! lyrics: timed word by word where Deezer has them so, else by line, else the plain words.

use crate::worded::stamp;
use std::fmt::Write as _;
use std::time::Duration;

use serde_json::{Value, json};

use crate::http::{agent, read};
use crate::{Error, Heard, Hit, Played, Result};

const SEARCH: &str = "https://api.deezer.com/search";
/// Hands out the pass a visitor reads lyrics with.
const VISITOR: &str = "https://auth.deezer.com/login/anonymous?jo=p&rto=c&i=c";
const LYRICS: &str = "https://pipe.deezer.com/api";
const ASKED: &str = "query($id:String!){track(trackId:$id){lyrics{text synchronizedLines{milliseconds line} \
                     synchronizedWordByWordLines{words{start end word}}}}}";
/// Seconds a hit's length may differ from the track's and still count.
const SLACK: f64 = 4.0;
const TIMEOUT: Duration = Duration::from_secs(12);

fn json_of(sent: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value> {
    match read(sent)? {
        (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
        (s, _) => Err(Error::Status(s)),
    }
}

fn get(url: &str) -> Result<Value> {
    json_of(
        agent()
            .get(url)
            .config()
            .timeout_connect(Some(crate::REACH_LYRICS))
            .timeout_global(Some(TIMEOUT))
            .build()
            .call(),
    )
}

/// What Deezer has of a song's lyrics, the finest timing first.
fn lrc(lyrics: &Value) -> Option<String> {
    let mut out = String::new();
    for l in lyrics["synchronizedWordByWordLines"].as_array().into_iter().flatten() {
        let words: Vec<(u64, u64, &str)> = l["words"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| Some((w["start"].as_u64()?, w["end"].as_u64()?, w["word"].as_str()?)))
            .collect();
        let (Some(first), Some(last)) = (words.first(), words.last()) else { continue };
        stamp(&mut out, '[', first.0, ']');
        for (at, _, word) in &words {
            stamp(&mut out, '<', *at, '>');
            out.push_str(word);
            out.push(' ');
        }
        stamp(&mut out, '<', last.1, '>');
        out.push('\n');
    }
    if out.is_empty() {
        for l in lyrics["synchronizedLines"].as_array().into_iter().flatten() {
            if let (Some(at), Some(line)) = (l["milliseconds"].as_u64(), l["line"].as_str()) {
                stamp(&mut out, '[', at, ']');
                out.push_str(line.trim());
                out.push('\n');
            }
        }
    }
    if out.is_empty() {
        out = lyrics["text"].as_str().unwrap_or_default().replace('\r', "");
    }
    let out = out.trim().to_string();
    (!out.is_empty()).then_some(out)
}

/// The found song of the track's length, any length when `seconds` is 0.
fn pick(found: &Value, seconds: f64) -> Option<u64> {
    let fits = |h: &&Value| seconds <= 0.0 || h["duration"].as_f64().is_some_and(|s| (s - seconds).abs() <= SLACK);
    found["data"].as_array()?.iter().find(fits)?["id"].as_u64()
}

/// A track's lyrics, timed where Deezer has them timed; None when it has none.
pub fn find(artist: &str, title: &str, seconds: f64) -> Result<Option<String>> {
    if artist.trim().is_empty() || title.trim().is_empty() {
        return Ok(None);
    }
    let q = crate::soundcloud::encode(&format!("artist:\"{}\" track:\"{}\"", artist.trim(), title.trim()));
    let Some(id) = pick(&get(&format!("{SEARCH}?q={q}&limit=5"))?, seconds) else { return Ok(None) };
    let pass = get(VISITOR)?["jwt"].as_str().ok_or(Error::Parse("no pass"))?.to_string();
    let asked = json!({"query": ASKED, "variables": {"id": id.to_string()}}).to_string();
    let call = agent()
        .post(LYRICS)
        .header("Authorization", &format!("Bearer {pass}"))
        // The lyrics service leaves a caller that does not say who it is waiting.
        .header("User-Agent", crate::pages::OURS)
        .header("Content-Type", "application/json")
        .config()
        .timeout_connect(Some(crate::REACH_LYRICS))
        .timeout_global(Some(TIMEOUT))
        .build();
    Ok(lrc(&json_of(call.send(asked))?["data"]["track"]["lyrics"]))
}

/// Signing in to Deezer: its page, the site, and the cookie that is the account.
pub const SIGN_IN: (&str, &str, &str) = ("https://www.deezer.com/login", "www.deezer.com", "arl");
/// The account's lists among hits: a playlist's ID starts with [`LIST`], a track's is bare.
pub const LIST: &str = "playlist:";
pub const LIKED: &str = "liked";
pub const LISTS: &str = "playlists";
const GW: &str = "https://www.deezer.com/ajax/gw-light.php";
/// Tracks asked for at a time.
const PAGE: usize = 100;

/// A Deezer account, signed in by its `arl` cookie: the songs it loves and its playlists.
#[derive(Debug, Default)]
pub struct Account {
    /// The `arl` cookie, the session's, and the token asked along with each call.
    pass: std::sync::Mutex<(String, String, String)>,
    name: std::sync::Mutex<(u64, String)>,
}

impl Account {
    pub fn signed_in(&self) -> bool {
        !self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0.is_empty()
    }

    pub fn sign_out(&self) {
        *self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Default::default();
    }

    /// Takes a cookie kept from an earlier sign-in, unchecked: the first list asked checks it.
    pub fn restore(&self, arl: &str) {
        self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0 = arl.trim().to_owned();
    }

    /// Takes the account's cookie; its name when Deezer knows it.
    pub fn sign_in(&self, arl: &str) -> Result<String> {
        *self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            (arl.trim().to_owned(), String::new(), String::new());
        match self.user() {
            Ok(n) => Ok(n),
            Err(e) => {
                self.sign_out();
                Err(e)
            }
        }
    }

    /// Who is signed in; renews the session and its token.
    fn user(&self) -> Result<String> {
        let v = self.call("deezer.getUserData", json!({}), false)?;
        let user = &v["results"]["USER"];
        let id = user["USER_ID"].as_u64().or_else(|| user["USER_ID"].as_str()?.parse().ok()).unwrap_or(0);
        if id == 0 {
            return Err(Error::Refused("Deezer did not accept the sign-in. Sign in again".into()));
        }
        let name = user["BLOG_NAME"].as_str().unwrap_or_default().to_owned();
        self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner).2 =
            v["results"]["checkForm"].as_str().unwrap_or_default().to_owned();
        *self.name.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (id, name.clone());
        Ok(name)
    }

    fn call(&self, method: &str, body: Value, tokened: bool) -> Result<Value> {
        let v = self.once(method, &body, tokened)?;
        // A token that ran out is renewed, once.
        if tokened && v["error"].get("VALID_TOKEN_REQUIRED").is_some() {
            self.user()?;
            return self.once(method, &body, true);
        }
        Ok(v)
    }

    fn once(&self, method: &str, body: &Value, tokened: bool) -> Result<Value> {
        if tokened && self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner).2.is_empty() {
            self.user()?;
        }
        let (arl, sid, token) = self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let token = if tokened { token } else { String::new() };
        let url = format!("{GW}?method={method}&input=3&api_version=1.0&api_token={token}");
        let mut cookie = format!("arl={arl}");
        if !sid.is_empty() {
            let _ = write!(cookie, "; sid={sid}");
        }
        let sent = agent()
            .post(&url)
            .header("Cookie", &cookie)
            .config()
            .timeout_connect(Some(crate::REACH_LYRICS))
            .timeout_global(Some(TIMEOUT))
            .build()
            .send_json(body);
        if let Ok(r) = &sent
            && let Some(sid) = r
                .headers()
                .get_all("set-cookie")
                .iter()
                .filter_map(|h| h.to_str().ok())
                .find_map(|c| c.strip_prefix("sid=").map(|v| v.split(';').next().unwrap_or_default().to_owned()))
        {
            self.pass.lock().unwrap_or_else(std::sync::PoisonError::into_inner).1 = sid;
        }
        json_of(sent)
    }

    /// The account's history for Flow: its last plays with their times, its loved songs, its Flow and the
    /// artists it follows, a page of each.
    pub fn history(&self) -> Result<Vec<Played>> {
        let user = self.user_id()?;
        let song = |t: &Value, at: u64, how: Heard| {
            track(t).map(|h| Played {
                artist: h.artist,
                title: h.title,
                isrc: field(t, "ISRC"),
                seconds: h.seconds,
                at,
                how,
            })
        };
        let data = |v: &Value| v["results"]["data"].as_array().cloned().unwrap_or_default();
        let mut out = Vec::new();
        let heard = self.call("user.getSongsHistory", json!({"nb": 100, "start": 0}), true)?;
        for t in data(&heard) {
            let at = field(&t, "TS").parse().unwrap_or(0);
            out.extend(song(&t, at, Heard::Played));
        }
        let loved = json!({"user_id": user.to_string(), "tab": "loved", "nb": PAGE, "start": 0});
        let v = self.call("deezer.pageProfile", loved, true).unwrap_or_default();
        for t in v["results"]["TAB"]["loved"]["data"].as_array().into_iter().flatten() {
            out.extend(song(t, field(t, "DATE_FAVORITE").parse().unwrap_or(0), Heard::Liked));
        }
        let flow = self.call("radio.getUserRadio", json!({"user_id": user.to_string()}), true).unwrap_or_default();
        out.extend(data(&flow).iter().filter_map(|t| song(t, 0, Heard::Top)));
        let artists = json!({"user_id": user.to_string(), "tab": "artists", "nb": 50, "start": 0});
        let v = self.call("deezer.pageProfile", artists, true).unwrap_or_default();
        for a in v["results"]["TAB"]["artists"]["data"].as_array().into_iter().flatten() {
            let artist = field(a, "ART_NAME");
            if !artist.is_empty() {
                out.push(Played {
                    artist,
                    title: String::new(),
                    isrc: String::new(),
                    seconds: 0,
                    at: 0,
                    how: Heard::Top,
                });
            }
        }
        Ok(out)
    }

    fn user_id(&self) -> Result<u64> {
        let user = self.name.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0;
        if user != 0 {
            return Ok(user);
        }
        self.user()?;
        Ok(self.name.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0)
    }

    /// A page of the songs loved, the playlists, or one playlist; `more` is how many were given already.
    pub fn list(&self, list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let start: usize = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let user = self.name.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0;
        let user = if user == 0 {
            self.user()?;
            self.name.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0
        } else {
            user
        };
        let (v, path) = if let Some(id) = list.strip_prefix(LIST) {
            let body = json!({"playlist_id": id, "lang": "en", "nb": PAGE, "start": start, "tab": 0, "tags": true, "header": true});
            (self.call("deezer.pagePlaylist", body, true)?, ["results", "SONGS"])
        } else {
            let tab = if list == LISTS { "playlists" } else { "loved" };
            let body = json!({"user_id": user.to_string(), "tab": tab, "nb": PAGE, "start": start});
            (self.call("deezer.pageProfile", body, true)?, ["results", "TAB"])
        };
        let mut part = &v[path[0]][path[1]];
        if list == LISTS {
            part = &part["playlists"];
        } else if !list.starts_with(LIST) {
            part = &part["loved"];
        }
        let all = part["data"].as_array().map_or(&[][..], Vec::as_slice);
        let hits: Vec<Hit> = all.iter().filter_map(if list == LISTS { playlist } else { track }).collect();
        let total = part["total"].as_u64().unwrap_or(0) as usize;
        let given = start + all.len();
        Ok((hits, (!all.is_empty() && given < total).then(|| given.to_string())))
    }
}

fn field(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn cover(kind: &str, md5: &str) -> String {
    if md5.is_empty() {
        String::new()
    } else {
        format!("https://e-cdns-images.dzcdn.net/images/{kind}/{md5}/500x500-000000-80-0-0.jpg")
    }
}

/// The tempo Deezer's catalogue gave with each track row, by its ID: known before a song is fetched.
static TEMPOS: std::sync::Mutex<Option<std::collections::HashMap<String, f32>>> = std::sync::Mutex::new(None);

/// Keeps a track row's catalogue tempo, where it gave one in range.
pub(crate) fn note_tempo(id: &str, bpm: f64) {
    if id.is_empty() || !(20.0..=400.0).contains(&bpm) {
        return;
    }
    let mut t = TEMPOS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let t = t.get_or_insert_with(Default::default);
    if t.len() < 20_000 {
        t.insert(id.to_owned(), bpm as f32);
    }
}

/// The tempo Deezer's catalogue gave with track `id`'s row.
pub fn tempo_of(id: &str) -> Option<f32> {
    TEMPOS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()?.get(id).copied()
}

fn track(t: &Value) -> Option<Hit> {
    let id = field(t, "SNG_ID");
    note_tempo(&id, field(t, "BPM").parse().unwrap_or(0.0));
    (!id.is_empty()).then(|| Hit {
        title: [field(t, "SNG_TITLE"), field(t, "VERSION")].join(" ").trim().to_owned(),
        artist: field(t, "ART_NAME"),
        seconds: field(t, "DURATION").parse().unwrap_or(0),
        art: cover("cover", &field(t, "ALB_PICTURE")),
        isrc: crate::code(Some(&field(t, "ISRC"))),
        id,
    })
}

fn playlist(p: &Value) -> Option<Hit> {
    let id = field(p, "PLAYLIST_ID");
    (!id.is_empty()).then(|| Hit {
        id: format!("{LIST}{id}"),
        title: field(p, "TITLE"),
        artist: format!("{} tracks", field(p, "NB_SONG")),
        seconds: 0,
        art: cover("playlist", &field(p, "PLAYLIST_PICTURE")),
        isrc: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_account_lists() {
        let t = json!({"SNG_ID": "42", "SNG_TITLE": "T", "VERSION": "(Live)", "ART_NAME": "A", "DURATION": "201",
            "ALB_PICTURE": "ab"});
        let h = track(&t).unwrap();
        assert_eq!((h.id.as_str(), h.title.as_str(), h.seconds), ("42", "T (Live)", 201));
        assert!(h.art.contains("/cover/ab/"));
        let p = playlist(&json!({"PLAYLIST_ID": 7, "TITLE": "P", "NB_SONG": 12})).unwrap();
        assert_eq!((p.id.as_str(), p.artist.as_str()), ("playlist:7", "12 tracks"));
        assert!(track(&json!({})).is_none());
    }

    #[test]
    fn writes_the_finest_timing_it_is_given() {
        let lines = json!([{"milliseconds": 30350, "line": " One more time "}]);
        let words = json!([{"words": [{"start": 30362, "end": 30662, "word": "One"}, {"start": 30812, "end": 31837, "word": "more"}]}]);
        let all = json!({"text": "One more time", "synchronizedLines": lines, "synchronizedWordByWordLines": words});
        assert_eq!(lrc(&all).unwrap(), "[00:30.36]<00:30.36>One <00:30.81>more <00:31.83>");
        let lined = json!({"text": "One more time", "synchronizedLines": lines, "synchronizedWordByWordLines": null});
        assert_eq!(lrc(&lined).unwrap(), "[00:30.35]One more time");
        assert_eq!(lrc(&json!({"text": "One\r\nmore"})).unwrap(), "One\nmore");
        assert_eq!(lrc(&Value::Null), None);
        let found = json!({"data": [{"id": 1, "duration": 235}, {"id": 2, "duration": 320}]});
        assert_eq!((pick(&found, 321.0), pick(&found, 0.0), pick(&found, 100.0)), (Some(2), Some(1), None));
    }

    #[test]
    #[ignore = "network"]
    fn live_lookup() {
        let l = find("Daft Punk", "One More Time", 320.0).unwrap().unwrap();
        assert!(l.contains(">One <") && l.contains(">more <"), "{l}");
        assert!(find("Daft Punk", "One More Time", 100.0).unwrap().is_none());
    }
}
