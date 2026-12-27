//! Spotify as its web player sees it without an account: an anonymous token, signed with the one-time code the
//! player makes from a secret in its own script, then the player's own search and canvas queries.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::http::{agent, read};
use crate::{Error, Hit, Result};

const OPEN: &str = "https://open.spotify.com";
const PATHFINDER: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
const AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const TIMEOUT: Duration = Duration::from_secs(10);
/// After a token could not be had, nothing is asked again for this long: never a loop against a refusal.
const PAUSE: Duration = Duration::from_secs(3600);
/// A token is given up this long before it runs out, so no request goes out with one about to die.
const MARGIN: Duration = Duration::from_secs(60);

/// The secrets the web player signed with when this was written, newest first, as its script carries them.
const SECRETS: [(u32, &str); 3] = [
    (61, r#",7/*F("rLJ2oxaKL^f+E1xvP@N"#),
    (60, r#"OmE{ZA.J^":0FG\Uz?[@WW"#),
    (59, r#"{iOFn;4}<1PFYKPV?5{%u14]M>/V0hDH"#),
];
/// The persisted queries of the web player, by name, as last read from its script.
const SEARCH: (&str, &str) = ("searchSuggestions", "384b40abf8539c17d0627bc004f87b92b98bead65ff7173f68895633c66b1c06");
const CANVAS: (&str, &str) = ("canvas", "575138ab27cd5c1b3e54da54d0a7cc8d85485402de26340c2145f0f6bb5e7a9f");

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..20].copy_from_slice(&Sha1::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |x: u8| block.iter().map(|b| b ^ x).collect::<Vec<u8>>();
    let inner = Sha1::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha1::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

/// The six-digit code of RFC 6238 (SHA-1, 30 s steps) for `key` at `unix` seconds.
pub fn totp(key: &[u8], unix: u64) -> String {
    let mac = hmac_sha1(key, &(unix / 30).to_be_bytes());
    let at = usize::from(mac[19] & 15);
    let n = u32::from_be_bytes([mac[at], mac[at + 1], mac[at + 2], mac[at + 3]]) & 0x7fff_ffff;
    format!("{:06}", n % 1_000_000)
}

/// The key a secret of the script stands for: each character's code turned by its place, the numbers written
/// out one after another, and that text's bytes.
pub fn key(secret: &str) -> Vec<u8> {
    secret.chars().enumerate().map(|(i, c)| (u32::from(c) ^ (i as u32 % 33 + 9)).to_string()).collect::<String>().into()
}

/// The secrets a script of the web player carries, newest first: each a `{secret:'...',version:N}` literal.
pub fn secrets_in(script: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for part in script.split("{secret:").skip(1) {
        let mut chars = part.chars();
        let Some(quote) = chars.next().filter(|q| *q == '"' || *q == '\'') else { continue };
        let mut text = String::new();
        let mut closed = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => text.extend(chars.next()),
                c if c == quote => {
                    closed = true;
                    break;
                }
                c => text.push(c),
            }
        }
        let rest: String = chars.collect();
        let version = rest.strip_prefix(",version:").map(|r| r.chars().take_while(char::is_ascii_digit).collect());
        if let (true, Some(Ok(v))) = (closed, version.map(|v: String| v.parse::<u32>())) {
            out.push((v, text));
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.0));
    out.dedup_by_key(|s| s.0);
    out
}

/// The hash of the persisted query `name` in a script, written there as `"name","query","<hash>"`.
fn hash_in(script: &str, name: &str) -> Option<String> {
    let rest = script.split(&format!("\"{name}\",\"query\",\"")).nth(1)?;
    let hash: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
    (hash.len() == 64).then_some(hash)
}

#[derive(Clone, Debug, PartialEq)]
struct Token {
    access: String,
    client: Option<String>,
    until: Instant,
}

/// What is known between calls: the token while it lasts, when the last attempt failed, and what the web
/// player's script said when it was read.
#[derive(Default)]
struct Keeper {
    token: Option<Token>,
    failed: Option<Instant>,
    script: Option<String>,
}

impl Keeper {
    fn fresh(&self, now: Instant) -> Option<Token> {
        self.token.clone().filter(|t| now + MARGIN < t.until)
    }

    /// Why no attempt is made now: a failure less than [`PAUSE`] ago.
    fn put_off(&self, now: Instant) -> Option<Duration> {
        let since = now.saturating_duration_since(self.failed?);
        (since < PAUSE).then(|| PAUSE - since)
    }
}

fn keeper() -> &'static Mutex<Keeper> {
    static KEEPER: OnceLock<Mutex<Keeper>> = OnceLock::new();
    KEEPER.get_or_init(Mutex::default)
}

fn get(url: &str) -> Result<(u16, String)> {
    read(agent().get(url).header("User-Agent", AGENT).config().timeout_global(Some(TIMEOUT)).build().call())
}

/// Spotify's clock in seconds, its own when it says it, as the code must match its time.
fn server_time() -> u64 {
    let own = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let said = get(&format!("{OPEN}/api/server-time"))
        .ok()
        .and_then(|(_, b)| serde_json::from_str::<Value>(&b).ok()?["serverTime"].as_u64());
    said.unwrap_or(own)
}

/// The web player's script: its page names a few files, the main one carries the secrets and the queries.
fn script() -> Result<String> {
    let (status, page) = get(&format!("{OPEN}/"))?;
    if status != 200 {
        return Err(Error::Status(status));
    }
    let mut all = String::new();
    for part in page.split("src=\"").skip(1) {
        let url = part.split('"').next().unwrap_or_default();
        if url.starts_with("https://open.spotifycdn.com/")
            && url.ends_with(".js")
            && let Ok((200, text)) = get(url)
        {
            all.push_str(&text);
        }
    }
    if all.is_empty() { Err(Error::Parse("no script on the web player's page")) } else { Ok(all) }
}

/// The token a code made with `key` brings: None when Spotify refused it, an error when it could not be asked.
fn signed(key: &[u8], version: u32, now: u64) -> Result<Option<(String, Value)>> {
    let code = totp(key, now);
    let url =
        format!("{OPEN}/api/token?reason=init&productType=web-player&totp={code}&totpServer={code}&totpVer={version}");
    let (status, body) = get(&url)?;
    let reply: Value = serde_json::from_str(&body).unwrap_or_default();
    Ok((status == 200 && reply["accessToken"].is_string()).then(|| (format!("secret version {version}"), reply)))
}

/// The older ways the web player once got its token, kept last in case the signed one goes away.
fn unsigned() -> Result<Option<(String, Value)>> {
    let mut last = Err(Error::Refused("no way left".into()));
    for path in [
        "/get_access_token?reason=transport&productType=web_player",
        "/get_access_token?reason=init&productType=web-player",
    ] {
        match get(&format!("{OPEN}{path}")) {
            Ok((200, body)) => {
                let reply: Value = serde_json::from_str(&body).unwrap_or_default();
                if reply["accessToken"].is_string() {
                    return Ok(Some((format!("unsigned {path}"), reply)));
                }
                last = Ok(None);
            }
            Ok((s, _)) => {
                crate::note(&format!("spotify: anonymous token refused at {path} with HTTP {s}"));
                last = Ok(None);
            }
            Err(e) => last = Err(e),
        }
    }
    last
}

/// The client token the web player sends beside its access token; None when it was not given, which the
/// queries mostly forgive.
fn client_token(client_id: &str) -> Option<String> {
    let device: String = format!("{:032x}", SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_nanos());
    let body = json!({ "client_data": { "client_version": "1.2.70.61.g856ccd63", "client_id": client_id,
        "js_sdk_data": { "device_brand": "unknown", "device_model": "unknown", "os": "windows",
        "os_version": "NT 10.0", "device_id": device, "device_type": "computer" } } });
    let req = agent()
        .post("https://clienttoken.spotify.com/v1/clienttoken")
        .header("User-Agent", AGENT)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .config()
        .timeout_global(Some(TIMEOUT))
        .build();
    match read(req.send(body.to_string())) {
        Ok((200, text)) => {
            let reply: Value = serde_json::from_str(&text).ok()?;
            reply["granted_token"]["token"].as_str().map(str::to_owned)
        }
        Ok((s, _)) => {
            crate::note(&format!("spotify: client token refused with HTTP {s}, going on without it"));
            None
        }
        Err(e) => {
            crate::note(&format!("spotify: client token not had, going on without it: {e}"));
            None
        }
    }
}

/// Tries every way in turn: the built-in secrets newest first, then those of the player's script as read now
/// when the first was refused, then the unsigned ways. Says how it went in one line.
fn obtain(keep: &mut Keeper) -> Result<Token> {
    let at = Instant::now();
    let now = server_time();
    let (newest, secret) = SECRETS[0];
    let mut tried = vec![newest];
    let mut got = signed(&key(secret), newest, now)?;
    if got.is_none() {
        crate::note(&format!("spotify: anonymous token refused with secret version {newest}, reading the web player"));
        let mut left: Vec<(u32, String)> = Vec::new();
        match script() {
            Ok(text) => {
                left = secrets_in(&text);
                keep.script = Some(text);
            }
            Err(e) => crate::note(&format!("spotify: the web player's script was not read: {e}")),
        }
        left.extend(SECRETS.iter().map(|(v, s)| (*v, (*s).to_owned())));
        for (version, secret) in left {
            if got.is_some() || tried.contains(&version) {
                continue;
            }
            tried.push(version);
            got = signed(&key(&secret), version, now)?;
        }
    }
    if got.is_none() {
        got = unsigned()?;
    }
    let Some((how, reply)) = got else {
        return Err(Error::Refused(format!("every secret refused (versions {tried:?}) and the unsigned ways too")));
    };
    let access = reply["accessToken"].as_str().unwrap_or_default().to_owned();
    let ms_left = reply["accessTokenExpirationTimestampMs"].as_u64().unwrap_or(0).saturating_sub(now * 1000);
    let client = client_token(reply["clientId"].as_str().unwrap_or_default());
    let until = Instant::now() + Duration::from_millis(ms_left.min(3600 * 1000));
    crate::note(&format!(
        "spotify: anonymous token got in {} ms ({how}), good for {} min{}",
        at.elapsed().as_millis(),
        ms_left / 60_000,
        if client.is_some() { ", with a client token" } else { "" }
    ));
    Ok(Token { access, client, until })
}

/// The anonymous token, kept until it runs out; after a failure none is asked for an hour.
fn token() -> Result<Token> {
    let mut keep = keeper().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    if let Some(t) = keep.fresh(now) {
        return Ok(t);
    }
    if let Some(left) = keep.put_off(now) {
        return Err(Error::Refused(format!(
            "anonymous token put off {} min more after a failure",
            left.as_secs() / 60
        )));
    }
    match obtain(&mut keep) {
        Ok(t) => {
            keep.token = Some(t.clone());
            keep.failed = None;
            Ok(t)
        }
        Err(e) => {
            crate::note(&format!("spotify: anonymous token refused: {e}; not asked again for an hour"));
            keep.token = None;
            keep.failed = Some(now);
            Err(e)
        }
    }
}

/// One persisted query of the web player. A hash the service no longer knows is looked up once in the script.
fn query(op: (&str, &str), variables: &Value) -> Result<Value> {
    let t = token()?;
    let known = keeper().lock().ok().and_then(|k| k.script.as_deref().and_then(|s| hash_in(s, op.0)));
    let mut hash = known.unwrap_or_else(|| op.1.to_owned());
    for round in 0..2 {
        let body = json!({ "variables": variables, "operationName": op.0,
            "extensions": { "persistedQuery": { "version": 1, "sha256Hash": hash } } });
        let mut req = agent()
            .post(PATHFINDER)
            .header("User-Agent", AGENT)
            .header("Authorization", &format!("Bearer {}", t.access))
            .header("Content-Type", "application/json;charset=UTF-8")
            .header("app-platform", "WebPlayer");
        if let Some(c) = &t.client {
            req = req.header("client-token", c);
        }
        let (status, text) = read(req.config().timeout_global(Some(TIMEOUT)).build().send(body.to_string()))?;
        let reply: Value = serde_json::from_str(&text).unwrap_or_default();
        let stale = text.contains("PersistedQueryNotFound");
        if status == 401 {
            keeper().lock().unwrap_or_else(std::sync::PoisonError::into_inner).token = None;
            return Err(Error::Refused("the anonymous token was turned down".into()));
        }
        if stale && round == 0 {
            crate::note(&format!("spotify: query {} unknown by its hash, reading the web player for it", op.0));
            let text = script()?;
            hash = hash_in(&text, op.0).ok_or(Error::Parse("the query is not in the web player's script"))?;
            keeper().lock().unwrap_or_else(std::sync::PoisonError::into_inner).script = Some(text);
            continue;
        }
        if status != 200 {
            return Err(Error::Status(status));
        }
        return Ok(reply);
    }
    Err(Error::Parse("the query is unknown even by the script's hash"))
}

/// The tracks among a search reply.
fn tracks(reply: &Value) -> Vec<Hit> {
    let items = reply["data"]["searchV2"]["topResultsV2"]["itemsV2"].as_array().cloned().unwrap_or_default();
    items
        .iter()
        .map(|i| &i["item"]["data"])
        .filter(|d| d["__typename"] == "Track")
        .map(|d| Hit {
            id: d["id"].as_str().unwrap_or_default().to_owned(),
            title: d["name"].as_str().unwrap_or_default().to_owned(),
            artist: d["artists"]["items"][0]["profile"]["name"].as_str().unwrap_or_default().to_owned(),
            seconds: (d["duration"]["totalMilliseconds"].as_u64().unwrap_or(0) / 1000) as u32,
            art: d["albumOfTrack"]["coverArt"]["sources"][0]["url"].as_str().unwrap_or_default().to_owned(),
            isrc: None,
        })
        .filter(|h| !h.id.is_empty())
        .collect()
}

/// Spotify's tracks for `words`, as the web player suggests them while one types, without an account.
pub fn search(words: &str) -> Result<Vec<Hit>> {
    let v = json!({ "query": words, "limit": 10, "numberOfTopResults": 10, "offset": 0, "includeAuthors": false,
        "includeEpisodeContentRatingsV2": false, "includeArtistHasConcertsField": false, "includeAudiobook": false,
        "includePreReleases": false });
    query(SEARCH, &v).map(|r| tracks(&r))
}

/// The video of the track's canvas, None when it has none (a still canvas is a picture and counts as none).
pub fn canvas(track: &str) -> Result<Option<String>> {
    let reply = query(CANVAS, &json!({ "trackUri": format!("spotify:track:{track}") }))?;
    if reply["errors"].is_array() && reply["data"]["trackUnion"].is_null() {
        return Err(Error::Parse("the canvas query came back with errors"));
    }
    let url = reply["data"]["trackUnion"]["canvas"]["url"].as_str().filter(|u| u.ends_with(".mp4"));
    Ok(url.map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A piece of the web player's main script as served in December 2026.
    const BUNDLE: &str = r##"var eU=r(84765),eM=r(185).hp;let eB=[{secret:',7/*F("rLJ2oxaKL^f+E1xvP@N',version:61},{secret:'OmE{ZA.J^":0FG\\Uz?[@WW',version:60},{secret:"{iOFn;4}<1PFYKPV?5{%u14]M>/V0hDH",version:59}].map(e=>{var t;let r,i;
        let n=new i.l("canvas","query","575138ab27cd5c1b3e54da54d0a7cc8d85485402de26340c2145f0f6bb5e7a9f",null)"##;

    #[test]
    fn the_codes_are_those_of_rfc_6238() {
        let key = b"12345678901234567890";
        let cases = [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ];
        for (t, code) in cases {
            assert_eq!(totp(key, t), code, "at {t}");
        }
    }

    #[test]
    fn hmac_matches_rfc_2202() {
        let mac = hmac_sha1(&[0x0b; 20], b"Hi There");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "b617318655057264e28bc0b6fb378c8ef146be00");
        let long = hmac_sha1(&[0xaa; 80], b"Test Using Larger Than Block-Size Key - Hash Key First");
        let hex: String = long.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "aa4ae5e15272d00e95705637ce8a3b55ed402112");
    }

    #[test]
    fn the_secrets_are_read_from_the_script_newest_first_and_turned_into_keys() {
        let found = secrets_in(BUNDLE);
        assert_eq!(found.iter().map(|s| s.0).collect::<Vec<_>>(), [61, 60, 59]);
        assert_eq!(found[1].1, r#"OmE{ZA.J^":0FG\Uz?[@WW"#, "the escaped backslash is one");
        assert_eq!(found, SECRETS.iter().map(|(v, s)| (*v, (*s).to_owned())).collect::<Vec<_>>());
        assert_eq!(key(&found[0].1), b"376136387538459893883312310911992847112448894410210511297108");
        assert_eq!(key(&found[1].1), b"7010378119877933907948413683817577993764927473");
        assert_eq!(totp(&key(&found[0].1), 1_797_769_100), "257032", "the code Spotify took on the day");
        assert_eq!(hash_in(BUNDLE, "canvas").as_deref(), Some(CANVAS.1));
        assert_eq!(hash_in(BUNDLE, "searchSuggestions"), None);
        assert!(secrets_in("{secret:'cut short").is_empty());
    }

    #[test]
    fn a_token_is_kept_until_just_before_it_runs_out() {
        let now = Instant::now();
        let token = Token { access: "a".into(), client: None, until: now + Duration::from_secs(1800) };
        let keep = Keeper { token: Some(token.clone()), ..Keeper::default() };
        assert_eq!(keep.fresh(now), Some(token));
        assert_eq!(keep.fresh(now + Duration::from_secs(1700)).map(|t| t.access), Some("a".into()));
        assert_eq!(keep.fresh(now + Duration::from_secs(1750)), None, "within the margin it counts as gone");
        assert_eq!(Keeper::default().fresh(now), None);
    }

    #[test]
    fn after_a_failure_nothing_is_tried_for_an_hour() {
        let now = Instant::now();
        let keep = Keeper { failed: Some(now), ..Keeper::default() };
        assert_eq!(keep.put_off(now), Some(PAUSE));
        assert_eq!(keep.put_off(now + Duration::from_secs(3599)), Some(Duration::from_secs(1)));
        assert_eq!(keep.put_off(now + PAUSE), None, "one more attempt once the hour is over");
        assert_eq!(Keeper::default().put_off(now), None);
    }

    #[test]
    fn suggestions_become_hits() {
        let reply = json!({ "data": { "searchV2": { "topResultsV2": { "itemsV2": [
            { "item": { "data": { "__typename": "SearchAutoCompleteEntity", "text": "lia sun" } } },
            { "item": { "data": { "__typename": "Track", "id": "t1", "name": "Sun",
                "artists": { "items": [{ "profile": { "name": "Lia" } }] },
                "duration": { "totalMilliseconds": 201_500 } } } }
        ] } } } });
        let hits = tracks(&reply);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].id.as_str(), hits[0].artist.as_str(), hits[0].seconds), ("t1", "Lia", 201));
    }
}
