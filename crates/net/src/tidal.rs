//! A TIDAL account through its open API: signed in in the browser (OAuth with PKCE, answered on this machine), then
//! the tracks it keeps and its playlists. The sound of a track is its match elsewhere.

use std::io::{Read, Write};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use sha2::Digest;

use crate::http::{agent, read};
use crate::{Error, Hit, Result};

/// DJ Sugar's app at developer.tidal.com, with [`REDIRECT`] among its redirects.
const CLIENT: &str = "1ZmaImY1cn8F8M7o";
const PORT: u16 = 5589;
pub const REDIRECT: &str = "http://127.0.0.1:5589/tidal";
const SCOPES: &str = "user.read playlists.read collection.read";
const LOGIN: &str = "https://login.tidal.com/authorize";
const TOKEN: &str = "https://auth.tidal.com/v1/oauth2/token";
const API: &str = "https://openapi.tidal.com/v2";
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
    /// The refresh token, and the access token with when it runs out.
    pass: Mutex<(String, String, Option<Instant>)>,
}

impl Account {
    fn lock(&self) -> std::sync::MutexGuard<'_, (String, String, Option<Instant>)> {
        self.pass.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn signed_in(&self) -> bool {
        !self.lock().0.is_empty()
    }

    pub fn sign_out(&self) {
        *self.lock() = Default::default();
    }

    /// The refresh token to keep for the next start.
    pub fn kept(&self) -> String {
        self.lock().0.clone()
    }

    pub fn restore(&self, refresh: &str) {
        self.lock().0 = refresh.trim().to_owned();
    }

    /// Signs in through the browser `open` shows the page in; the account's name.
    pub fn sign_in(&self, open: impl FnOnce(&str)) -> Result<String> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| Error::Network(e.to_string()))?;
        let verifier = random(48);
        let state = random(12);
        let challenge = b64(&sha2::Sha256::digest(verifier.as_bytes())[..]);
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

    fn get(&self, url: &str) -> Result<Value> {
        let fresh = self.lock().2.is_some_and(|t| Instant::now() < t);
        if !fresh {
            let refresh = self.kept();
            self.token(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", CLIENT)])?;
        }
        let access = self.lock().1.clone();
        let sent = agent()
            .get(url)
            .header("Authorization", &format!("Bearer {access}"))
            .header("Accept", "application/vnd.api+json")
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .call();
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
    q.iter().map(|(k, v)| format!("{k}={}", encode(v))).collect::<Vec<_>>().join("&")
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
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

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..=c.len() {
            out.push(char::from(A[(n >> (18 - 6 * i) & 63) as usize]));
        }
    }
    out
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
    let mut out = b64(&seed[..]);
    while out.len() < n {
        out.push_str(&b64(&sha2::Sha256::digest(out.as_bytes())[..]));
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
        assert_eq!(b64(b"hello"), "aGVsbG8");
        assert_eq!(decode("a%20b+c"), "a b c");
        assert_eq!(decode("%A\u{e9}"), "?\u{fffd}");
        assert_eq!(random(43).len(), 43);
        let doc = json!({"data": [{"type": "tracks", "id": "1", "attributes": {"title": "T", "version": "Edit",
            "duration": "PT2M"}, "relationships": {"artists": {"data": [{"id": "9"}]}}}],
            "included": [{"type": "artists", "id": "9", "attributes": {"name": "A"}}]});
        let h = &tracks(&doc)[0];
        assert_eq!((h.title.as_str(), h.artist.as_str(), h.seconds), ("T (Edit)", "A", 120));
    }
}
