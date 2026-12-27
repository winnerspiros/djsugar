//! Amazon Music, asked as its site asks it: a search of its catalogue for an account signed in on Amazon's page
//! inside the app. Its own sound is locked to its players, so the sound is the match elsewhere.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::http::{agent, read};
use crate::{Error, Hit, Result};

/// Signing in to Amazon Music: its page, the site, and the cookie that is the session.
pub const SIGN_IN: (&str, &str, &str) = ("https://music.amazon.com/forceSignIn", "music.amazon.com", "at-main");
const SITE: &str = "https://music.amazon.com";
/// The phone browser the sign-in page is, as which the session was made.
const AGENT: &str = "Mozilla/5.0 (Linux; Android 14; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Default)]
pub struct Account {
    /// The site's cookies, and what the site last said of the session they are.
    pass: Mutex<(String, Value)>,
}

impl Account {
    fn lock(&self) -> std::sync::MutexGuard<'_, (String, Value)> {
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

    /// Takes the sign-in page's cookies.
    pub fn sign_in(&self, cookies: &str) -> Result<()> {
        self.restore(cookies);
        self.renew().inspect_err(|_| self.sign_out())
    }

    /// Asks the site what session the cookies are.
    fn renew(&self) -> Result<()> {
        let cookies = self.lock().0.clone();
        let sent = agent()
            .get(&format!("{SITE}/config.json"))
            .header("Cookie", &cookies)
            .header("User-Agent", AGENT)
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .call();
        let v: Value = match read(sent)? {
            (200..=299, body) => {
                serde_json::from_str(&body).map_err(|_| Error::Parse("the session's page was not JSON"))?
            }
            (s, _) => return Err(Error::Status(s)),
        };
        let mut v = v;
        // The player now keeps its pass in a cookie of its own rather than in the session's page.
        if v["accessToken"].as_str().is_none_or(str::is_empty)
            && let Some(token) = cookie_token(&cookies)
        {
            v["accessToken"] = Value::String(token);
        }
        if v["accessToken"].as_str().is_none_or(str::is_empty) {
            // What the site did say of the session, without its words: for the log.
            let known = v["customerId"].as_str().is_some_and(|id| !id.is_empty());
            let region = v["siteRegion"].as_str().unwrap_or("?");
            return Err(Error::Refused(format!(
                "Amazon Music gave no pass (customer known: {known}, region {region})"
            )));
        }
        self.lock().1 = v;
        Ok(())
    }

    /// The first page of a search of the catalogue.
    pub fn search(&self, query: &str) -> Result<Vec<Hit>> {
        for first in [true, false] {
            if self.lock().1.is_null() {
                self.renew()?;
            }
            let (cookies, session) = self.lock().clone();
            let keyword = json!({
                "interface": "Web.TemplatesInterface.v1_0.Touch.SearchTemplateInterface.SearchKeywordClientInformation",
                "keyword": query,
            });
            let body = json!({
                "filter": r#"{"IsLibrary":["false"]}"#,
                "keyword": keyword.to_string(),
                "suggestedKeyword": query,
                "userHash": r#"{"level":"LIBRARY_MEMBER"}"#,
                "headers": headers(&session).to_string(),
            });
            let region = session["siteRegion"].as_str().unwrap_or("NA").to_ascii_lowercase();
            let sent = agent()
                .post(&format!("https://{region}.mesk.skill.music.a2z.com/api/showSearch"))
                .header("Cookie", &cookies)
                .header("User-Agent", AGENT)
                .header("Origin", SITE)
                .header("Referer", &format!("{SITE}/"))
                .header("Content-Type", "text/plain;charset=UTF-8")
                .config()
                .timeout_global(Some(TIMEOUT))
                .build()
                .send(body.to_string().as_str());
            match read(sent)? {
                (200..=299, body) => {
                    let v: Value = serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?;
                    let mut hits = Vec::new();
                    tracks(&v, &mut hits);
                    if !hits.is_empty() || !first {
                        return Ok(hits);
                    }
                }
                (401 | 403, _) if first => {}
                (s, _) => return Err(Error::Status(s)),
            }
            // A session that ran out answers with a page of no tracks: asked once more as a fresh one.
            self.lock().1 = Value::Null;
        }
        Ok(Vec::new())
    }
}

/// What the site sends along with each ask, of the session `s`.
/// The pass in the player's `am-token` cookie: the token itself, or a record holding it.
fn cookie_token(cookies: &str) -> Option<String> {
    let raw = cookies.split(';').find_map(|p| p.trim().strip_prefix("am-token="))?;
    let raw = raw.trim_matches('"');
    let mut text = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'%' => {
                let hex: Vec<u8> = bytes.by_ref().take(2).collect();
                let n = std::str::from_utf8(&hex).ok().and_then(|h| u8::from_str_radix(h, 16).ok())?;
                text.push(n);
            }
            b => text.push(b),
        }
    }
    let text = String::from_utf8(text).ok()?;
    let token = match serde_json::from_str::<Value>(&text) {
        Ok(v) if v.is_object() => {
            ["accessToken", "access_token", "token"].iter().find_map(|k| v[*k].as_str().map(str::to_owned))?
        }
        _ => text,
    };
    (!token.is_empty()).then_some(token)
}

fn headers(s: &Value) -> Value {
    let text = |key: &str| s[key].as_str().unwrap_or_default().to_owned();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    json!({
        "x-amzn-authentication": json!({
            "interface": "ClientAuthenticationInterface.v1_0.ClientTokenElement",
            "accessToken": text("accessToken"),
        }).to_string(),
        "x-amzn-csrf": json!({
            "interface": "CSRFInterface.v1_0.CSRFHeaderElement",
            "token": s["csrf"]["token"], "timestamp": s["csrf"]["ts"], "rndNonce": s["csrf"]["rnd"],
        }).to_string(),
        "x-amzn-device-model": "WEBPLAYER",
        "x-amzn-device-family": "WebPlayer",
        "x-amzn-device-width": "1920",
        "x-amzn-device-height": "1080",
        "x-amzn-device-id": text("deviceId"),
        "x-amzn-session-id": text("sessionId"),
        "x-amzn-user-agent": AGENT,
        "x-amzn-request-id": format!("{now:032x}"),
        "x-amzn-device-language": "en_US",
        "x-amzn-currency-of-preference": "USD",
        "x-amzn-os-version": "1.0",
        "x-amzn-application-version": text("version"),
        "x-amzn-device-time-zone": "UTC",
        "x-amzn-timestamp": now.to_string(),
        "x-amzn-music-domain": "music.amazon.com",
        "x-amzn-referer": "",
        "x-amzn-affiliate-tags": "",
        "x-amzn-ref-marker": "",
        "x-amzn-page-url": format!("{SITE}/search"),
        "x-amzn-weblab-id-overrides": "",
        "x-amzn-video-player-token": "",
        "x-amzn-feature-flags": "hd-supported,uhd-supported",
    })
}

/// A line of the page as text: the site sends some bare and some wrapped.
fn text(v: &Value) -> Option<&str> {
    v.as_str().or(v["text"].as_str()).filter(|t| !t.is_empty())
}

/// The track a link of the page leads to, by Amazon's own name for it.
fn linked(link: &str) -> Option<&str> {
    let path = link.split_once("music.amazon.com").map_or(link, |(_, path)| path);
    let own = |id: &&str| id.len() == 10 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    let asked = path.split_once("trackAsin=").map(|(_, rest)| rest.split('&').next().unwrap_or_default());
    asked
        .or_else(|| path.strip_prefix("/tracks/").map(|rest| rest.split(['?', '/']).next().unwrap_or_default()))
        .filter(own)
}

/// Every track anywhere on a page of the site: its rows nest differently from shelf to shelf.
fn tracks(v: &Value, out: &mut Vec<Hit>) {
    match v {
        Value::Object(o) => {
            let link = v["primaryLink"]["deeplink"].as_str().or(v["primaryTextLink"]["deeplink"].as_str());
            if let (Some(id), Some(title)) = (link.and_then(linked), text(&v["primaryText"])) {
                if !out.iter().any(|h| h.id == id) {
                    out.push(Hit {
                        id: id.to_owned(),
                        title: title.to_owned(),
                        artist: text(&v["secondaryText"]).or(text(&v["secondaryText1"])).unwrap_or_default().to_owned(),
                        seconds: 0,
                        art: v["image"].as_str().unwrap_or_default().to_owned(),
                        isrc: None,
                    });
                }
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
    #[test]
    fn the_pass_is_read_from_the_players_cookie() {
        assert_eq!(super::cookie_token("a=1; am-token=Atna%7Cabc; b=2").as_deref(), Some("Atna|abc"));
        assert_eq!(super::cookie_token("am-token=%7B%22accessToken%22%3A%22Atna%7Cx%22%7D").as_deref(), Some("Atna|x"));
        assert_eq!(super::cookie_token("am-token=; x=1"), None);
    }
    use super::*;

    #[test]
    fn reads_a_page() {
        let row = |link: &str, name: &str| {
            json!({"primaryText": {"text": name}, "secondaryText": "A", "image": "https://x/i.jpg",
                "primaryLink": {"deeplink": link}})
        };
        let v = json!({"methods": [{"template": {"widgets": [{"items": [
            row("/albums/B00CJJQL8E?trackAsin=B00CJJQXQ4&do=play", "One"),
            row("/tracks/B00CJJQXQ4", "One again"),
            row("/albums/B00CJJQL8E", "An album"),
            row("/tracks/../../etc", "Not one"),
        ]}]}}]});
        let mut hits = Vec::new();
        tracks(&v, &mut hits);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].id.as_str(), hits[0].title.as_str(), hits[0].artist.as_str()), ("B00CJJQXQ4", "One", "A"));
        assert!(headers(&json!({"csrf": {"token": "t"}}))["x-amzn-csrf"].as_str().unwrap().contains("\"t\""));
    }
}
