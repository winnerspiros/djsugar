//! VK Music. Unsigned it gives its charts and new releases, some with their sound; a search, the account's own
//! music and lyrics take an account, signed in on VK's page inside the app.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, net, read};
use crate::{Error, Hit, Result};

/// Signing in to VK: its page, the site, and the cookie that is the session.
pub const SIGN_IN: (&str, &str, &str) = ("https://vk.com/login", "login.vk.com", "remixsid");
pub const LIKED: &str = "liked";
const API: &str = "https://api.vk.com/method";
const LOGIN: &str = "https://login.vk.com/";
/// VK's own site, as which it is asked.
const APP: &str = "6287487";
const SECRET: &str = "QbYic1K3lEV5kTGiqlq2";
const VERSION: &str = "5.245";
const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const PAGE: usize = 50;
const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Default)]
pub struct Account {
    /// The site's cookies, the pass they were last traded for, and the pass anyone gets.
    pass: Mutex<(String, String, String)>,
}

impl Account {
    fn lock(&self) -> std::sync::MutexGuard<'_, (String, String, String)> {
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
        let named = self.renew(true).and_then(|()| self.call("users.get", &[], true));
        match named {
            Ok(v) => Ok(format!(
                "{} {}",
                v[0]["first_name"].as_str().unwrap_or_default(),
                v[0]["last_name"].as_str().unwrap_or_default()
            )
            .trim()
            .to_owned()),
            Err(e) => {
                self.sign_out();
                Err(e)
            }
        }
    }

    /// Gets a fresh pass: the account's for its cookies, or the one anyone gets.
    fn renew(&self, own: bool) -> Result<()> {
        let cookies = self.lock().0.clone();
        let (act, body) = if own {
            ("web_token", format!("version=1&app_id={APP}&access_token="))
        } else {
            let scopes = "audio_anonymous,video_anonymous,photos_anonymous,profile_anonymous";
            (
                "get_anonym_token",
                format!("client_id={APP}&client_secret={SECRET}&scopes={scopes}&version=1&app_id={APP}"),
            )
        };
        let mut ask = agent()
            .post(&format!("{LOGIN}?act={act}"))
            .header("User-Agent", AGENT)
            .header("Origin", "https://vk.com")
            .header("Referer", "https://vk.com/")
            .header("Content-Type", "application/x-www-form-urlencoded");
        if own {
            ask = ask.header("Cookie", &cookies);
        }
        let v: Value = match read(ask.config().timeout_global(Some(TIMEOUT)).build().send(body.as_str()))? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?,
            (s, _) => return Err(Error::Status(s)),
        };
        let token = v["data"]["access_token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| Error::Refused("VK did not accept the sign-in".into()))?;
        let mut pass = self.lock();
        if own {
            pass.1 = token.to_owned()
        } else {
            pass.2 = token.to_owned()
        }
        Ok(())
    }

    /// Asks VK's `method`, as the account when `own`; a pass that ran out is renewed once.
    fn call(&self, method: &str, with: &[(&str, &str)], own: bool) -> Result<Value> {
        for first in [true, false] {
            let held = {
                let pass = self.lock();
                if own { pass.1.clone() } else { pass.2.clone() }
            };
            if held.is_empty() {
                self.renew(own)?;
                continue;
            }
            let mut body = format!("access_token={held}");
            for (k, v) in with {
                body.push_str(&format!("&{k}={}", crate::soundcloud::encode(v)));
            }
            let sent = agent()
                .post(&format!("{API}/{method}?v={VERSION}&client_id={APP}"))
                .header("User-Agent", AGENT)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .config()
                .timeout_global(Some(TIMEOUT))
                .build()
                .send(body.as_str());
            let v: Value = match read(sent)? {
                (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?,
                (s, _) => return Err(Error::Status(s)),
            };
            match v["error"]["error_code"].as_u64() {
                None => return Ok(v["response"].clone()),
                // The pass ran out.
                Some(5 | 1114 | 1116) if first => self.renew(own)?,
                Some(_) => {
                    return Err(Error::Refused(v["error"]["error_msg"].as_str().unwrap_or("VK refused").to_owned()));
                }
            }
        }
        Err(Error::Refused("VK did not accept the sign-in".into()))
    }

    /// What VK shows anyone: its new releases and its chart.
    pub fn chart(&self) -> Result<Vec<Hit>> {
        let shelves = self.call("catalog.getAudio", &[("need_blocks", "1")], false)?;
        let first = shelves["catalog"]["sections"][0]["id"].as_str().ok_or(Error::Parse("no shelves"))?;
        let v = self.call("catalog.getSection", &[("section_id", first), ("need_blocks", "1")], false)?;
        Ok(v["audios"].as_array().into_iter().flatten().filter_map(track).collect())
    }

    /// A page of the account's search; `more` is how many came before.
    pub fn search(&self, query: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        self.page("audio.search", &[("q", query), ("auto_complete", "1")], more)
    }

    /// A page of the account's own music.
    pub fn list(&self, _list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        self.page("audio.get", &[], more)
    }

    fn page(&self, method: &str, with: &[(&str, &str)], more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let start: usize = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let (count, offset) = (PAGE.to_string(), start.to_string());
        let mut all = with.to_vec();
        all.extend([("count", count.as_str()), ("offset", offset.as_str())]);
        let v = self.call(method, &all, true)?;
        let items = v["items"].as_array().map_or(&[][..], Vec::as_slice);
        let hits = items.iter().filter_map(track).collect();
        Ok((hits, next(start, items.len(), v["count"].as_u64())))
    }

    /// The track's words with their lines' times as LRC, or plain; none when VK has none.
    pub fn lyrics(&self, id: &str) -> Result<Option<String>> {
        let audio = id.rsplitn(2, '_').last().filter(|_| id.matches('_').count() == 2).unwrap_or(id);
        let v = self.call("audio.getLyrics", &[("audio_id", audio)], true)?;
        Ok(words(&v["lyrics"]))
    }

    /// Downloads the track's own sound; refused when VK gives none of it to this asker.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        if !own_id(id) {
            return Err(Error::Refused("Not a VK track".into()));
        }
        let stem = dir.join(format!("vk-{id}"));
        let to = stem.with_extension("mp3");
        if to.is_file() {
            return Ok(to);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let v = self.call("audio.getById", &[("audios", id)], self.signed_in())?;
        let url = v[0]["url"].as_str().filter(|u| u.starts_with("https://")).ok_or(Error::Parse("no stream"))?;
        if url.contains(".m3u8") {
            return crate::hls::fetch(url, &[("User-Agent", AGENT)], &stem, progress);
        }
        crate::http::download(url, &[("User-Agent", AGENT)], &to, None, 4, progress).map(|_| to)
    }
}

/// Whether `id` is VK's own for a track: its owner, its number and, for some, its key.
pub fn own_id(id: &str) -> bool {
    let mut parts = id.split('_');
    let number = |p: Option<&str>| {
        p.is_some_and(|p| !p.is_empty() && p.trim_start_matches('-').bytes().all(|b| b.is_ascii_digit()))
    };
    number(parts.next()) && number(parts.next()) && parts.all(|k| k.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn track(t: &Value) -> Option<Hit> {
    let mut id = format!("{}_{}", t["owner_id"].as_i64()?, t["id"].as_i64()?);
    if let Some(key) = t["access_key"].as_str().filter(|k| !k.is_empty()) {
        id = format!("{id}_{key}");
    }
    let mut title = t["title"].as_str()?.to_owned();
    if let Some(sub) = t["subtitle"].as_str().filter(|s| !s.is_empty()) {
        title = format!("{title} ({sub})");
    }
    let thumb = &t["album"]["thumb"];
    let art = [&thumb["photo_600"], &thumb["photo_300"], &thumb["photo_270"]].into_iter().find_map(Value::as_str);
    Some(Hit {
        id,
        title,
        artist: t["artist"].as_str().unwrap_or_default().to_owned(),
        seconds: t["duration"].as_u64().unwrap_or(0) as u32,
        art: art.unwrap_or_default().to_owned(),
        isrc: None,
    })
}

/// VK's lyrics as LRC where its lines are timed, as plain lines where not.
fn words(lyrics: &Value) -> Option<String> {
    let timed: Vec<String> = lyrics["timestamps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let (ms, line) = (l["begin"].as_u64()?, l["line"].as_str().unwrap_or_default());
            Some(format!("[{:02}:{:02}.{:02}]{line}", ms / 60_000, ms / 1000 % 60, ms % 1000 / 10))
        })
        .collect();
    let plain: Vec<String> =
        lyrics["text"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(str::to_owned)).collect();
    let lines = if timed.is_empty() { plain } else { timed };
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Where the page after the one from `start` with `rows` starts: VK leaves out songs it will not give, so a short
/// page comes in the middle; the list ends on an empty page or at the total VK names.
fn next(start: usize, rows: usize, total: Option<u64>) -> Option<String> {
    let at = start + PAGE;
    (rows > 0 && total.is_none_or(|t| (at as u64) < t)).then(|| at.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_page_in_the_middle_goes_on_to_the_total() {
        assert_eq!(next(0, PAGE - 3, Some(1000)).as_deref(), Some(PAGE.to_string().as_str()));
        assert_eq!(next(0, PAGE - 3, None).as_deref(), Some(PAGE.to_string().as_str()));
        assert_eq!(next(PAGE, 5, Some(PAGE as u64 + 5)), None);
        assert_eq!(next(0, 0, Some(1000)), None);
    }
    use serde_json::json;

    #[test]
    fn reads_answers() {
        let t = json!({"owner_id": -2001, "id": 7, "access_key": "ab12", "title": "N", "subtitle": "Remix",
            "artist": "A", "duration": 201, "album": {"thumb": {"photo_300": "https://x/y.jpg"}}});
        let h = track(&t).unwrap();
        assert_eq!(
            (h.id.as_str(), h.title.as_str(), h.seconds, h.art.as_str()),
            ("-2001_7_ab12", "N (Remix)", 201, "https://x/y.jpg")
        );
        assert!(own_id(&h.id) && own_id("5_6") && !own_id("3135556") && !own_id("a_b") && !own_id("1_2_../x"));
        let timed = json!({"timestamps": [{"begin": 61_230, "line": "one"}, {"begin": 65_000, "line": ""}]});
        assert_eq!(words(&timed).as_deref(), Some("[01:01.23]one\n[01:05.00]"));
        assert_eq!(words(&json!({"text": ["a", "b"]})).as_deref(), Some("a\nb"));
        assert_eq!(words(&json!({})), None);
    }

    #[test]
    #[ignore = "asks VK itself"]
    fn live_chart_without_an_account() {
        let vk = Account::default();
        let chart = vk.chart().unwrap();
        assert!(chart.len() > 10, "{}", chart.len());
        assert!(chart.iter().all(|h| own_id(&h.id) && !h.title.is_empty()));
        let dir = std::env::temp_dir().join("vk-live");
        let got = chart.iter().take(12).find_map(|h| vk.fetch(&h.id, &dir, &|_, _| true).ok());
        let size = got.as_ref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
        assert!(size > 500_000, "no whole song came: {got:?} {size}");
    }
}
