//! A TIDAL account through its open API: signed in in the browser (OAuth with PKCE, answered on this machine),
//! then the tracks it keeps, its playlists and its own search; a subscriber's account streams whole tracks to
//! keep on disk. Signed out, the catalogue is Deezer's and the sound of a track its match elsewhere.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use sha2::Digest;

use crate::http::{agent, net, read};
use crate::{Error, Hit, Result};

/// DJ Sugar's app at developer.tidal.com, with [`REDIRECT`] among its redirects.
const CLIENT: &str = "1ZmaImY1cn8F8M7o";
const PORT: u16 = 5589;
pub const REDIRECT: &str = "http://127.0.0.1:5589/tidal";
const SCOPES: &str = "user.read playlists.read collection.read playback";
const LOGIN: &str = "https://login.tidal.com/authorize";
const TOKEN: &str = "https://auth.tidal.com/v1/oauth2/token";
const API: &str = "https://openapi.tidal.com/v2";
/// The player's own API: the search and the playback answers the open API does not give.
const PLAY: &str = "https://api.tidal.com/v1";
/// The manifest kind holding one whole file; the DASH kind holds many parts and is left to a lower quality.
const BTS: &str = "application/vnd.tidal.bts";
/// How many rows a search page holds.
const PAGE: u32 = 25;
pub const LIST: &str = "playlist:";
pub const LIKED: &str = "liked";
pub const LISTS: &str = "playlists";
/// How long the browser is given to sign in.
const WAIT: Duration = Duration::from_secs(300);
const TIMEOUT: Duration = Duration::from_secs(12);
/// Tracks looked up at once.
const BATCH: usize = 20;

#[derive(Debug, Default)]
pub struct Account {
    /// The refresh token, the access token with when it runs out, and the account's country.
    pass: Mutex<(String, String, Option<Instant>, String)>,
}

impl Account {
    fn lock(&self) -> std::sync::MutexGuard<'_, (String, String, Option<Instant>, String)> {
        self.pass.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn signed_in(&self) -> bool {
        !self.lock().0.is_empty()
    }

    pub fn sign_out(&self) {
        *self.lock() = Default::default();
    }

    /// The refresh token and the account's country to keep for the next start.
    pub fn kept(&self) -> String {
        let p = self.lock();
        if p.3.is_empty() { p.0.clone() } else { format!("{}\n{}", p.0, p.3) }
    }

    pub fn restore(&self, saved: &str) {
        let (refresh, country) = match saved.split_once('\n') {
            Some((r, c)) => (r, c),
            None => (saved, ""),
        };
        let mut p = self.lock();
        p.0 = refresh.trim().to_owned();
        p.3 = country.trim().to_owned();
    }

    /// Signs in through the browser `open` shows the page in; the account's name.
    pub fn sign_in(&self, open: impl FnOnce(&str)) -> Result<String> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| Error::Network(e.to_string()))?;
        let verifier = random(48);
        let state = random(12);
        let challenge = crate::botguard::b64_url(&sha2::Sha256::digest(verifier.as_bytes())[..]);
        let q = [
            ("client_id", CLIENT),
            ("response_type", "code"),
            ("redirect_uri", REDIRECT),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("scope", SCOPES),
            ("state", &state),
        ];
        open(&format!("{LOGIN}?{}", form(&q)));
        let code = wait_for_code(&listener, &state)?;
        self.token(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", REDIRECT),
            ("client_id", CLIENT),
            ("code_verifier", &verifier),
        ])?;
        let me = self.get(&format!("{API}/users/me"))?;
        let a = &me["data"]["attributes"];
        self.lock().3 = a["country"].as_str().unwrap_or_default().to_owned();
        Ok(["firstName", "username"].iter().find_map(|k| a[k].as_str().filter(|s| !s.is_empty())).unwrap_or("").into())
    }

    fn token(&self, q: &[(&str, &str)]) -> Result<()> {
        let sent = agent()
            .post(TOKEN)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .send(form(q));
        let v: Value = match read(sent)? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?,
            (400 | 401, _) => return Err(Error::Refused("TIDAL signed you out. Sign in again".into())),
            (s, _) => return Err(Error::Status(s)),
        };
        let access = v["access_token"].as_str().ok_or(Error::Parse("no token"))?.to_owned();
        let life = Duration::from_secs(v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60));
        let mut p = self.lock();
        if let Some(r) = v["refresh_token"].as_str() {
            p.0 = r.to_owned();
        }
        p.1 = access;
        p.2 = Some(Instant::now() + life);
        Ok(())
    }

    /// A GET on the open API with the account's pass; the JSON:API kind of answer.
    fn get(&self, url: &str) -> Result<Value> {
        self.authed(url, &[("Accept", "application/vnd.api+json")])
    }

    /// A GET on the player's own API, which names the client and answers plain JSON.
    fn api(&self, url: &str) -> Result<Value> {
        self.authed(url, &[("Accept", "application/json"), ("X-Tidal-Token", CLIENT)])
    }

    fn authed(&self, url: &str, headers: &[(&str, &str)]) -> Result<Value> {
        let fresh = self.lock().2.is_some_and(|t| Instant::now() < t);
        if !fresh {
            let refresh = self.lock().0.clone();
            self.token(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", CLIENT)])?;
            // An account kept before its country was: asked for once here, kept from then on. The want is
            // a bool of its own: the lock must not be held across the ask, which locks again.
            let wants_country = self.lock().3.is_empty();
            if wants_country && let Ok(me) = self.get(&format!("{API}/users/me")) {
                self.lock().3 = me["data"]["attributes"]["country"].as_str().unwrap_or_default().to_owned();
            }
        }
        let access = self.lock().1.clone();
        let mut req = agent().get(url).header("Authorization", &format!("Bearer {access}"));
        for &(k, v) in headers {
            req = req.header(k, v);
        }
        let sent = req.config().timeout_global(Some(TIMEOUT)).build().call();
        match read(sent)? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
            (401, _) => Err(Error::Refused("TIDAL signed you out. Sign in again".into())),
            (s, _) => Err(Error::Status(s)),
        }
    }

    /// A page of the kept tracks, the playlists, or one playlist; `more` is the next page's address.
    pub fn list(&self, list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let url = match (more, list.strip_prefix(LIST)) {
            (Some(next), _) => absolute(next),
            (None, Some(id)) => format!("{API}/playlists/{id}/relationships/items"),
            (None, None) if list == LISTS => format!("{API}/playlists?filter%5Bowners.id%5D=me"),
            (None, None) => format!("{API}/userCollectionTracks/me/relationships/items"),
        };
        let v = self.get(&url)?;
        let next = v["links"]["next"].as_str().map(str::to_owned);
        let data = v["data"].as_array().map_or(&[][..], Vec::as_slice);
        if list == LISTS {
            return Ok((data.iter().filter_map(playlist).collect(), next));
        }
        let ids: Vec<&str> = data.iter().filter(|i| i["type"] == "tracks").filter_map(|i| i["id"].as_str()).collect();
        let mut hits = Vec::new();
        for batch in ids.chunks(BATCH) {
            let mut url = format!("{API}/tracks?include=artists");
            for id in batch {
                url.push_str("&filter%5Bid%5D=");
                url.push_str(id);
            }
            let mut found = tracks(&self.get(&url)?);
            // In the order of the list, not of the answer.
            for id in batch {
                if let Some(i) = found.iter().position(|h| h.id == *id) {
                    hits.push(found.swap_remove(i));
                }
            }
        }
        Ok((hits, next))
    }

    /// A page of TIDAL's own search, whose rows are TIDAL's own ids: what a signed-in account can stream.
    pub fn search(&self, q: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let from: u32 = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let mut url = format!("{PLAY}/search?query={}&limit={PAGE}&offset={from}", crate::soundcloud::encode(q));
        let cc = self.lock().3.clone();
        if !cc.is_empty() {
            url.push_str("&countryCode=");
            url.push_str(&cc);
        }
        let v = self.api(&url)?;
        let found = &v["tracks"];
        let hits = found["items"].as_array().map_or(&[][..], Vec::as_slice).iter().filter_map(hit).collect();
        let total = found["totalNumberOfItems"].as_u64().unwrap_or(0);
        let more = (u64::from(from) + u64::from(PAGE) < total).then(|| (from + PAGE).to_string());
        Ok((hits, more))
    }

    /// The account's own file for a track, kept on disk: the whole song as the subscription streams it.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Refused("Not a TIDAL track".into()));
        }
        for ext in ["flac", "m4a"] {
            let f = dir.join(format!("tidal{id}.{ext}"));
            if f.is_file() {
                return Ok(f);
            }
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let (url, ext) = self.stream(id)?;
        let to = dir.join(format!("tidal{id}.{ext}"));
        crate::http::download(&url, &[], &to, None, 4, progress).map(|_| to)
    }

    /// The address of a track's own sound and the kind of file it is: the best quality the account streams as
    /// one whole file; a quality served only in parts is left for the next lower one.
    fn stream(&self, id: &str) -> Result<(String, &'static str)> {
        let cc = self.lock().3.clone();
        let mut last = Error::Refused("TIDAL would not stream this track to your account".into());
        for quality in ["LOSSLESS", "HIGH"] {
            let mut url = format!(
                "{PLAY}/tracks/{id}/playbackinfopostpaywall/v4?audioquality={quality}\
                 &playbackmode=STREAM&assetpresentation=FULL&prefetch=false"
            );
            if !cc.is_empty() {
                url.push_str("&countryCode=");
                url.push_str(&cc);
            }
            match self.api(&url).and_then(|v| manifest(id, &v)) {
                Ok(found) => return Ok(found),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// The whole file a playback answer names: a BTS manifest holds one address in base64'd JSON; an answer about
/// another track, or a manifest of many parts, is refused so the next lower quality is tried.
fn manifest(id: &str, v: &Value) -> Result<(String, &'static str)> {
    if v["trackId"].as_u64().is_some_and(|t| t.to_string() != id) {
        return Err(Error::Refused("TIDAL answered another track".into()));
    }
    if v["manifestMimeType"].as_str() != Some(BTS) {
        return Err(Error::Parse("no whole-file manifest"));
    }
    let b64 = v["manifest"].as_str().ok_or(Error::Parse("no manifest"))?;
    let bytes = crate::botguard::b64_decode(b64).ok_or(Error::Parse("a manifest that is not base64"))?;
    let text = String::from_utf8(bytes).map_err(|_| Error::Parse("a manifest that is not text"))?;
    let m: Value = serde_json::from_str(&text).map_err(|_| Error::Parse("a manifest that is not JSON"))?;
    let mime = m["mimeType"].as_str().unwrap_or_default();
    let ext = match mime {
        _ if mime.contains("flac") => "flac",
        _ if mime.contains("mp4") || mime.contains("m4a") || mime.contains("aac") => "m4a",
        _ => return Err(Error::Parse("a kind of sound that can not be kept")),
    };
    let url = m["urls"][0].as_str().filter(|u| !u.is_empty()).ok_or(Error::Parse("no address in the manifest"))?;
    Ok((url.to_owned(), ext))
}

/// One row of a search answer: a track by its artist, its length and its cover.
fn hit(v: &Value) -> Option<Hit> {
    let id = v["id"].as_u64()?.to_string();
    let title = v["title"].as_str().filter(|s| !s.is_empty())?.to_owned();
    let artist = v["artist"]["name"].as_str().unwrap_or_default().to_owned();
    let seconds = v["duration"].as_u64().unwrap_or(0) as u32;
    let art = v["album"]["cover"].as_str().map_or_else(String::new, art_url);
    Some(Hit { id, title, artist, seconds, art })
}

/// The picture address a cover's UUID names.
fn art_url(uuid: &str) -> String {
    format!("https://resources.tidal.com/images/{}/640x640.jpg", uuid.replace('-', "/"))
}

fn absolute(link: &str) -> String {
    match link {
        l if l.starts_with("http") => l.to_owned(),
        l if l.starts_with("/v2/") => format!("https://openapi.tidal.com{l}"),
        l => format!("{API}/{}", l.trim_start_matches('/')),
    }
}

/// Waits for the browser's return to [`REDIRECT`]; its code, if the state is ours.
fn wait_for_code(listener: &std::net::TcpListener, state: &str) -> Result<String> {
    listener.set_nonblocking(true).map_err(|e| Error::Network(e.to_string()))?;
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        let Ok((mut s, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let mut buf = [0u8; 4096];
        let n = s.read(&mut buf).unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..n]);
        let query = head.split_whitespace().nth(1).and_then(|p| p.split_once('?')).map_or("", |(_, q)| q);
        let get = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=')).map(decode);
        if get("state").as_deref() != Some(state) {
            continue;
        }
        let page = "<html><body style=\"font-family:sans-serif\">Signed in to TIDAL. Back to DJ Sugar.</body></html>";
        let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{page}", page.len());
        return get("code").ok_or_else(|| Error::Refused("TIDAL's sign-in was turned down".into()));
    }
    Err(Error::Refused("The TIDAL sign-in was not finished".into()))
}

fn form(q: &[(&str, &str)]) -> String {
    q.iter().map(|(k, v)| format!("{k}={}", crate::soundcloud::encode(v))).collect::<Vec<_>>().join("&")
}

pub(crate) fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 3 <= b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                out.push(hex.unwrap_or(b'?'));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `n` unguessable characters: the system's hashing keys, the time and a counter, through SHA-256.
fn random(n: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = sha2::Sha256::new();
    for i in 0..4u64 {
        let mut s = std::collections::hash_map::RandomState::new().build_hasher();
        s.write_u64(i);
        h.update(s.finish().to_le_bytes());
    }
    h.update(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos().to_le_bytes());
    let seed = h.finalize();
    let mut out = crate::botguard::b64_url(&seed[..]);
    while out.len() < n {
        out.push_str(&crate::botguard::b64_url(&sha2::Sha256::digest(out.as_bytes())[..]));
    }
    out.truncate(n);
    out
}

fn playlist(p: &Value) -> Option<Hit> {
    (p["type"] == "playlists").then_some(())?;
    let a = &p["attributes"];
    Some(Hit {
        id: format!("{LIST}{}", p["id"].as_str()?),
        title: a["name"].as_str().unwrap_or("Playlist").to_owned(),
        artist: format!("{} tracks", a["numberOfItems"].as_u64().unwrap_or(0)),
        seconds: 0,
        art: String::new(),
    })
}

/// The tracks of a `/tracks` answer, their artists' names from what it included.
fn tracks(doc: &Value) -> Vec<Hit> {
    let included = doc["included"].as_array().map_or(&[][..], Vec::as_slice);
    let artist = |id: &str| {
        included.iter().find(|r| r["type"] == "artists" && r["id"] == id).and_then(|r| r["attributes"]["name"].as_str())
    };
    doc["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["type"] == "tracks")
        .filter_map(|t| {
            let a = &t["attributes"];
            let mut title = a["title"].as_str()?.to_owned();
            if let Some(v) = a["version"].as_str().filter(|v| !v.is_empty()) {
                title = format!("{title} ({v})");
            }
            let names: Vec<&str> = t["relationships"]["artists"]["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| artist(l["id"].as_str()?))
                .collect();
            Some(Hit {
                id: t["id"].as_str()?.to_owned(),
                title,
                artist: names.join(", "),
                seconds: iso_seconds(a["duration"].as_str().unwrap_or_default()),
                art: String::new(),
            })
        })
        .collect()
}

/// Whole seconds in an ISO 8601 duration such as "PT3M5S".
fn iso_seconds(s: &str) -> u32 {
    let (mut total, mut num) = (0.0, String::new());
    for c in s.trim_start_matches("PT").chars() {
        match c {
            'H' | 'M' | 'S' => {
                total += num.parse::<f64>().unwrap_or(0.0)
                    * [3600.0, 60.0, 1.0][usize::from(c != 'H') + usize::from(c == 'S')];
                num.clear();
            }
            c => num.push(c),
        }
    }
    total as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_answers() {
        assert_eq!(iso_seconds("PT3M5S"), 185);
        assert_eq!(iso_seconds("PT1H2M3.5S"), 3723);
        assert_eq!(crate::botguard::b64_url(b"hello"), "aGVsbG8");
        assert_eq!(decode("a%20b+c"), "a b c");
        assert_eq!(decode("%A\u{e9}"), "?\u{fffd}");
        assert_eq!(random(43).len(), 43);
        let doc = json!({"data": [{"type": "tracks", "id": "1", "attributes": {"title": "T", "version": "Edit",
            "duration": "PT2M"}, "relationships": {"artists": {"data": [{"id": "9"}]}}}],
            "included": [{"type": "artists", "id": "9", "attributes": {"name": "A"}}]});
        let h = &tracks(&doc)[0];
        assert_eq!((h.title.as_str(), h.artist.as_str(), h.seconds), ("T (Edit)", "A", 120));
    }

    #[test]
    fn a_bts_manifest_names_one_whole_file() {
        let m = crate::botguard::b64_url(br#"{"mimeType":"audio/flac","urls":["https://sp.tidal.com/a.flac"]}"#);
        let v = json!({"trackId": 42, "manifestMimeType": BTS, "manifest": m});
        assert_eq!(manifest("42", &v).unwrap(), ("https://sp.tidal.com/a.flac".to_owned(), "flac"));
        // The kind of many parts is left for the next quality.
        let v = json!({"trackId": 42, "manifestMimeType": "application/dash+xml", "manifest": m});
        assert!(manifest("42", &v).is_err());
        // An answer about another track is refused.
        let v = json!({"trackId": 7, "manifestMimeType": BTS, "manifest": m});
        assert!(manifest("42", &v).is_err());
        // AAC in an MP4 keeps as an M4A.
        let m = crate::botguard::b64_url(
            br#"{"mimeType":"audio/mp4","codecs":"mp4a.40.2","urls":["https://sp.tidal.com/a.m4a"]}"#,
        );
        let v = json!({"trackId": 42, "manifestMimeType": BTS, "manifest": m});
        assert_eq!(manifest("42", &v).unwrap().1, "m4a");
    }

    #[test]
    fn search_rows_keep_id_name_artist_length_and_cover() {
        let v = json!({"id": 5, "title": "T", "duration": 185,
            "artist": {"name": "A"}, "album": {"cover": "79f3c463-b05f-4d6a-9072-df1e0b09dbd4"}});
        let h = hit(&v).unwrap();
        assert_eq!((h.id.as_str(), h.title.as_str(), h.artist.as_str(), h.seconds), ("5", "T", "A", 185));
        assert_eq!(h.art, "https://resources.tidal.com/images/79f3c463/b05f/4d6a/9072/df1e0b09dbd4/640x640.jpg");
        // A row without a title is no row.
        assert!(hit(&json!({"id": 5, "duration": 1})).is_none());
    }

    #[test]
    fn the_kept_account_round_trips() {
        let a = Account::default();
        assert!(!a.signed_in());
        a.restore("refresh\nUS");
        assert!(a.signed_in());
        assert_eq!(a.kept(), "refresh\nUS");
        assert_eq!(a.lock().3, "US");
        // What was kept before the country was, is still its refresh token.
        a.restore("plain");
        assert_eq!(a.kept(), "plain");
        assert_eq!(a.lock().3, "");
    }

    #[test]
    #[ignore = "network: talks to TIDAL"]
    fn live_the_playback_and_search_endpoints_are_there() {
        // Without a pass they say who you are not, not that they are not there.
        for url in [
            format!(
                "{PLAY}/tracks/66035607/playbackinfopostpaywall/v4?\
                 audioquality=HIGH&playbackmode=STREAM&assetpresentation=FULL&prefetch=false&countryCode=US"
            ),
            format!("{PLAY}/search?query=daft%20punk&limit=1&offset=0&countryCode=US"),
        ] {
            let (status, _) = read(agent().get(url).call()).expect("an answer");
            assert!(status == 401 || status == 403, "TIDAL answered {status}");
        }
    }
}
