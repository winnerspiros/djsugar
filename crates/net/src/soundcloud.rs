//! SoundCloud: search and fetch through the web player's own API. The player's
//! client ID is read from its scripts once and read again when it is refused.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, net, read};
use crate::{Error, Hit, Result};

const SITE: &str = "https://soundcloud.com/";
const API: &str = "https://api-v2.soundcloud.com";
const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
const TIMEOUT: Duration = Duration::from_secs(15);
const PAGE: u32 = 30;

/// A page of results and the address of the next.
#[derive(Debug, Default)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub more: Option<String>,
}

#[derive(Debug, Default)]
pub struct SoundCloud {
    client: Mutex<String>,
    /// The signed in account's token; Go+ tracks play in full with it.
    token: Mutex<String>,
    /// The account's own number, once asked for.
    user: Mutex<String>,
}

/// Where the sign-in starts, the host whose cookies it leaves, and the cookie that is the account's token.
pub const SIGN_IN: (&str, &str, &str) = ("https://soundcloud.com/signin", "soundcloud.com", "oauth_token");

impl SoundCloud {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sign_in(&self, token: &str) {
        token.trim().clone_into(&mut self.token.lock().unwrap_or_else(PoisonError::into_inner));
        self.user.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    pub fn sign_out(&self) {
        self.sign_in("");
    }

    pub fn signed_in(&self) -> bool {
        !self.token.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }

    /// Whose account the token is: its number and its name. A token SoundCloud refuses is dropped.
    pub fn me(&self) -> Result<(String, String)> {
        match self.api(&format!("{API}/me")) {
            Ok(v) => {
                let id = v["id"].as_u64().map(|n| n.to_string()).ok_or(Error::Parse("no account"))?;
                self.user.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&id);
                Ok((id, v["username"].as_str().unwrap_or_default().to_string()))
            }
            Err(Error::Status(401 | 403)) => {
                self.sign_out();
                Err(Error::Refused("SoundCloud did not accept the sign-in. Sign in again".into()))
            }
            Err(e) => Err(e),
        }
    }

    /// The tracks the account likes, newest first; `more` continues a page.
    pub fn likes(&self, more: Option<&str>) -> Result<Page> {
        let url = match more {
            Some(next) => next.to_string(),
            None => {
                let mut user = self.user.lock().unwrap_or_else(PoisonError::into_inner).clone();
                if user.is_empty() {
                    user = self.me()?.0;
                }
                format!("{API}/users/{user}/track_likes?limit={PAGE}&linked_partitioning=1")
            }
        };
        let v = self.api(&url)?;
        let hits = v["collection"].as_array().map(|a| a.iter().filter_map(|l| hit(&l["track"])).collect());
        let more = v["next_href"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        Ok(Page { hits: hits.unwrap_or_default(), more })
    }

    pub fn search(&self, query: &str, more: Option<&str>) -> Result<Page> {
        let url = match more {
            Some(next) => next.to_string(),
            None => format!("{API}/search/tracks?q={}&limit={PAGE}", encode(query)),
        };
        let v = self.api(&url)?;
        let hits = v["collection"].as_array().map(|a| a.iter().filter_map(hit).collect()).unwrap_or_default();
        let more = v["next_href"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        Ok(Page { hits, more })
    }

    /// Downloads a track into `dir` as `sc<id>.mp3` or `.m4a`. Returns the file.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Refused("Not a SoundCloud track".into()));
        }
        for ext in ["mp3", "m4a"] {
            let f = dir.join(format!("sc{id}.{ext}"));
            if f.is_file() {
                return Ok(f);
            }
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        if let Some(Ok(file)) = crate::ahead::download_kept(dir, &format!("sc{id}"), &[], progress) {
            return Ok(file);
        }
        let (src, hls, ext) = self.stream(id)?;
        let to = dir.join(format!("sc{id}.{ext}"));
        if hls { playlist(&src, &to, progress) } else { crate::http::download(&src, &[], &to, None, 4, progress) }
            .map(|_| to)
    }

    /// Gets the track's link and its front ahead of a tap, for its download to start on: the bytes got. A track
    /// streamed only in pieces (HLS) has its link only looked at as the tap comes.
    pub fn ahead(&self, id: &str, dir: &Path) -> Result<u64> {
        let had = ["mp3", "m4a"].iter().any(|e| dir.join(format!("sc{id}.{e}")).is_file());
        if had
            || id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_digit())
            || crate::ahead::kept(dir, &format!("sc{id}"))
        {
            return Ok(0);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let began = std::time::Instant::now();
        let (src, hls, ext) = self.stream(id)?;
        crate::note(&format!("soundcloud {id}: resolve {} ms", began.elapsed().as_millis()));
        if hls {
            return Ok(0);
        }
        // Its signed address lasts minutes, not hours.
        crate::ahead::front(&src, &[], &dir.join(format!("sc{id}.{ext}")), std::time::Duration::from_secs(5 * 60))
    }

    /// The address of the track's whole sound, whether it comes in pieces (HLS), and its file's extension.
    fn stream(&self, id: &str) -> Result<(String, bool, &'static str)> {
        let t = self.api(&format!("{API}/tracks/{id}"))?;
        if preview(&t) {
            return Err(Error::Refused("SoundCloud gives only a preview of this track".into()));
        }
        let auth = t["track_authorization"].as_str().unwrap_or("");
        let list = t["media"]["transcodings"].as_array().ok_or(Error::Parse("no transcodings"))?;
        let full = t["full_duration"].as_u64().or_else(|| t["duration"].as_u64()).unwrap_or(0);
        if !list.is_empty() && list.iter().all(|s| cut(s, full)) {
            return Err(Error::Refused("SoundCloud gives only a preview of this track".into()));
        }
        let (url, hls, ext) = pick(list, full).ok_or_else(|| {
            Error::Refused("SoundCloud only streams this track protected; it can not be saved".into())
        })?;
        let stream =
            self.api(&format!("{url}{}track_authorization={auth}", if url.contains('?') { '&' } else { '?' }))?;
        let src = stream["url"].as_str().ok_or(Error::Parse("no stream address"))?;
        Ok((src.to_owned(), hls, ext))
    }

    /// A GET on the API with the client ID; a refused ID is read again once.
    fn api(&self, url: &str) -> Result<Value> {
        for fresh in [false, true] {
            let id = self.client_id(fresh)?;
            let sep = if url.contains('?') { '&' } else { '?' };
            let mut req = agent().get(format!("{url}{sep}client_id={id}")).header("User-Agent", AGENT);
            let token = self.token.lock().unwrap_or_else(PoisonError::into_inner).clone();
            // The token is the account: it goes to the API and nowhere else.
            if !token.is_empty() && url.starts_with(API) {
                req = req.header("Authorization", &format!("OAuth {token}"));
            }
            let (status, body) = read(req.config().timeout_global(Some(TIMEOUT)).build().call())?;
            match status {
                401 | 403 if !fresh => continue,
                200..=299 => return serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
                s => return Err(Error::Status(s)),
            }
        }
        Err(Error::Refused("SoundCloud refused its own player's key".into()))
    }

    fn client_id(&self, fresh: bool) -> Result<String> {
        let mut c = self.client.lock().unwrap_or_else(PoisonError::into_inner);
        if fresh || c.is_empty() {
            *c = scrape()?;
        }
        Ok(c.clone())
    }
}

/// The client ID from the player's scripts; the last script usually has it.
fn scrape() -> Result<String> {
    let get = |u: &str| {
        read(agent().get(u).header("User-Agent", AGENT).config().timeout_global(Some(TIMEOUT)).build().call())
    };
    let (_, page) = get(SITE)?;
    let scripts: Vec<&str> = page
        .split("<script crossorigin src=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .filter(|s| s.ends_with(".js"))
        .collect();
    for src in scripts.iter().rev() {
        let (_, js) = get(src)?;
        let id = js.split("client_id:\"").nth(1).and_then(|s| s.split('"').next());
        if let Some(id) = id.filter(|id| id.len() >= 20 && id.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return Ok(id.to_string());
        }
    }
    Err(Error::Parse("no client ID in the player"))
}

/// Whether the stream holds only a cut of the song, as for a subscribers' track asked without the account:
/// known before the download, which would otherwise be taken whole and then turned down for its length.
fn preview(t: &Value) -> bool {
    let (now, full) = (t["duration"].as_u64().unwrap_or(0), t["full_duration"].as_u64().unwrap_or(0));
    t["policy"] == "SNIPPET" || (now > 0 && full > now + 5_000)
}

/// Whether a stream is a cut of the song: marked snipped, or itself shorter than the song by more than 5 s.
fn cut(stream: &Value, full: u64) -> bool {
    stream["snipped"] == true || stream["duration"].as_u64().is_some_and(|d| full > d + 5_000)
}

/// The best open stream: an AAC playlist of the best quality, which holds more of the song than the MP3s do,
/// else a whole MP3, else an MP3 playlist. Returns its address, if it is a playlist,
/// and the file's extension.
fn pick(list: &[Value], full: u64) -> Option<(String, bool, &'static str)> {
    let open = |t: &&Value, proto: &str, mime: &str| {
        t["format"]["protocol"] == proto
            && t["format"]["mime_type"].as_str().is_some_and(|m| m.starts_with(mime))
            && !cut(t, full)
    };
    let url = |t: &Value| t["url"].as_str().map(str::to_string);
    let aac = list.iter().filter(|t| open(t, "hls", "audio/mp4")).max_by_key(|t| t["quality"] == "hq");
    if let Some(t) = aac {
        return Some((url(t)?, true, "m4a"));
    }
    if let Some(t) = list.iter().find(|t| open(t, "progressive", "audio/mpeg")) {
        return Some((url(t)?, false, "mp3"));
    }
    let t = list.iter().find(|t| open(t, "hls", "audio/mpeg"))?;
    Some((url(t)?, true, "mp3"))
}

/// Joins a playlist's header part and parts into one file that plays whole.
fn playlist(src: &str, to: &Path, progress: crate::Progress<'_>) -> Result<u64> {
    let (status, list) = read(agent().get(src).config().timeout_global(Some(TIMEOUT)).build().call())?;
    if status >= 400 {
        return Err(Error::Status(status));
    }
    if list.contains("#EXT-X-KEY") && !list.contains("METHOD=NONE") {
        return Err(Error::Refused("SoundCloud only streams this track protected; it can not be saved".into()));
    }
    let init = list
        .lines()
        .find_map(|l| l.strip_prefix("#EXT-X-MAP:"))
        .and_then(|m| m.split("URI=\"").nth(1))
        .and_then(|u| u.split('"').next());
    let parts: Vec<&str> =
        init.into_iter().chain(list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))).collect();
    if parts.is_empty() {
        return Err(Error::Parse("empty playlist"));
    }
    let part = to.with_extension("part");
    let result = (|| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(net)?);
        let mut bytes = 0;
        // Several parts are asked for at once and written in their order; no more are held than are in flight.
        const AT_ONCE: usize = 6;
        let fetch = |url: &str| {
            let mut tries = 0;
            loop {
                match read_bytes(url) {
                    Ok(b) => return Ok(b),
                    Err(Error::Status(s)) if s < 500 => return Err(Error::Status(s)),
                    Err(e) if tries >= 4 => return Err(e),
                    Err(_) => tries += 1,
                }
            }
        };
        let mut done = 0u64;
        for group in parts.chunks(AT_ONCE) {
            let got: Vec<Result<Vec<u8>>> = std::thread::scope(|s| {
                let asked: Vec<_> = group.iter().map(|url| s.spawn(|| fetch(url))).collect();
                asked.into_iter().map(|h| h.join().unwrap_or(Err(Error::Parse("a part was lost")))).collect()
            });
            for body in got {
                let body = body?;
                out.write_all(&body).map_err(net)?;
                bytes += body.len() as u64;
                done += 1;
                if !progress(done, parts.len() as u64) {
                    return Err(Error::Stopped);
                }
            }
        }
        out.flush().map_err(net)?;
        Ok(bytes)
    })();
    match result {
        Ok(n) => std::fs::rename(&part, to).map_err(net).map(|()| n),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn read_bytes(url: &str) -> Result<Vec<u8>> {
    let mut resp = agent().get(url).config().timeout_global(Some(TIMEOUT)).build().call().map_err(net)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(Error::Status(status));
    }
    resp.body_mut().with_config().limit(64 << 20).read_to_vec().map_err(net)
}

fn hit(t: &Value) -> Option<Hit> {
    let id = t["id"].as_u64()?;
    let title = t["title"].as_str()?.to_string();
    let artist = t["publisher_metadata"]["artist"]
        .as_str()
        .filter(|a| !a.is_empty())
        .or_else(|| t["user"]["username"].as_str())
        .unwrap_or("")
        .to_string();
    let ms = t["full_duration"].as_u64().or_else(|| t["duration"].as_u64()).unwrap_or(0);
    let art = t["artwork_url"]
        .as_str()
        .or_else(|| t["user"]["avatar_url"].as_str())
        .map(|u| u.replace("-large.", "-t500x500."))
        .unwrap_or_default();
    Some(Hit { id: id.to_string(), title, artist, seconds: (ms / 1000) as u32, art, isrc: None })
}

pub(crate) fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[usize::from(b >> 4)]));
            out.push(char::from(b"0123456789ABCDEF"[usize::from(b & 15)]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_preview_is_known_before_its_download() {
        assert!(preview(&json!({"policy": "SNIPPET", "duration": 30_000, "full_duration": 30_000})));
        assert!(preview(&json!({"policy": "MONETIZE", "duration": 30_000, "full_duration": 240_000})));
        assert!(!preview(&json!({"policy": "MONETIZE", "duration": 240_000, "full_duration": 240_000})));
        assert!(!preview(&json!({"policy": "ALLOW", "duration": 240_000})));
    }

    #[test]
    fn a_stream_that_is_a_cut_is_known_before_its_download() {
        let aac = |extra: Value| {
            let mut t = json!({"url": "aac", "format": {"protocol": "hls", "mime_type": "audio/mp4"}});
            t.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            t
        };
        assert!(cut(&aac(json!({"snipped": true})), 240_000), "marked snipped");
        assert!(cut(&aac(json!({"duration": 30_000})), 240_000), "its own length is half a minute");
        assert!(!cut(&aac(json!({"duration": 239_000})), 240_000));
        assert!(!cut(&aac(json!({})), 240_000), "no length said: not taken for a cut");
        let both = [
            aac(json!({"duration": 30_000})),
            json!({"url": "file", "duration": 240_000,
            "format": {"protocol": "progressive", "mime_type": "audio/mpeg"}}),
        ];
        assert_eq!(pick(&both, 240_000), Some(("file".into(), false, "mp3")), "the whole one is taken");
    }

    #[test]
    fn picks_the_fullest_stream_and_skips_locked_ones() {
        let locked = json!([{"url": "a", "format": {"protocol": "ctr-encrypted-hls", "mime_type": "audio/mpegurl"}}]);
        assert_eq!(pick(locked.as_array().unwrap(), 0), None);
        let open = json!([
            {"url": "aac", "format": {"protocol": "hls", "mime_type": "audio/mp4; codecs=\"mp4a.40.2\""}},
            {"url": "mp3", "format": {"protocol": "hls", "mime_type": "audio/mpeg"}},
        ]);
        assert_eq!(pick(open.as_array().unwrap(), 240_000), Some(("aac".into(), true, "m4a")));
        let whole = json!([
            {"url": "aac", "format": {"protocol": "hls", "mime_type": "audio/mp4"}, "quality": "sq"},
            {"url": "best", "format": {"protocol": "hls", "mime_type": "audio/mp4"}, "quality": "hq"},
            {"url": "file", "format": {"protocol": "progressive", "mime_type": "audio/mpeg"}},
        ]);
        assert_eq!(pick(whole.as_array().unwrap(), 240_000), Some(("best".into(), true, "m4a")));
        let plain = json!([
            {"url": "mp3", "format": {"protocol": "hls", "mime_type": "audio/mpeg"}},
            {"url": "file", "format": {"protocol": "progressive", "mime_type": "audio/mpeg"}},
        ]);
        assert_eq!(pick(plain.as_array().unwrap(), 240_000), Some(("file".into(), false, "mp3")));
    }

    #[test]
    fn hits_name_the_artist_first() {
        let t = json!({"id": 7, "title": "T", "duration": 61_500,
            "user": {"username": "up"}, "publisher_metadata": {"artist": "Art"}});
        assert_eq!(
            hit(&t).map(|h| (h.id, h.title, h.artist, h.seconds)),
            Some(("7".into(), "T".into(), "Art".into(), 61))
        );
        assert_eq!(encode("a b&c"), "a%20b%26c");
    }

    #[test]
    #[ignore = "network: talks to SoundCloud"]
    fn live_search_and_fetch() {
        let sc = SoundCloud::new();
        let page = sc.search("daft punk around the world edit", None).unwrap();
        assert!(!page.hits.is_empty());
        let dir = std::env::temp_dir().join(format!("sc-{}", std::process::id()));
        let got = page.hits.iter().take(8).find_map(|h| {
            let r = sc.fetch(&h.id, &dir, &|_, _| true);
            println!("{} {}: {r:?}", h.id, h.title);
            r.ok()
        });
        let f = got.expect("one of the first hits downloads");
        assert!(std::fs::metadata(&f).unwrap().len() > 500_000);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
