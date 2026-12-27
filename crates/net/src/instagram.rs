//! The music library Instagram lays under its reels, asked as its site asks it: a search, the sounds the account
//! saved, each track's own sound and picture. All of it takes an account, signed in on Instagram's page in the app.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::http::{agent, net, read};
use crate::{Error, Hit, Result};

/// Signing in to Instagram: its page, the site, and the cookie that is the session.
pub const SIGN_IN: (&str, &str, &str) = ("https://www.instagram.com/accounts/login/", "www.instagram.com", "sessionid");
pub const LIKED: &str = "liked";
/// Where the music library answers, both ways of asking: the site's own host answers music/ only with a page.
const API: &str = "https://i.instagram.com/api/v1";
/// Instagram's own site, as which it is asked.
const APP: &str = "936619743392459";
/// The phone browser the sign-in page is, as which the session was made.
const AGENT: &str = "Mozilla/5.0 (Linux; Android 14; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
/// Instagram's own app on a phone, which its music library may answer where it will not answer a browser.
const OWN_APP: &str = "567067343352427";
/// The app's version, that version's build number and the id of the screens it ships, which belong together:
/// an old version is sent to `web/unsupported_version/` in place of an answer.
const OWN_BUILD: (&str, &str, &str) =
    ("449.0.0.52.84", "1079242191", "799db3e387d7a21a19c72918b8698b6cd28a1516ade363792c100ed45a0f9f0b");
const TIMEOUT: Duration = Duration::from_secs(12);

/// Instagram asked the app's way of asking to prove the account: not asked that way again, by any of the app's
/// handles on the account, until signed in anew.
static CHALLENGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Instagram said the app's version is too old: confirming the account cannot mend that.
static OUTDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Instagram's page where the account is to be confirmed, as its challenge named it.
static CHECKPOINT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// Instagram's challenge named its page for a suspended or disabled account: nothing the app asks is answered
/// until the owner settles that in Instagram's own app, so nothing is asked until signed in anew.
static SUSPENDED: Suspension = Suspension::new();

/// A suspension of the account, kept on disk for the launches after until signed in anew. Found before the
/// songs' folder is known, it is written once it is; read once a launch, whatever is asked first.
struct Suspension {
    at: Mutex<Option<PathBuf>>,
    on: AtomicBool,
    read: AtomicBool,
}

impl Suspension {
    const fn new() -> Self {
        Self { at: Mutex::new(None), on: AtomicBool::new(false), read: AtomicBool::new(false) }
    }

    fn file(&self) -> Option<PathBuf> {
        self.at.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn keep_in(&self, dir: &Path) {
        let f = dir.join("instagram-suspended.txt");
        *self.at.lock().unwrap_or_else(PoisonError::into_inner) = Some(f.clone());
        if self.on.load(Ordering::Relaxed) {
            let _ = std::fs::write(f, "suspended");
        }
    }

    /// Marks the account suspended and keeps that; true when it was not yet.
    fn found(&self) -> bool {
        self.read.store(true, Ordering::Relaxed);
        let new = !self.on.swap(true, Ordering::Relaxed);
        if let Some(f) = self.file() {
            let _ = std::fs::write(f, "suspended");
        }
        new
    }

    /// Whether the account is suspended: this launch, or kept from one before (read once the folder is known).
    fn holds(&self) -> bool {
        if let Some(f) = self.file()
            && !self.read.swap(true, Ordering::Relaxed)
            && std::fs::read_to_string(f).is_ok_and(|kept| !kept.trim().is_empty())
            && !self.on.swap(true, Ordering::Relaxed)
        {
            crate::note(
                "instagram: the account was found suspended on an earlier launch; not asked until signed in anew",
            );
        }
        self.on.load(Ordering::Relaxed)
    }

    /// Signed in anew: asked again, on this launch and the next.
    fn cleared(&self) {
        self.read.store(true, Ordering::Relaxed);
        self.on.store(false, Ordering::Relaxed);
        if let Some(f) = self.file() {
            let _ = std::fs::remove_file(f);
        }
    }
}

/// Keeps a suspension of the account in `dir` for the launches after.
pub fn keep_in(dir: &std::path::Path) {
    SUSPENDED.keep_in(dir);
}

/// The one silent refresh of the session a launch makes when Instagram refuses it.
static REFRESHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether the owner is to be asked to confirm the account: 0 not, 1 to be asked, 2 asked or signed in since.
static CONFIRM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Whether Instagram has suspended or disabled the account this launch: nothing is asked of it until signed in
/// anew, so callers can pass it over without asking and logging the same refusal for every song.
pub fn account_suspended() -> bool {
    SUSPENDED.holds()
}

/// Whether Instagram refused the account even after its session was refreshed, and the owner has not yet been
/// asked to confirm it on Instagram's page.
pub fn wants_confirming() -> bool {
    CONFIRM.load(Ordering::Relaxed) == 1
}

/// The owner was asked to confirm the account: not asked again this launch.
pub fn confirm_asked() {
    CONFIRM.store(2, Ordering::Relaxed);
}

/// The page the sign-in opens: where Instagram named a page to confirm the account, that page once signed in.
pub fn sign_in_page() -> &'static str {
    static PAGE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    match CHECKPOINT.get() {
        Some(url) => PAGE.get_or_init(|| {
            crate::note(&format!("instagram: the sign-in opens on the page that confirms the account, {url}"));
            String::leak(confirm_page(url))
        }),
        None => SIGN_IN.0,
    }
}

/// Instagram's own app as which the app's way asks.
fn own_agent() -> String {
    format!(
        "Instagram {} Android (34/14; 480dpi; 1080x2340; samsung; SM-S918B; dm3q; qcom; en_US; {})",
        OWN_BUILD.0, OWN_BUILD.1
    )
}

/// Where a path of the music library is asked.
fn address(path: &str) -> String {
    format!("{API}/{}", path.trim_start_matches('/'))
}

/// What Instagram's challenge asks for: a newer app, or the account confirmed on the page it names.
#[derive(Debug, PartialEq, Eq)]
enum Challenge {
    Outdated(String),
    Checkpoint(String),
}

fn challenge(body: &str) -> Option<Challenge> {
    let v = serde_json::from_str::<Value>(body).ok()?;
    let c = &v["challenge"];
    let url = c["url"].as_str().filter(|u| u.starts_with("https://")).map(str::to_owned).or_else(|| {
        c["api_path"].as_str().filter(|p| p.starts_with('/')).map(|p| format!("https://i.instagram.com{p}"))
    })?;
    Some(if url.contains("unsupported_version") { Challenge::Outdated(url) } else { Challenge::Checkpoint(url) })
}

const SUSPENDED_WHY: &str =
    "Instagram has suspended or disabled the account: it is settled only in Instagram's own app";

/// Whether a challenge's page is Instagram's word that the account is suspended or disabled, not a check to pass.
fn suspended(url: &str) -> bool {
    url.contains("/accounts/suspended") || url.contains("/accounts/disabled")
}

/// The sign-in page that goes on to `checkpoint` once signed in: the sign-in page starts a fresh session.
fn confirm_page(checkpoint: &str) -> String {
    let path = checkpoint.splitn(4, '/').nth(3).map_or(String::new(), |p| format!("/{p}"));
    format!("{}?next={}", SIGN_IN.0, crate::soundcloud::encode(&path))
}

/// Says `line` once a launch for each `key`: the same refusal comes for every song asked.
fn once(key: String, line: &str) {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if !said.contains(&key) {
        said.push(key);
        crate::note(line);
    }
}

/// Answers made up for tests, by path, in place of the net.
#[cfg(test)]
type Fake = fn(&str) -> Result<Value>;

#[derive(Debug, Default)]
pub struct Account {
    cookies: Mutex<String>,
    /// Where each track seen had its sound: the links run out, so they are asked again when they fail.
    sounds: Mutex<HashMap<String, String>>,
    #[cfg(test)]
    fake: Option<Fake>,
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
        SUSPENDED.cleared();
        if CONFIRM.swap(2, Ordering::Relaxed) == 1 {
            crate::note("instagram: signed in again, so it is no longer taken as refused");
        }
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
        // A session an earlier launch found suspended is still: nothing asked until signed in anew.
        if SUSPENDED.holds() {
            return Err(Error::Refused(SUSPENDED_WHY.into()));
        }
        match self.ask_as(AGENT, APP, path, form) {
            Err(first @ (Error::Refused(_) | Error::Parse(_)))
                if self.signed_in() && !CHALLENGED.load(Ordering::Relaxed) =>
            {
                self.ask_as(&own_agent(), OWN_APP, path, form).map_err(|second| match second {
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
                    Error::Parse(_) => first,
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
        #[cfg(test)]
        if let Some(fake) = self.fake {
            let _ = (agent_name, form);
            return fake(&format!("{app} {path}"));
        }
        let url = address(path);
        let headers =
            if app == OWN_APP { app_headers(&cookies, agent_name) } else { web_headers(&cookies, agent_name) };
        let sent = match form {
            Some(form) => {
                let body: Vec<String> =
                    form.iter().map(|(k, v)| format!("{k}={}", crate::soundcloud::encode(v))).collect();
                let mut ask = agent().post(&url).header("Content-Type", "application/x-www-form-urlencoded");
                for (k, v) in &headers {
                    ask = ask.header(*k, v.as_str());
                }
                ask.config().timeout_global(Some(TIMEOUT)).build().send(body.join("&").as_str())
            }
            None => {
                let mut ask = agent().get(&url);
                for (k, v) in &headers {
                    ask = ask.header(*k, v.as_str());
                }
                ask.config().timeout_global(Some(TIMEOUT)).build().call()
            }
        };
        let mut answer = sent.map_err(net)?;
        let status = answer.status().as_u16();
        let kind = answer.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
        let body = answer.body_mut().with_config().limit(32 << 20).read_to_string().map_err(net)?;
        let stem = path.split('?').next().unwrap_or(path);
        let way = if app == OWN_APP { "as the app" } else { "as the site" };
        let told = |why: &str, key: &str| {
            // The one line that tells, from a phone log, which part of the request Instagram took against it.
            let names: Vec<&str> = headers.iter().map(|(k, _)| *k).collect();
            once(
                format!("{way} {stem} {status} {key}"),
                &format!(
                    "instagram: asked {way}, {url} answered with {status} ({kind}): {why}; sent {}",
                    names.join(", ")
                ),
            );
        };
        if let Some(c) = (400..=499).contains(&status).then(|| challenge(&body)).flatten() {
            match &c {
                Challenge::Outdated(url) => {
                    OUTDATED.store(true, Ordering::Relaxed);
                    once(
                        format!("old {url}"),
                        &format!("instagram: it says this app's version is out of date ({url})"),
                    );
                }
                Challenge::Checkpoint(url) if suspended(url) => {
                    if SUSPENDED.found() {
                        crate::note(&format!(
                            "instagram: {SUSPENDED_WHY} ({url}), so it is not asked again until signed in anew"
                        ));
                    }
                }
                Challenge::Checkpoint(url) => {
                    let _ = CHECKPOINT.set(url.clone());
                    once(format!("check {url}"), &format!("instagram: it asks the account to be confirmed at {url}"));
                }
            }
        }
        let read = judged(&body);
        match (status, read) {
            (200..=299, Ok(v)) => Ok(v),
            // A page is not a word on the account: a wrong address or a host that does not serve this.
            (_, Err(why)) if why.starts_with("not JSON") => {
                told(&why, "page");
                Err(Error::Parse("Instagram answered with a page, not its data"))
            }
            (200..=299 | 400..=499, Err(why)) => {
                told(&why, &why);
                Err(Error::Refused(format!("{status} to {stem}: {why}")))
            }
            (400..=499, Ok(_)) => {
                told(&raw(&body), "body");
                Err(Error::Refused(format!("{status} to {stem}: {}", raw(&body))))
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
        let answer = self.found_refreshed(format!("{artist} {title}").trim())?;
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

    /// [`Self::found`], and where Instagram refuses the signed-in account, once a launch the session is refreshed
    /// and asked again; refused still, the owner is to be asked to confirm the account on Instagram's page.
    fn found_refreshed(&self, query: &str) -> Result<Value> {
        let why = match self.found(query) {
            Err(Error::Refused(why)) if self.signed_in() && !SUSPENDED.holds() => why,
            answer => return answer,
        };
        if !REFRESHED.swap(true, Ordering::Relaxed) {
            let began = std::time::Instant::now();
            crate::note(&format!("instagram: the account was refused ({why}), so its session is refreshed once"));
            match self.refresh() {
                Ok(()) => crate::note(&format!(
                    "instagram: session refreshed in {} ms, asked once more",
                    began.elapsed().as_millis()
                )),
                Err(e) => crate::note(&format!("instagram: the session could not be refreshed: {e}")),
            }
            match self.found(query) {
                Err(Error::Refused(again)) => {
                    crate::note(&format!("instagram: refused after the refresh too: {again}"))
                }
                answer => {
                    crate::note("instagram: the refreshed session was answered");
                    return answer;
                }
            }
        }
        if OUTDATED.load(Ordering::Relaxed) {
            once("outdated".into(), "instagram: refused for the app's version, so the owner is not asked to confirm");
        } else if CONFIRM.compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            crate::note("instagram: still refused, so the owner is asked once to confirm the account on its page");
        }
        Err(Error::Refused(why))
    }

    /// Takes the csrftoken Instagram's site sets for the session in place of the one it was made with, which
    /// Instagram may have turned. The session itself is kept: only the owner can renew that, on Instagram's page.
    fn refresh(&self) -> Result<()> {
        let token = self.fresh_token()?;
        let cookies = self.held();
        let mut parts: Vec<String> = cookies
            .split(';')
            .map(str::trim)
            .filter(|p| !p.is_empty() && !p.starts_with("csrftoken="))
            .map(str::to_owned)
            .collect();
        parts.push(format!("csrftoken={token}"));
        self.restore(&parts.join("; "));
        Ok(())
    }

    fn fresh_token(&self) -> Result<String> {
        #[cfg(test)]
        if let Some(fake) = self.fake {
            return fake("refresh").map(|v| v.as_str().unwrap_or_default().to_owned());
        }
        let sent = agent()
            .get("https://www.instagram.com/")
            .header("User-Agent", AGENT)
            .header("Cookie", &self.held())
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .call();
        let set =
            match &sent {
                Ok(r) => r.headers().get_all("set-cookie").iter().filter_map(|h| h.to_str().ok()).find_map(|c| {
                    c.strip_prefix("csrftoken=").map(|v| v.split(';').next().unwrap_or_default().to_owned())
                }),
                Err(_) => None,
            };
        match (read(sent)?, set) {
            ((200..=399, _), Some(token)) if !token.is_empty() => Ok(token),
            ((200..=399, _), _) => Err(Error::Parse("no csrftoken set")),
            ((s, _), _) => Err(Error::Status(s)),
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
        if let Some(Ok(file)) =
            crate::ahead::download_kept(dir, &format!("ig-{id}"), &[("User-Agent", AGENT)], progress)
        {
            return Ok(file);
        }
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

    /// Gets the front of a sound its search gave the link of, ahead of a tap: the bytes got. Nothing is asked of
    /// Instagram itself; a sound with no link known waits for the tap.
    pub fn ahead(&self, id: &str, dir: &Path) -> Result<u64> {
        let to = dir.join(format!("ig-{id}.m4a"));
        if to.is_file() || crate::ahead::kept(dir, &format!("ig-{id}")) {
            return Ok(0);
        }
        let Some(url) = self.sounds.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned() else {
            return Ok(0);
        };
        std::fs::create_dir_all(dir).map_err(net)?;
        crate::ahead::front(&url, &[("User-Agent", AGENT)], &to, std::time::Duration::from_secs(3600))
    }
}

/// The name this phone goes by for as long as the app runs.
/// What the site's own pages send with each request to its API, as the browser the session was made in.
fn web_headers(cookies: &str, agent_name: &str) -> Vec<(&'static str, String)> {
    let jar = jar(cookies);
    let csrf = cookie(cookies, "csrftoken").to_owned();
    vec![
        ("User-Agent", agent_name.to_owned()),
        ("X-IG-App-ID", APP.to_owned()),
        ("X-CSRFToken", csrf),
        ("X-ASBD-ID", "129477".to_owned()),
        ("X-IG-WWW-Claim", "0".to_owned()),
        ("X-Requested-With", "XMLHttpRequest".to_owned()),
        ("Accept", "*/*".to_owned()),
        // Its refusals come in the language asked for: English reads in the log, whatever the phone's.
        ("Accept-Language", "en-US,en;q=0.9".to_owned()),
        ("Referer", "https://www.instagram.com/".to_owned()),
        ("Origin", "https://www.instagram.com".to_owned()),
        ("Sec-Fetch-Dest", "empty".to_owned()),
        ("Sec-Fetch-Mode", "cors".to_owned()),
        ("Sec-Fetch-Site", "same-site".to_owned()),
        ("Cookie", jar),
    ]
}

/// What Instagram's own app sends: the session as a token rather than cookies, and what it says of the phone.
fn app_headers(cookies: &str, agent_name: &str) -> Vec<(&'static str, String)> {
    let (user, session) = (cookie(cookies, "ds_user_id"), cookie(cookies, "sessionid"));
    // The app's token carries the session as Instagram gave it, not as the cookie spells it.
    let session = crate::tidal::decode(session);
    let token = serde_json::json!({"ds_user_id": user, "sessionid": session, "should_use_header_over_cookies": true});
    let bearer = format!("Bearer IGT:2:{}", crate::audiomack::base64(token.to_string().as_bytes()));
    let android = format!("android-{}", &device().replace('-', "")[..16]);
    vec![
        ("User-Agent", agent_name.to_owned()),
        ("X-IG-App-ID", OWN_APP.to_owned()),
        ("X-Bloks-Version-Id", OWN_BUILD.2.to_owned()),
        ("X-CSRFToken", cookie(cookies, "csrftoken").to_owned()),
        ("Authorization", bearer),
        ("IG-U-DS-USER-ID", user.to_owned()),
        ("IG-INTENDED-USER-ID", user.to_owned()),
        ("X-IG-Device-ID", device().to_owned()),
        ("X-IG-Android-ID", android),
        ("X-IG-Capabilities", "3brTv10=".to_owned()),
        ("X-IG-Connection-Type", "WIFI".to_owned()),
        ("X-IG-App-Locale", "en_US".to_owned()),
        ("X-IG-Device-Locale", "en_US".to_owned()),
        ("X-IG-WWW-Claim", "0".to_owned()),
        ("X-MID", cookie(cookies, "mid").to_owned()),
        ("Accept-Language", "en-US".to_owned()),
    ]
}

/// The value of one cookie as the sign-in page held it.
fn cookie<'a>(cookies: &'a str, name: &str) -> &'a str {
    cookies.split(';').find_map(|p| p.trim().strip_prefix(name).and_then(|r| r.strip_prefix('='))).map_or("", str::trim)
}

/// The cookies as one header: each once, the last kept, joined as browsers join them.
fn jar(cookies: &str) -> String {
    let mut kept: Vec<(&str, &str)> = Vec::new();
    for (name, value) in cookies.split(';').filter_map(|p| p.trim().split_once('=')) {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        kept.retain(|(n, _)| *n != name);
        kept.push((name, value.trim()));
    }
    kept.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; ")
}

/// An answer read: its JSON where Instagram answered, else why not, with its status and message where it gave
/// them and the start of the body where it gave no JSON.
fn judged(body: &str) -> std::result::Result<Value, String> {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return Err(format!("not JSON: {}", raw(body))) };
    let message = v["message"].as_str().unwrap_or("");
    match v["status"].as_str() {
        Some("fail") => Err(format!("status fail, message \"{message}\"")),
        _ if v.get("status").is_none() && !message.is_empty() => Err(format!("message \"{message}\"")),
        _ => Ok(v),
    }
}

/// The first 200 bytes of a body, cut where a letter ends, on one line.
fn raw(body: &str) -> String {
    let mut end = body.len().min(200);
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    format!("\"{}\"", body[..end].replace(['\n', '\r'], " "))
}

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
                    isrc: None,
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
    fn a_suspension_holds_on_the_next_launch_whatever_comes_first() {
        let dir = std::env::temp_dir().join(format!("ig-suspended-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // Found before the songs' folder is known: written once it is.
        let first = Suspension::new();
        assert!(first.found() && !first.found(), "said once");
        first.keep_in(&dir);
        // The next launch asks before the folder is known, then after: the kept suspension holds from then on.
        let next = Suspension::new();
        assert!(!next.holds(), "nothing to read yet, and the read is not spent");
        next.keep_in(&dir);
        assert!(next.holds() && next.holds());
        // Signed in anew: asked again, and so on the launch after.
        next.cleared();
        let after = Suspension::new();
        after.keep_in(&dir);
        assert!(!next.holds() && !after.holds());
        let _ = std::fs::remove_dir_all(&dir);
    }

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
    fn a_refused_account_is_refreshed_once_then_the_owner_is_asked_once() {
        fn refused(asked: &str) -> Result<Value> {
            match asked {
                "refresh" => Ok(json!("new")),
                a if a.starts_with(OWN_APP) => Err(Error::Refused("400 to x: challenge_required".into())),
                _ => Err(Error::Refused("200 to x: Something went wrong. Try again.".into())),
            }
        }
        let account = Account { fake: Some(refused), ..Account::default() };
        account.restore("sessionid=s; csrftoken=old; mid=m");
        assert!(account.timed_words("a", "b", 200.0).is_err());
        assert!(account.held().contains("csrftoken=new") && !account.held().contains("old"), "refreshed once");
        assert!(wants_confirming(), "refused after the refresh, the owner is asked");
        confirm_asked();
        assert!(account.timed_words("a", "b", 200.0).is_err());
        assert!(!wants_confirming(), "asked once a launch only");
        assert!(REFRESHED.load(Ordering::Relaxed), "and refreshed no more");
        fn answered(asked: &str) -> Result<Value> {
            match asked {
                a if a.contains("current_user") => Ok(json!({"user": {"username": "ann"}})),
                _ => Ok(json!({"items": [{"track": {"id": "1", "title": "b", "duration_in_ms": 200_000,
                    "lyrics": {"phrases": [{"phrase": "la", "start_time_in_ms": 1000},
                    {"phrase": "da", "start_time_in_ms": 2000}]}}}]})),
            }
        }
        let signed = Account { fake: Some(answered), ..Account::default() };
        CHALLENGED.store(true, Ordering::Relaxed);
        assert_eq!(signed.sign_in("sessionid=t").unwrap(), "ann");
        assert!(!CHALLENGED.load(Ordering::Relaxed), "signing in clears the refusal");
        assert_eq!(signed.timed_words("a", "b", 200.0).unwrap().as_deref(), Some("[00:01.00]la\n[00:02.00]da"));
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

    #[test]
    fn the_site_is_asked_as_its_pages_ask_it() {
        let held = "datr=a; csrftoken=TOK; ds_user_id=42; sessionid=42%3Aabc%3A1; csrftoken=NEW";
        let h = web_headers(held, AGENT);
        let get = |k: &str| h.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("X-IG-App-ID"), Some(APP));
        assert_eq!(get("X-CSRFToken"), Some("TOK"));
        assert_eq!(get("Cookie"), Some("datr=a; ds_user_id=42; sessionid=42%3Aabc%3A1; csrftoken=NEW"));
        for k in ["X-ASBD-ID", "X-IG-WWW-Claim", "X-Requested-With", "Referer", "Origin", "Sec-Fetch-Site"] {
            assert!(get(k).is_some(), "{k}");
        }
        assert!(get("Accept-Language").is_some_and(|l| l.starts_with("en")));
        assert!(get("Authorization").is_none());
    }

    #[test]
    fn both_ways_ask_the_music_host_once_slashed() {
        assert_eq!(address("music/search_v2/"), "https://i.instagram.com/api/v1/music/search_v2/");
        assert_eq!(address("/music/x/?query=a%20b"), "https://i.instagram.com/api/v1/music/x/?query=a%20b");
        assert!(!address("/a").contains("v1//"));
    }

    #[test]
    fn the_app_is_a_current_build_in_one_place() {
        let agent = own_agent();
        assert!(agent.starts_with(&format!("Instagram {} Android (", OWN_BUILD.0)), "{agent}");
        assert!(agent.ends_with(&format!("; {})", OWN_BUILD.1)), "{agent}");
        let major: u32 = OWN_BUILD.0.split('.').next().unwrap().parse().unwrap();
        assert!(major >= 449, "older builds are sent to unsupported_version");
        let h = app_headers("ds_user_id=1; sessionid=s", &agent);
        let get = |k: &str| h.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!((get("X-IG-App-ID"), get("X-Bloks-Version-Id")), (Some(OWN_APP), Some(OWN_BUILD.2)));
        assert_eq!(OWN_BUILD.2.len(), 64);
    }

    #[test]
    fn a_challenge_tells_an_old_app_from_a_page_to_confirm() {
        let old = r#"{"message":"challenge_required","challenge":{"url":"https://i.instagram.com/web/unsupported_version/",
            "api_path":"/web/unsupported_version/"},"status":"fail"}"#;
        let url = "https://i.instagram.com/web/unsupported_version/".to_owned();
        assert_eq!(challenge(old), Some(Challenge::Outdated(url)));
        let check =
            r#"{"message":"challenge_required","challenge":{"api_path":"/challenge/123/AbC/"},"status":"fail"}"#;
        let page = "https://i.instagram.com/challenge/123/AbC/".to_owned();
        assert_eq!(challenge(check), Some(Challenge::Checkpoint(page.clone())));
        assert_eq!(challenge(r#"{"message":"challenge_required","status":"fail"}"#), None);
        assert_eq!(challenge("<html>"), None);
        assert_eq!(confirm_page(&page), "https://www.instagram.com/accounts/login/?next=%2Fchallenge%2F123%2FAbC%2F");
        assert!(suspended("https://www.instagram.com/accounts/suspended/"), "a suspended account is no check to pass");
        assert!(suspended("https://www.instagram.com/accounts/disabled/"));
        assert!(!suspended(&page), "a real checkpoint is still offered to confirm");
    }

    #[test]
    fn the_app_carries_the_session_unspelled_in_its_token() {
        let h = app_headers("ds_user_id=42; sessionid=42%3Aabc", &own_agent());
        let bearer = &h.iter().find(|(n, _)| *n == "Authorization").unwrap().1;
        assert_eq!(&bearer[..13], "Bearer IGT:2:");
        assert!(h.iter().all(|(n, _)| *n != "Cookie"));
        assert_eq!(crate::tidal::decode("42%3Aabc"), "42:abc");
    }

    #[test]
    fn a_refusal_tells_its_status_message_or_start() {
        let greek = r#"{"message":"\u039a\u03ac\u03c4\u03b9 \u03c0\u03ae\u03b3\u03b5","status":"fail"}"#;
        assert_eq!(
            judged(greek).unwrap_err(),
            "status fail, message \"\u{39a}\u{3ac}\u{3c4}\u{3b9} \u{3c0}\u{3ae}\u{3b3}\u{3b5}\""
        );
        assert_eq!(judged(r#"{"message":"Please wait"}"#).unwrap_err(), "message \"Please wait\"");
        assert!(judged(r#"{"items":[],"status":"ok"}"#).is_ok());
        let page = format!("<html>\n{}", "\u{3b1}".repeat(150));
        let why = judged(&page).unwrap_err();
        assert!(why.starts_with("not JSON: \"<html> "), "{why}");
        assert!(why.len() <= 200 + 14);
    }
}
