//! A TIDAL account: signed in with TIDAL's device sign-in (a code the browser confirms, no page to come back
//! from), then its tracks, playlists and search through the player's API; a subscriber's tracks stream whole.
//! Signed out, the catalogue is Deezer's and the sound of a track its match elsewhere.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::http::{agent, net, read};
use crate::{Error, Heard, Hit, Played, Result};

/// A TIDAL player's client, as tiddl signs in with: given the device sign-in and the playback answers, which
/// a developer.tidal.com app is not, whose page with a loopback return was turned away on the phone.
const CLIENT: &str = "4N3n6Q1x95LL5K7p";
const SECRET: &str = "oKOXfJW371cX6xaZ0PyhgGNBdNLlBZd4AKKYougMjik=";
const SCOPES: &str = "r_usr w_usr w_sub";
const DEVICE: &str = "https://auth.tidal.com/v1/oauth2/device_authorization";
const TOKEN: &str = "https://auth.tidal.com/v1/oauth2/token";
/// The player's own API: the account, its lists, the search and the playback answers.
const PLAY: &str = "https://api.tidal.com/v1";
/// The manifest kind holding one whole file, and the DASH kind holding the parts of one.
const BTS: &str = "application/vnd.tidal.bts";
const DASH: &str = "application/dash+xml";
/// How many rows a page holds.
const PAGE: u32 = 25;
pub const LIST: &str = "playlist:";
pub const LIKED: &str = "liked";
pub const LISTS: &str = "playlists";
const TIMEOUT: Duration = Duration::from_secs(12);

/// The refresh token, the access token with when it runs out, the account's country and its user ID.
type Pass = (String, String, Option<Instant>, String, String);

/// The best sound an account streams of TIDAL's own files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tier {
    /// None: its tracks play as their match elsewhere.
    #[default]
    Matched,
    /// AAC at 320 kb/s.
    High,
    Lossless,
}

/// The tier a subscription reply names by its best sound.
fn tier_of(v: &Value) -> Tier {
    match v["highestSoundQuality"].as_str().unwrap_or_default() {
        "LOSSLESS" | "HI_RES" | "HI_RES_LOSSLESS" => Tier::Lossless,
        "HIGH" => Tier::High,
        _ => Tier::Matched,
    }
}

/// Cloned, it is the same account: one sign-in, shared by every thread that asks.
#[derive(Clone, Debug, Default)]
pub struct Account {
    pass: Arc<Mutex<Pass>>,
    tier: Arc<Mutex<Option<Tier>>>,
}

impl Account {
    fn lock(&self) -> std::sync::MutexGuard<'_, Pass> {
        self.pass.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn signed_in(&self) -> bool {
        !self.lock().0.is_empty()
    }

    pub fn sign_out(&self) {
        *self.lock() = Default::default();
        *self.tier.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The best sound the account streams: asked once a sign-in and kept; a failed ask is made again next time,
    /// meanwhile taken for the usual subscription's.
    pub fn tier(&self) -> Tier {
        if let Some(t) = self.tier_known() {
            return t;
        }
        let me = self.lock().4.clone();
        let Ok(v) = self.api(&format!("{PLAY}/users/{me}/subscription")) else { return Tier::Lossless };
        let t = tier_of(&v);
        crate::note(&format!("tidal: the account streams {t:?}"));
        *self.tier.lock().unwrap_or_else(PoisonError::into_inner) = Some(t);
        t
    }

    /// The tier asked already, without asking.
    pub fn tier_known(&self) -> Option<Tier> {
        *self.tier.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The refresh token, the account's country and user ID to keep for the next start.
    pub fn kept(&self) -> String {
        let p = self.lock();
        format!("{}\n{}\n{}", p.0, p.3, p.4)
    }

    pub fn restore(&self, saved: &str) {
        let mut lines = saved.lines().map(str::trim);
        let mut p = self.lock();
        p.0 = lines.next().unwrap_or_default().to_owned();
        p.3 = lines.next().unwrap_or_default().to_owned();
        p.4 = lines.next().unwrap_or_default().to_owned();
    }

    /// Signs in with TIDAL's device sign-in: `open` shows the page that confirms the code, which is asked
    /// after until the account says yes or no, the code runs out, or `stop` says the wait is given up. The
    /// account's name.
    pub fn sign_in(&self, open: impl FnOnce(&str, &str), stop: impl Fn() -> bool) -> Result<String> {
        let sent = agent()
            .post(DEVICE)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .send(form(&[("client_id", CLIENT), ("scope", SCOPES)]));
        let v: Value = match read(sent)? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?,
            (s, body) => return Err(Error::Refused(format!("TIDAL gave no sign-in code ({s}: {})", said(&body)))),
        };
        let code = v["deviceCode"].as_str().ok_or(Error::Parse("no device code"))?.to_owned();
        let user = v["userCode"].as_str().unwrap_or_default();
        let page = v["verificationUriComplete"].as_str().unwrap_or("link.tidal.com");
        let page = if page.starts_with("http") { page.to_owned() } else { format!("https://{page}") };
        let every = Duration::from_secs(v["interval"].as_u64().unwrap_or(2).max(1));
        let until = Instant::now() + Duration::from_secs(v["expiresIn"].as_u64().unwrap_or(300));
        crate::note(&format!("tidal: sign-in code {user} opened at {page}"));
        open(&page, user);
        while Instant::now() < until {
            std::thread::sleep(every);
            if stop() {
                return Err(Error::Refused("cancelled".into()));
            }
            let q = [
                ("client_id", CLIENT),
                ("device_code", &code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("scope", SCOPES),
            ];
            match self.token(&q) {
                Ok(name) => return Ok(name),
                Err(Error::Refused(why)) if why == "authorization_pending" => {}
                Err(e) => return Err(e),
            }
        }
        Err(Error::Refused(format!("the code {user} ran out before it was confirmed")))
    }

    /// Asks for a token; the account's name when the answer says it. A refusal carries TIDAL's own error.
    fn token(&self, q: &[(&str, &str)]) -> Result<String> {
        let basic = crate::audiomack::base64(format!("{CLIENT}:{SECRET}").as_bytes());
        let sent = agent()
            .post(TOKEN)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Authorization", &format!("Basic {basic}"))
            .config()
            .timeout_global(Some(TIMEOUT))
            .build()
            .send(form(q));
        let v: Value = match read(sent)? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))?,
            (400 | 401, body) => {
                let v: Value = serde_json::from_str(&body).unwrap_or_default();
                let error = v["error"].as_str().unwrap_or_default();
                if error == "authorization_pending" {
                    return Err(Error::Refused(error.into()));
                }
                return Err(Error::Refused(format!("TIDAL refused the sign-in: {}", said(&body))));
            }
            (s, _) => return Err(Error::Status(s)),
        };
        let access = v["access_token"].as_str().ok_or(Error::Parse("no token"))?.to_owned();
        let life = Duration::from_secs(v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60));
        let u = &v["user"];
        let mut p = self.lock();
        if let Some(r) = v["refresh_token"].as_str() {
            p.0 = r.to_owned();
        }
        p.1 = access;
        p.2 = Some(Instant::now() + life);
        if let Some(c) = u["countryCode"].as_str() {
            p.3 = c.to_owned();
        }
        if let Some(id) = u["userId"].as_u64() {
            p.4 = id.to_string();
        }
        Ok(["firstName", "username", "email"]
            .iter()
            .find_map(|k| u[k].as_str().filter(|s| !s.is_empty()))
            .unwrap_or("")
            .into())
    }

    /// A GET on the player's API with the account's pass and its country.
    fn api(&self, url: &str) -> Result<Value> {
        let fresh = self.lock().2.is_some_and(|t| Instant::now() < t);
        if !fresh {
            let refresh = self.lock().0.clone();
            self.token(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
                ("client_id", CLIENT),
                ("scope", SCOPES),
            ])
            .map_err(|_| Error::Refused("TIDAL signed you out. Sign in again".into()))?;
            // An account kept before its country and ID were: asked for once here, kept from then on. The want is
            // a bool of its own: no lock may be held across the ask, which locks again.
            let wants = {
                let p = self.lock();
                p.3.is_empty() || p.4.is_empty()
            };
            if wants && let Ok(me) = self.call(&format!("{PLAY}/sessions")) {
                let mut p = self.lock();
                p.3 = me["countryCode"].as_str().unwrap_or_default().to_owned();
                p.4 = me["userId"].as_u64().map(|i| i.to_string()).unwrap_or_default();
            }
        }
        let cc = self.lock().3.clone();
        let url = if cc.is_empty() {
            url.to_owned()
        } else {
            format!("{url}{}countryCode={cc}", if url.contains('?') { '&' } else { '?' })
        };
        self.call(&url)
    }

    fn call(&self, url: &str) -> Result<Value> {
        let access = self.lock().1.clone();
        let req =
            agent().get(url).header("Authorization", &format!("Bearer {access}")).header("Accept", "application/json");
        let sent = req.config().timeout_global(Some(TIMEOUT)).build().call();
        match read(sent)? {
            (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
            (401, _) => Err(Error::Refused("TIDAL signed you out. Sign in again".into())),
            (s, _) => Err(Error::Status(s)),
        }
    }

    /// A page of the kept tracks, the playlists, or one playlist; `more` is the next page's offset.
    pub fn list(&self, list: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let from: u32 = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let me = self.lock().4.clone();
        let path = match list.strip_prefix(LIST) {
            Some(id) => format!("playlists/{id}/tracks"),
            // The account's own playlists and those it keeps of others, as TIDAL's app lists them.
            None if list == LISTS => format!("users/{me}/playlistsAndFavoritePlaylists"),
            None => format!("users/{me}/favorites/tracks"),
        };
        let v = self.api(&format!("{PLAY}/{path}?limit={PAGE}&offset={from}&order=DATE&orderDirection=DESC"))?;
        let items = v["items"].as_array().map_or(&[][..], Vec::as_slice);
        let hits = if list == LISTS {
            items.iter().filter_map(|i| playlist(if i["playlist"].is_object() { &i["playlist"] } else { i })).collect()
        } else {
            // A kept track comes as its row under "item"; a playlist's rows are the tracks themselves.
            items.iter().filter_map(|i| hit(if i["item"].is_object() { &i["item"] } else { i })).collect()
        };
        let total = v["totalNumberOfItems"].as_u64().unwrap_or(0);
        Ok((hits, (u64::from(from) + u64::from(PAGE) < total).then(|| (from + PAGE).to_string())))
    }

    /// The account's history for Flow, a page of each: kept tracks with when they were kept, kept albums' and
    /// artists' names, and the tracks of the mixes TIDAL makes of its listening (My Mix and the rest).
    pub fn history(&self) -> Result<Vec<Played>> {
        let me = self.lock().4.clone();
        let fav = |what: &str| {
            self.api(&format!("{PLAY}/users/{me}/favorites/{what}?limit=50&order=DATE&orderDirection=DESC"))
        };
        let mut out = Vec::new();
        for i in fav("tracks")?["items"].as_array().into_iter().flatten() {
            out.extend(played(&i["item"], crate::epoch(i["created"].as_str().unwrap_or_default()), Heard::Liked));
        }
        for what in ["albums", "artists"] {
            for i in fav(what).ok().iter().flat_map(|v| v["items"].as_array()).flatten() {
                let item = &i["item"];
                let name = if what == "artists" { &item["name"] } else { &item["artist"]["name"] };
                out.extend(name.as_str().filter(|n| !n.is_empty()).map(|n| Played {
                    artist: n.to_owned(),
                    title: String::new(),
                    isrc: String::new(),
                    seconds: 0,
                    at: crate::epoch(i["created"].as_str().unwrap_or_default()),
                    how: Heard::Top,
                }));
            }
        }
        let page = self.api(&format!("{PLAY}/pages/my_collection_my_mixes?deviceType=BROWSER&locale=en_US")).ok();
        let mut mixes: Vec<String> = Vec::new();
        mix_ids(page.as_ref().unwrap_or(&Value::Null), &mut mixes);
        for id in mixes.iter().take(4) {
            let items = self.api(&format!("{PLAY}/mixes/{id}/items?limit=25")).ok();
            for i in items.iter().flat_map(|v| v["items"].as_array()).flatten() {
                out.extend(played(&i["item"], 0, Heard::Top));
            }
        }
        Ok(out)
    }

    /// A page of TIDAL's own search, whose rows are TIDAL's own ids: what a signed-in account can stream.
    pub fn search(&self, q: &str, more: Option<&str>) -> Result<(Vec<Hit>, Option<String>)> {
        let from: u32 = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let v =
            self.api(&format!("{PLAY}/search?query={}&limit={PAGE}&offset={from}", crate::soundcloud::encode(q)))?;
        let found = &v["tracks"];
        let hits = found["items"].as_array().map_or(&[][..], Vec::as_slice).iter().filter_map(hit).collect();
        let total = found["totalNumberOfItems"].as_u64().unwrap_or(0);
        let more = (u64::from(from) + u64::from(PAGE) < total).then(|| (from + PAGE).to_string());
        Ok((hits, more))
    }

    /// The playlists TIDAL's search finds for `q` (its charts among them), as list hits to open with [`Self::list`].
    pub fn find_playlists(&self, q: &str) -> Result<Vec<Hit>> {
        let v = self.api(&format!("{PLAY}/search/playlists?query={}&limit=10", crate::soundcloud::encode(q)))?;
        Ok(v["items"].as_array().map_or(&[][..], Vec::as_slice).iter().filter_map(playlist).collect())
    }

    /// A track's words: its timed lines where TIDAL has them, else its plain words; None where it has neither.
    pub fn lyrics(&self, id: &str) -> Result<Option<String>> {
        let v = match self.api(&format!("{PLAY}/tracks/{id}/lyrics")) {
            Err(Error::Status(404)) => return Ok(None),
            v => v?,
        };
        let text = |k: &str| v[k].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
        Ok(text("subtitles").or_else(|| text("lyrics")))
    }

    /// The tracks of TIDAL's catalogue with the recording code `isrc`: the very recording another service names.
    pub fn by_isrc(&self, isrc: &str) -> Result<Vec<Hit>> {
        let v = self.api(&format!("{PLAY}/tracks?isrc={}", crate::soundcloud::encode(isrc)))?;
        let items = v["items"].as_array().or(v.as_array()).map_or(&[][..], Vec::as_slice);
        Ok(items.iter().filter_map(hit).collect())
    }

    /// TIDAL's radio of a track: the songs it plays after it.
    pub fn radio(&self, id: &str) -> Result<Vec<Hit>> {
        let v = self.api(&format!("{PLAY}/tracks/{id}/radio?limit={PAGE}"))?;
        Ok(v["items"].as_array().map_or(&[][..], Vec::as_slice).iter().filter_map(hit).collect())
    }

    /// Asks each track's own row for a tempo its list row left out (a radio's rows often do), so the next song is
    /// picked by how it mixes; returns how many lacked one, how many came with one, and the first refusal.
    pub fn fill_tempos(&self, ids: &[String]) -> (usize, usize, Option<String>) {
        let lacks = |id: &String| tempo_of(id).is_none_or(|(b, _)| b <= 0.0);
        let (mut lacked, mut got, mut err) = (0, 0, None);
        for id in ids.iter().filter(|id| lacks(id)) {
            lacked += 1;
            match self.api(&format!("{PLAY}/tracks/{id}")) {
                Ok(v) => {
                    note_tempo(id, &v);
                    got += usize::from(!lacks(id));
                }
                Err(e) => {
                    err.get_or_insert_with(|| e.to_string());
                }
            }
        }
        (lacked, got, err)
    }

    /// What TIDAL says of a track beyond its row: its recording code, album, tempo, key, loudness, whether it is
    /// explicit, and who made it. The credits are left out where TIDAL has none to give.
    pub fn about(&self, id: &str) -> Result<About> {
        let mut a = about(&self.api(&format!("{PLAY}/tracks/{id}"))?);
        if let Ok(v) = self.api(&format!("{PLAY}/tracks/{id}/credits")) {
            a.credits = credits(&v);
        }
        Ok(a)
    }

    /// The account's own file for a track, kept on disk: the whole song as the subscription streams it.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Refused("Not a TIDAL track".into()));
        }
        for ext in ["flac", "m4a"] {
            let f = dir.join(format!("tidal{id}.{ext}"));
            // Dolby sound saved before stereo was asked for plays on no deck: it is fetched again.
            if f.is_file() && dolby(&f) {
                let _ = std::fs::remove_file(&f);
            }
            if f.is_file() {
                return Ok(f);
            }
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let (sound, ext) = self.stream(id)?;
        let to = dir.join(format!("tidal{id}.{ext}"));
        match sound {
            Sound::Whole(url) => crate::http::download(&url, &[], &to, None, 4, progress).map(|_| to),
            Sound::Parts(urls) => parts(&urls, &to, progress).map(|_| to),
        }
    }

    /// Where a track's own sound is and the kind of file it makes: lossless first, as one whole file or as the
    /// parts of one; Dolby Atmos or 360 sound, which no deck can play, is refused for the next lower quality.
    fn stream(&self, id: &str) -> Result<(Sound, &'static str)> {
        let mut last = Error::Refused("TIDAL would not stream this track to your account".into());
        for quality in ["LOSSLESS", "HIGH"] {
            let url = format!(
                "{PLAY}/tracks/{id}/playbackinfopostpaywall/v4?audioquality={quality}\
                 &playbackmode=STREAM&assetpresentation=FULL&prefetch=false&immersiveaudio=false"
            );
            match self.api(&url).and_then(|v| manifest(id, &v)) {
                Ok(found) => return Ok(found),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// A track's sound as a playback answer gives it: one file, or the parts of one in order (the first holds the
/// headers).
#[derive(Debug, PartialEq, Eq)]
enum Sound {
    Whole(String),
    Parts(Vec<String>),
}

/// How many parts of a track are fetched at once.
const AT_ONCE: usize = 6;

/// Gets the parts at `urls` and keeps them, in order, as the one file `to`: written beside it first, so a part
/// that fails leaves no short file behind.
fn parts(urls: &[String], to: &Path, progress: crate::Progress<'_>) -> Result<u64> {
    let part = to.with_extension("part");
    let got: Vec<Mutex<Option<Vec<u8>>>> = urls.iter().map(|_| Mutex::new(None)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::atomic::AtomicU64::new(0);
    let failed: Mutex<Option<Error>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..AT_ONCE.min(urls.len()) {
            s.spawn(|| {
                loop {
                    let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(url) = urls.get(n) else { break };
                    if failed.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
                        break;
                    }
                    match piece(url) {
                        Ok(b) => {
                            let had = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                            *got[n].lock().unwrap_or_else(PoisonError::into_inner) = Some(b);
                            if !progress(had, urls.len() as u64) {
                                *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(Error::Stopped);
                            }
                        }
                        Err(e) => *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(e),
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap_or_else(PoisonError::into_inner) {
        return Err(e);
    }
    let mut all = Vec::new();
    for g in got {
        all.extend(g.into_inner().unwrap_or_else(PoisonError::into_inner).ok_or(Error::Parse("a part missing"))?);
    }
    std::fs::write(&part, &all).map_err(net)?;
    std::fs::rename(&part, to).map_err(net)?;
    Ok(all.len() as u64)
}

/// One part's bytes, asked up to three times.
fn piece(url: &str) -> Result<Vec<u8>> {
    let mut last = Error::Parse("no part");
    for _ in 0..3 {
        let sent = agent().get(url).config().timeout_global(Some(TIMEOUT)).build().call();
        match sent {
            Ok(mut r) if r.status().is_success() => match r.body_mut().with_config().limit(64 << 20).read_to_vec() {
                Ok(b) => return Ok(b),
                Err(e) => last = net(e),
            },
            Ok(r) => last = Error::Status(r.status().as_u16()),
            Err(e) => last = net(e),
        }
    }
    Err(last)
}

/// The sound a playback answer names: a BTS manifest holds one address in base64'd JSON, a DASH one the parts of
/// one file. An answer about another track, or in Dolby Atmos or 360 sound, is refused so the next is tried.
fn manifest(id: &str, v: &Value) -> Result<(Sound, &'static str)> {
    if v["trackId"].as_u64().is_some_and(|t| t.to_string() != id) {
        return Err(Error::Refused("TIDAL answered another track".into()));
    }
    if let Some(mode) = v["audioMode"].as_str().filter(|m| *m != "STEREO") {
        return Err(Error::Refused(format!("TIDAL gave {mode} sound, not stereo")));
    }
    let b64 = v["manifest"].as_str().ok_or(Error::Parse("no manifest"))?;
    let bytes = crate::botguard::b64_decode(b64).ok_or(Error::Parse("a manifest that is not base64"))?;
    let text = String::from_utf8(bytes).map_err(|_| Error::Parse("a manifest that is not text"))?;
    match v["manifestMimeType"].as_str() {
        Some(BTS) => {}
        Some(DASH) => return dash(&text),
        _ => return Err(Error::Parse("a manifest of an unknown kind")),
    }
    let m: Value = serde_json::from_str(&text).map_err(|_| Error::Parse("a manifest that is not JSON"))?;
    let mime = m["mimeType"].as_str().unwrap_or_default();
    let codecs = m["codecs"].as_str().unwrap_or_default();
    let ext = kind(mime, codecs)?;
    let url = m["urls"][0].as_str().filter(|u| !u.is_empty()).ok_or(Error::Parse("no address in the manifest"))?;
    Ok((Sound::Whole(url.to_owned()), ext))
}

/// The file a sound of `mime` and `codecs` is kept as: FLAC as its own file, anything in MP4 (FLAC or ALAC in
/// MP4 too, which the decoder reads from the box) as m4a. Dolby's codecs are refused.
fn kind(mime: &str, codecs: &str) -> Result<&'static str> {
    let c = codecs.to_ascii_lowercase();
    if ["ec-3", "ac-3", "ac-4", "mha1", "mhm1"].iter().any(|d| c.contains(d)) {
        return Err(Error::Refused(format!("TIDAL gave {codecs}, a sound no deck can play")));
    }
    Ok(match mime {
        _ if mime.contains("flac") => "flac",
        _ if mime.contains("mp4") || mime.contains("m4a") || mime.contains("aac") => "m4a",
        _ => return Err(Error::Parse("a kind of sound that can not be kept")),
    })
}

/// The parts a DASH manifest lists: its headers' address, then each numbered part's, as many as its timeline
/// counts (`r` repeats a part's length).
fn dash(mpd: &str) -> Result<(Sound, &'static str)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!(" {name}=\"");
        let at = tag.find(&key)? + key.len();
        let end = tag[at..].find('"')? + at;
        Some(tag[at..end].replace("&amp;", "&"))
    };
    let codecs = attr(mpd, "codecs").unwrap_or_default();
    let mime = attr(mpd, "mimeType").unwrap_or_else(|| "audio/mp4".into());
    let ext = kind(&mime, &codecs)?;
    let ext = if ext == "flac" && mime.contains("mp4") { "m4a" } else { ext };
    let template = mpd.find("<SegmentTemplate").map(|i| &mpd[i..]).ok_or(Error::Parse("no parts in the manifest"))?;
    let head = &template[..template.find('>').unwrap_or(template.len())];
    let init = attr(head, "initialization").ok_or(Error::Parse("no headers in the manifest"))?;
    let media = attr(head, "media").ok_or(Error::Parse("no part address in the manifest"))?;
    let first: u64 = attr(head, "startNumber").and_then(|n| n.parse().ok()).unwrap_or(1);
    let mut count: u64 = 0;
    for s in template.split("<S ").skip(1) {
        let tag = format!(" {}", &s[..s.find('>').unwrap_or(s.len())]);
        count += 1 + attr(&tag, "r").and_then(|r| r.parse::<u64>().ok()).unwrap_or(0);
    }
    if count == 0 || count > 5000 {
        return Err(Error::Parse("a manifest with no count of parts"));
    }
    let mut urls = vec![init];
    urls.extend((first..first + count).map(|n| media.replace("$Number$", &n.to_string())));
    Ok((Sound::Parts(urls), ext))
}

/// Whether a saved file holds Dolby sound (AC-3 or E-AC-3 in MP4), which no deck plays.
pub fn dolby(path: &Path) -> bool {
    sound_in(path).is_some_and(|c| c.starts_with("ac-") || c.starts_with("ec-"))
}

/// What an MP4 file's first sound holds, read from its sample description: "flac", "alac", "aac", or Dolby's
/// "ac-3"/"ec-3"; none for a file that is not MP4. Told so, a lossless file in MP4 is named lossless.
pub fn sound_in(path: &Path) -> Option<&'static str> {
    use std::io::Read;
    let mut head = vec![0; 1 << 16];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let head = &head[..n];
    let at = head.windows(4).position(|w| w == b"stsd")?;
    let entry = head.get(at + 16..at + 20)?;
    Some(match entry {
        b"fLaC" => "flac",
        b"alac" => "alac",
        b"mp4a" => "aac",
        b"ac-3" => "ac-3",
        b"ec-3" => "ec-3",
        _ => return None,
    })
}

/// One row of a search answer: a track by its artist, its length and its cover.
/// A track row as a song of the account's history.
fn played(v: &Value, at: u64, how: Heard) -> Option<Played> {
    let h = hit(v)?;
    let isrc = v["isrc"].as_str().unwrap_or_default().to_owned();
    Some(Played { artist: h.artist, title: h.title, isrc, seconds: h.seconds, at, how })
}

/// The ids of the mixes a page holds, in order.
fn mix_ids(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            let mix =
                m.get("mixType").is_some() || m.get("type").and_then(Value::as_str).is_some_and(|t| t.contains("MIX"));
            if let (true, Some(id)) = (mix, m.get("id").and_then(Value::as_str))
                && !out.iter().any(|x| x == id)
            {
                out.push(id.to_owned());
            }
            m.values().for_each(|x| mix_ids(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| mix_ids(x, out)),
        _ => {}
    }
}

fn hit(v: &Value) -> Option<Hit> {
    let id = v["id"].as_u64()?.to_string();
    let title = v["title"].as_str().filter(|s| !s.is_empty())?.to_owned();
    // The search's rows name their artists in a list; "artist" alone is left empty on many.
    let names: Vec<&str> = v["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str())
        .filter(|n| !n.is_empty())
        .collect();
    let artist =
        if names.is_empty() { v["artist"]["name"].as_str().unwrap_or_default().to_owned() } else { names.join(", ") };
    let seconds = v["duration"].as_u64().unwrap_or(0) as u32;
    let art = v["album"]["cover"].as_str().map_or_else(String::new, art_url);
    note_tempo(&id, v);
    Some(Hit { id, title, artist, seconds, art, isrc: crate::code(v["isrc"].as_str()) })
}

/// The tempo and key TIDAL gave with each track row (its radio's, its search's), by the track's ID: known before
/// a song is fetched, so the next song can be chosen by how it mixes. Few thousand rows at most a session.
static TEMPOS: Mutex<Option<std::collections::HashMap<String, (f32, String)>>> = Mutex::new(None);

fn note_tempo(id: &str, v: &Value) {
    let bpm = v["bpm"].as_f64().filter(|b| (20.0..=400.0).contains(b)).unwrap_or(0.0) as f32;
    let k = key(v["key"].as_str().unwrap_or_default().trim(), v["keyScale"].as_str().unwrap_or_default().trim());
    if bpm == 0.0 && k.is_empty() {
        return;
    }
    let mut t = TEMPOS.lock().unwrap_or_else(PoisonError::into_inner);
    let t = t.get_or_insert_with(Default::default);
    if t.len() < 20_000 {
        t.insert(id.to_owned(), (bpm, k));
    }
}

/// The tempo (0 where not said) and key ("F#m", empty where not said) TIDAL gave with track `id`'s row.
pub fn tempo_of(id: &str) -> Option<(f32, String)> {
    TEMPOS.lock().unwrap_or_else(PoisonError::into_inner).as_ref()?.get(id).cloned()
}

/// The picture address a cover's UUID names.
fn art_url(uuid: &str) -> String {
    format!("https://resources.tidal.com/images/{}/1280x1280.jpg", uuid.replace('-', "/"))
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

fn playlist(p: &Value) -> Option<Hit> {
    let art = p["squareImage"].as_str().or(p["image"].as_str()).map_or_else(String::new, art_url);
    Some(Hit {
        id: format!("{LIST}{}", p["uuid"].as_str()?),
        title: p["title"].as_str().unwrap_or("Playlist").to_owned(),
        artist: format!("{} tracks", p["numberOfTracks"].as_u64().unwrap_or(0)),
        seconds: 0,
        art,
        isrc: None,
    })
}

/// What TIDAL says of a track beyond its row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub isrc: String,
    pub album: String,
    /// 0 where TIDAL does not say.
    pub bpm: f64,
    /// As a DJ writes it, "F#m"; empty where TIDAL does not say.
    pub key: String,
    pub explicit: bool,
    /// The track's ReplayGain in dB and its peak, 0 to 1; both 0 where TIDAL does not say.
    pub gain: f64,
    pub peak: f64,
    pub seconds: u32,
    /// Each role with who had it, as "Producer" and its names.
    pub credits: Vec<(String, String)>,
}

impl std::fmt::Display for About {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "isrc {}, album \"{}\", {} s", self.isrc, self.album, self.seconds)?;
        if self.bpm > 0.0 {
            write!(f, ", {} bpm", self.bpm)?;
        }
        if !self.key.is_empty() {
            write!(f, ", key {}", self.key)?;
        }
        if self.peak > 0.0 {
            write!(f, ", gain {:.2} dB, peak {:.3}", self.gain, self.peak)?;
        }
        if self.explicit {
            f.write_str(", explicit")?;
        }
        for (role, who) in &self.credits {
            write!(f, ", {role}: {who}")?;
        }
        Ok(())
    }
}

fn about(v: &Value) -> About {
    let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_owned();
    About {
        isrc: text("isrc"),
        album: v["album"]["title"].as_str().unwrap_or_default().to_owned(),
        bpm: v["bpm"].as_f64().filter(|b| (20.0..=400.0).contains(b)).unwrap_or(0.0),
        key: key(&text("key"), &text("keyScale")),
        explicit: v["explicit"].as_bool().unwrap_or(false),
        gain: v["replayGain"].as_f64().unwrap_or(0.0),
        peak: v["peak"].as_f64().unwrap_or(0.0),
        seconds: v["duration"].as_u64().unwrap_or(0) as u32,
        credits: Vec::new(),
    }
}

/// TIDAL's key, "FSharp" with "MINOR", as a DJ writes it: "F#m". Empty for none or one it does not know.
fn key(note: &str, scale: &str) -> String {
    let named = note.replace("Sharp", "#").replace("Flat", "b");
    let known = matches!(named.as_bytes().first(), Some(b'A'..=b'G')) && named.len() <= 2;
    if !known {
        return String::new();
    }
    if scale.eq_ignore_ascii_case("MINOR") { format!("{named}m") } else { named }
}

/// A credits answer as each role with its names.
fn credits(v: &Value) -> Vec<(String, String)> {
    let roles = v.as_array().or(v["items"].as_array()).map_or(&[][..], Vec::as_slice);
    roles
        .iter()
        .filter_map(|r| {
            let names: Vec<&str> = r["contributors"]
                .as_array()?
                .iter()
                .filter_map(|c| c["name"].as_str())
                .filter(|n| !n.is_empty())
                .collect();
            (!names.is_empty()).then(|| (r["type"].as_str().unwrap_or("Credit").to_owned(), names.join(", ")))
        })
        .collect()
}

/// What a refusal's body says: TIDAL's error and its description.
fn said(body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let e = v["error"].as_str().or(v["userMessage"].as_str()).unwrap_or("no reason given");
    match v["error_description"].as_str().filter(|d| !d.is_empty()) {
        Some(d) => format!("{e}, {d}"),
        None => e.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_subscription_is_told_by_its_best_sound() {
        let t = |q: &str| tier_of(&json!({"highestSoundQuality": q}));
        assert_eq!((t("HI_RES_LOSSLESS"), t("LOSSLESS"), t("HIGH")), (Tier::Lossless, Tier::Lossless, Tier::High));
        assert_eq!((t("LOW"), tier_of(&json!({}))), (Tier::Matched, Tier::Matched));
    }

    #[test]
    fn reads_answers() {
        assert_eq!(decode("a%20b+c"), "a b c");
        assert_eq!(decode("%A\u{e9}"), "?\u{fffd}");
        assert_eq!(
            said(r#"{"error":"expired_token","error_description":"Device code expired"}"#),
            "expired_token, Device code expired"
        );
        assert_eq!(said("<html>"), "no reason given");
        let p = playlist(&json!({"uuid": "u-1", "title": "Mine", "numberOfTracks": 3})).unwrap();
        assert_eq!((p.id.as_str(), p.title.as_str(), p.artist.as_str()), ("playlist:u-1", "Mine", "3 tracks"));
    }

    #[test]
    fn a_bts_manifest_names_one_whole_file() {
        let m = crate::botguard::b64_url(br#"{"mimeType":"audio/flac","urls":["https://sp.tidal.com/a.flac"]}"#);
        let v = json!({"trackId": 42, "manifestMimeType": BTS, "manifest": m});
        assert_eq!(manifest("42", &v).unwrap(), (Sound::Whole("https://sp.tidal.com/a.flac".to_owned()), "flac"));
        // An answer about another track is refused.
        let v = json!({"trackId": 7, "manifestMimeType": BTS, "manifest": m});
        assert!(manifest("42", &v).is_err());
        // AAC in an MP4 keeps as an M4A, and so does FLAC in an MP4.
        for codecs in ["mp4a.40.2", "flac"] {
            let m = crate::botguard::b64_url(
                format!(r#"{{"mimeType":"audio/mp4","codecs":"{codecs}","urls":["https://sp.tidal.com/a.m4a"]}}"#)
                    .as_bytes(),
            );
            let v = json!({"trackId": 42, "manifestMimeType": BTS, "manifest": m});
            assert_eq!(manifest("42", &v).unwrap().1, "m4a");
        }
    }

    #[test]
    fn dolby_atmos_is_refused_so_the_stereo_sound_is_asked() {
        let m = crate::botguard::b64_url(
            br#"{"mimeType":"audio/mp4","codecs":"ec-3","urls":["https://sp.tidal.com/a.m4a"]}"#,
        );
        let v = json!({"trackId": 42, "manifestMimeType": BTS, "manifest": m, "audioMode": "STEREO"});
        assert!(manifest("42", &v).is_err(), "E-AC-3 in an MP4 is no sound a deck plays");
        let m = crate::botguard::b64_url(br#"{"mimeType":"audio/flac","urls":["https://sp.tidal.com/a.flac"]}"#);
        let v = json!({"trackId": 42, "manifestMimeType": BTS, "manifest": m, "audioMode": "DOLBY_ATMOS"});
        assert!(manifest("42", &v).is_err());
    }

    #[test]
    fn a_dash_manifest_names_every_part_in_order() {
        let mpd = r#"<?xml version='1.0' encoding='UTF-8'?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011"><Period id="0"><AdaptationSet id="0" contentType="audio" mimeType="audio/mp4" segmentAlignment="true"><Representation id="FLAC,44100,16" codecs="flac" bandwidth="1000000" audioSamplingRate="44100"><SegmentTemplate timescale="44100" initialization="https://sp.tidal.com/t/0.mp4?a=1&amp;b=2" media="https://sp.tidal.com/t/$Number$.mp4?a=1&amp;b=2" startNumber="1"><SegmentTimeline><S d="176128" r="2"/><S d="90000"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#;
        let v = json!({"trackId": 42, "manifestMimeType": DASH, "manifest": crate::botguard::b64_url(mpd.as_bytes())});
        let (sound, ext) = manifest("42", &v).unwrap();
        assert_eq!(ext, "m4a", "FLAC in MP4 parts is kept as an MP4");
        let Sound::Parts(urls) = sound else { panic!("parts") };
        assert_eq!(urls.len(), 5, "the headers and four parts");
        assert_eq!(urls[0], "https://sp.tidal.com/t/0.mp4?a=1&b=2");
        assert_eq!(urls[4], "https://sp.tidal.com/t/4.mp4?a=1&b=2");
    }

    #[test]
    fn the_sound_inside_an_mp4_is_read_from_its_sample_description() {
        let dir = std::env::temp_dir().join(format!("tidal-stsd-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut f = b"\0\0\0\x18ftypiso8\0\0\0\0iso8isom".to_vec();
        f.extend_from_slice(b"\0\0\0\x56stsd\0\0\0\0\0\0\0\x01\0\0\0\x46fLaC");
        let file = dir.join("a.m4a");
        std::fs::write(&file, &f).unwrap();
        assert_eq!(sound_in(&file), Some("flac"));
        let end = f.len() - 4;
        f[end..].copy_from_slice(b"ec-3");
        std::fs::write(&file, &f).unwrap();
        assert!(dolby(&file), "Dolby sound is told, so a saved one is fetched again");
        std::fs::write(&file, b"fLaC\0\0\0\x22").unwrap();
        assert_eq!(sound_in(&file), None, "a plain FLAC file is no MP4");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn search_rows_keep_id_name_artist_length_and_cover() {
        let v = json!({"id": 5, "title": "T", "duration": 185,
            "artist": {"name": ""}, "artists": [{"name": "A"}], "album": {"cover": "79f3c463-b05f-4d6a-9072-df1e0b09dbd4"}});
        let h = hit(&v).unwrap();
        assert_eq!((h.id.as_str(), h.title.as_str(), h.artist.as_str(), h.seconds), ("5", "T", "A", 185));
        assert_eq!(h.art, "https://resources.tidal.com/images/79f3c463/b05f/4d6a/9072/df1e0b09dbd4/1280x1280.jpg");
        // A row without a title is no row.
        assert!(hit(&json!({"id": 5, "duration": 1})).is_none());
    }

    #[test]
    fn a_track_says_its_code_tempo_key_loudness_and_makers() {
        let v = json!({"isrc": "USUM71703861", "album": {"title": "Rec"}, "bpm": 124, "key": "FSharp",
            "keyScale": "MINOR", "explicit": true, "replayGain": -9.5, "peak": 0.99, "duration": 200});
        let a = about(&v);
        assert_eq!((a.isrc.as_str(), a.album.as_str(), a.bpm, a.key.as_str()), ("USUM71703861", "Rec", 124.0, "F#m"));
        let row =
            json!({"id": 991_001, "title": "T", "artist": {"name": "A"}, "bpm": 128, "key": "A", "keyScale": "MINOR"});
        assert!(hit(&row).is_some());
        assert_eq!(tempo_of("991001"), Some((128.0, "Am".to_owned())), "a row's tempo and key are kept by its ID");
        assert!(a.explicit && a.gain == -9.5 && a.peak == 0.99 && a.seconds == 200);
        assert_eq!(key("BFlat", "MAJOR"), "Bb");
        assert_eq!(key("UNKNOWN", ""), "");
        let c = credits(&json!([{"type": "Producer", "contributors": [{"name": "P"}, {"name": "Q"}]},
            {"type": "Mixer", "contributors": []}]));
        assert_eq!(c, [("Producer".to_owned(), "P, Q".to_owned())]);
    }

    #[test]
    fn the_kept_account_round_trips() {
        let a = Account::default();
        assert!(!a.signed_in());
        a.restore("refresh\nUS\n42");
        assert!(a.signed_in());
        assert_eq!(a.kept(), "refresh\nUS\n42");
        let p = a.lock();
        assert_eq!((p.3.as_str(), p.4.as_str()), ("US", "42"));
        drop(p);
        // What was kept before the country and ID were, is still its refresh token.
        a.restore("plain");
        let p = a.lock();
        assert_eq!((p.0.as_str(), p.3.as_str(), p.4.as_str()), ("plain", "", ""));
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
