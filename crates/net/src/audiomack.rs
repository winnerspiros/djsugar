//! Audiomack, asked as its site asks it: a search, what is trending, each track's whole sound, its picture and the
//! genre it is filed under; and with an account signed in on its own page inside the app, the songs it favourited.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::http::{agent, net, read};
use crate::{Error, Hit, Result};

/// Signing in to Audiomack: its page, the site, and the cookie that is the session.
pub const SIGN_IN: (&str, &str, &str) = ("https://audiomack.com/login", "audiomack.com", "otoken");
const API: &str = "https://api.audiomack.com/v1";
/// The site's own name and word, with which every ask is signed.
const KEY: &str = "audiomack-web";
const SECRET: &[u8] = b"bd8a07e9f23fbe9d808646b730f89b8e&";
const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const PAGE: usize = 20;
const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Default)]
pub struct Audiomack {
    /// The signed-in account's token and its secret, the site's `otoken` and `osecret` cookies.
    pass: Mutex<(String, String)>,
}

impl Audiomack {
    fn pass(&self) -> (String, String) {
        self.pass.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn signed_in(&self) -> bool {
        !self.pass().0.is_empty()
    }

    pub fn sign_out(&self) {
        *self.pass.lock().unwrap_or_else(PoisonError::into_inner) = Default::default();
    }

    /// Takes the session from the sign-in page's cookies, kept or fresh.
    pub fn restore(&self, cookies: &str) {
        let take = |name: &str| {
            cookies
                .split(';')
                .find_map(|p| p.trim().strip_prefix(name)?.strip_prefix('='))
                .map(|v| crate::tidal::decode(v.trim_matches('"')))
                .unwrap_or_default()
        };
        let (token, secret) = (take("otoken"), take("osecret"));
        *self.pass.lock().unwrap_or_else(PoisonError::into_inner) =
            if token.is_empty() || secret.is_empty() { Default::default() } else { (token, secret) };
    }

    /// Signs in with the page's cookies; the account's name.
    pub fn sign_in(&self, cookies: &str) -> Result<String> {
        self.restore(cookies);
        if !self.signed_in() {
            return Err(Error::Refused("the sign-in page left no otoken and osecret".into()));
        }
        let v = self.get(&format!("{API}/user"), &[]).inspect_err(|_| self.sign_out())?;
        let user = if v["results"].is_object() { &v["results"] } else { &v };
        Ok(user["name"].as_str().or(user["screen_name"].as_str()).unwrap_or_default().to_owned())
    }

    /// The account's favourite songs, a page at a time; `more` is the next page's number.
    pub fn list(&self, _list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let page: usize = more.and_then(|m| m.parse().ok()).unwrap_or(1);
        let (limit, at) = (PAGE.to_string(), page.to_string());
        let with = [("show", "songs"), ("limit", &limit), ("page", &at)];
        let v = self.get(&format!("{API}/user/favorites"), &with)?;
        let all = v["results"].as_array().map_or(&[][..], Vec::as_slice);
        let hits = all.iter().filter_map(song).map(|(hit, _)| hit).collect();
        Ok((hits, next(page, all.len())))
    }

    /// `more` is the next page's number.
    pub fn search(&self, query: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let page: usize = more.and_then(|m| m.parse().ok()).unwrap_or(1);
        let (limit, at) = (PAGE.to_string(), page.to_string());
        let with = [("q", query), ("show", "songs"), ("sort", "popular"), ("limit", &limit), ("page", &at)];
        let v = self.get(&format!("{API}/search"), &with)?;
        let all = v["results"].as_array().map_or(&[][..], Vec::as_slice);
        // Signed out, a song kept for paying listeners is refused at play: it would be found and never heard.
        let open = self.signed_in();
        let hits = all.iter().filter(|t| open || streamed(t)).filter_map(song).map(|(hit, _)| hit).collect();
        Ok((hits, next(page, all.len())))
    }

    /// The songs trending now, each with the genre it is filed under.
    pub fn trending(&self) -> Result<Vec<(Hit, String)>> {
        let v = self.get(&format!("{API}/music/trending/page/1"), &[])?;
        Ok(v["results"].as_array().into_iter().flatten().filter_map(song).collect())
    }

    /// Downloads the track's sound; refused for the songs Audiomack gives only to its own players.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Refused("Not an Audiomack track".into()));
        }
        let to = dir.join(format!("am-{id}.m4a"));
        if to.is_file() {
            return Ok(to);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let with = [("environment", "desktop-web"), ("hq", "true"), ("section", "/search")];
        let v = self.get(&format!("{API}/music/play/{id}"), &with)?;
        let url = v["signedUrl"].as_str().filter(|u| u.starts_with("https://")).ok_or(Error::Parse("no stream"))?;
        crate::http::download(url, &[("User-Agent", AGENT)], &to, None, 4, progress).map(|_| to)
    }

    fn get(&self, url: &str, with: &[(&str, &str)]) -> Result<Value> {
        self.get_by(url, with, &|asked| {
            let ask = agent()
                .get(asked)
                .header("User-Agent", AGENT)
                .header("Origin", "https://audiomack.com")
                .header("Referer", "https://audiomack.com/");
            read(ask.config().timeout_global(Some(TIMEOUT)).build().call())
        })
    }

    /// Asks signed with the account's session, and once more signed out when Audiomack turns the session down:
    /// a lapsed session refused every track's sound that the site gives anyone, and each song fell to its match.
    fn get_by(&self, url: &str, with: &[(&str, &str)], send: &dyn Fn(&str) -> Result<(u16, String)>) -> Result<Value> {
        let (token, secret) = self.pass();
        let ask = |token: &str, secret: &str| {
            static COUNT: AtomicU64 = AtomicU64::new(0);
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let once = format!("{:x}{:x}", now.as_nanos(), COUNT.fetch_add(1, Ordering::Relaxed));
            let mut with = with.to_vec();
            if !token.is_empty() {
                with.push(("oauth_token", token));
            }
            let words = signed(url, &with, &once, now.as_secs(), secret);
            // The words and their signature go in the address, as the site's player sends them, signed in or not.
            send(&format!("{url}?{words}"))
        };
        let json = |body: &str| serde_json::from_str(body).map_err(|_| Error::Parse("not JSON"));
        match ask(&token, &secret)? {
            (200..=299, body) => json(&body),
            (s @ (401 | 403), body) if !token.is_empty() => {
                let said: String = body.chars().take(160).collect();
                match ask("", "")? {
                    (200..=299, body) => json(&body),
                    _ => Err(Error::Refused(format!("{s}: Audiomack turned the account's session down: {said}"))),
                }
            }
            (s, _) => Err(Error::Status(s)),
        }
    }
}

/// The ask's words with the site's signature of them, as the address carries them.
fn signed(url: &str, with: &[(&str, &str)], once: &str, seconds: u64, secret: &str) -> String {
    use crate::soundcloud::encode;
    let stamp = seconds.to_string();
    let mut all = vec![
        ("oauth_consumer_key", KEY),
        ("oauth_nonce", once),
        ("oauth_signature_method", "HMAC-SHA1"),
        ("oauth_timestamp", &stamp),
        ("oauth_version", "1.0"),
    ];
    all.extend_from_slice(with);
    all.sort_unstable();
    let words: Vec<String> = all.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect();
    let words = words.join("&");
    let base = format!("GET&{}&{}", encode(url), encode(&words));
    format!(
        "{words}&oauth_signature={}",
        encode(&base64(&hmac(&[SECRET, encode(secret).as_bytes()].concat(), base.as_bytes())))
    )
}

/// HMAC-SHA1 of `text` under `key`; a key longer than a block, as a signed-in one is, is hashed first.
fn hmac(key: &[u8], text: &[u8]) -> [u8; 20] {
    let hashed: [u8; 20];
    let key = if key.len() > 64 {
        hashed = Sha1::digest(key).into();
        &hashed[..]
    } else {
        key
    };
    let (mut inner, mut outer) = ([0x36u8; 64], [0x5cu8; 64]);
    for (n, b) in key.iter().enumerate() {
        inner[n] ^= b;
        outer[n] ^= b;
    }
    let first = Sha1::new().chain_update(inner).chain_update(text).finalize();
    Sha1::new().chain_update(outer).chain_update(first).finalize().into()
}

pub(crate) fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for place in 0..4 {
            let letter = LETTERS[(n >> (18 - 6 * place) & 63) as usize] as char;
            out.push(if place <= three.len() { letter } else { '=' });
        }
    }
    out
}

/// A song of an answer, and its genre.
fn song(t: &Value) -> Option<(Hit, String)> {
    if t["type"].as_str().is_some_and(|kind| kind != "song") {
        return None;
    }
    let text = |v: &Value| v.as_str().map(str::to_owned).or_else(|| v.as_u64().map(|n| n.to_string()));
    let mut artist = t["artist"].as_str().unwrap_or_default().to_owned();
    // Uploaders put tags among the guests.
    if let Some(guests) = t["featuring"].as_str().filter(|f| !f.is_empty() && !f.contains('#')) {
        artist = format!("{artist}, {guests}");
    }
    let hit = Hit {
        id: text(&t["id"]).filter(|id| id.bytes().all(|b| b.is_ascii_digit()))?,
        title: t["title"].as_str()?.to_owned(),
        artist,
        seconds: text(&t["duration"]).and_then(|d| d.parse().ok()).unwrap_or(0),
        art: t["image"].as_str().or(t["image_base"].as_str()).unwrap_or_default().to_owned(),
        isrc: None,
    };
    Some((hit, t["genre"].as_str().unwrap_or_default().to_owned()))
}

/// Whether Audiomack streams the song to anyone, not only to its paying listeners.
fn streamed(t: &Value) -> bool {
    t["audiomod"].as_str() != Some("plus-only") && t["premium_user_only"].as_str() != Some("yes")
}

/// The page after page `page`, which held `rows`: a short page comes in the middle too (songs taken down), so only
/// an empty one ends the list.
fn next(page: usize, rows: usize) -> Option<String> {
    (rows > 0).then(|| (page + 1).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_turned_down_is_asked_again_signed_out() {
        let am = Audiomack::default();
        am.restore("otoken=dead; osecret=s");
        assert!(am.signed_in());
        let send = |asked: &str| {
            Ok(if asked.contains("oauth_token=") {
                (403, r#"{"errorcode":1005,"message":"Not authorized"}"#.to_owned())
            } else {
                (200, r#"{"signedUrl":"https://x"}"#.to_owned())
            })
        };
        let v = am.get_by(&format!("{API}/music/play/1"), &[], &send).unwrap();
        assert_eq!(v["signedUrl"], "https://x");
        let refused = |_: &str| Ok((403, String::from("no")));
        assert!(matches!(am.get_by(&format!("{API}/music/play/1"), &[], &refused), Err(Error::Refused(_))));
    }

    #[test]
    fn a_short_page_in_the_middle_goes_on_and_an_empty_one_ends() {
        assert_eq!(next(3, PAGE - 4).as_deref(), Some("4"));
        assert_eq!(next(3, 0), None);
    }
    use serde_json::json;

    #[test]
    fn a_long_key_is_hashed_as_hmac_has_it() {
        // RFC 2202, case 6: a key of 80 bytes.
        let got = hmac(&[0xaa; 80], b"Test Using Larger Than Block-Size Key - Hash Key First");
        let hex: String = got.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "aa4ae5e15272d00e95705637ce8a3b55ed402112");
    }

    /// What the site's own signing makes of the ask below.
    const SIGNATURE: &str = "itbx6hZp6OmPlu43x/hBI494uqk=";

    #[test]
    fn signs_as_the_site_does() {
        let got = signed(&format!("{API}/search"), &[("q", "last last & more")], "abc", 1_700_000_000, "");
        assert!(got.ends_with(&format!("&oauth_signature={}", crate::soundcloud::encode(SIGNATURE))), "{got}");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"abc"), "YWJj");
    }

    #[test]
    fn a_song_for_paying_listeners_only_is_not_streamed() {
        assert!(!streamed(&json!({"id": 1, "title": "x", "audiomod": "plus-only", "premium_user_only": "no"})));
        assert!(!streamed(&json!({"id": 1, "title": "x", "premium_user_only": "yes"})));
        assert!(streamed(&json!({"id": 1, "title": "x", "audiomod": "yes", "premium_user_only": "no"})));
    }

    #[test]
    fn reads_a_song() {
        let t = json!({"id": "19096672", "type": "song", "title": "Last Last", "artist": "Burna Boy", "featuring": "",
            "duration": "173", "genre": "afrobeats", "image": "https://i.audiomack.com/x.webp"});
        let (h, genre) = song(&t).unwrap();
        assert_eq!(
            (h.id.as_str(), h.seconds, h.artist.as_str(), genre.as_str()),
            ("19096672", 173, "Burna Boy", "afrobeats")
        );
        assert!(song(&json!({"id": 1, "type": "album", "title": "x"})).is_none());
    }

    #[test]
    #[ignore = "asks Audiomack itself"]
    fn live_search_genre_and_sound() {
        let am = Audiomack::default();
        let (hits, more) = am.search("burna boy last last", None).unwrap();
        assert!(more.is_some() && hits.iter().any(|h| h.title == "Last Last"), "{hits:?}");
        assert!(am.trending().unwrap().len() > 10);
        // Some songs it gives only to its own players; one of those trending comes whole.
        let dir = std::env::temp_dir().join("am-live");
        let short = am.trending().unwrap().into_iter().map(|(h, _)| h).filter(|h| h.seconds < 400);
        let file = short.take(8).find_map(|h| am.fetch(&h.id, &dir, &|_, _| true).ok()).unwrap();
        assert!(std::fs::metadata(file).unwrap().len() > 1_000_000);
    }
}
