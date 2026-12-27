//! Mixcloud: DJ mixes and shows, no account needed. Search, makers and tags come from the public API; a mix's
//! stream and its tracklist from the site's own query, whose addresses come scrambled with a key every page has.
//! A sign-in, kept as the site's session cookie, only adds the account's favourites and follows.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use crate::http::{agent, net, read};
use crate::soundcloud::encode;
use crate::{Error, Hit, Result};

const API: &str = "https://api.mixcloud.com";
const QUERY: &str = "https://app.mixcloud.com/graphql";
const ASKED: &str =
    "query($user:String!,$slug:String!){cloudcastLookup(lookup:{username:$user,slug:$slug}){streamInfo{url hlsUrl}}}";
/// A mix's tracklist as the uploader gave it, and its notes for when there is none.
const LISTED: &str = "query($user:String!,$slug:String!){cloudcastLookup(lookup:{username:$user,slug:$slug}){name description sections{__typename ... on TrackSection{artistName songName startSeconds}}}}";
/// Whose session the cookie is.
const WHO: &str = "{viewer{me{username displayName}}}";
/// The site's sign-in page, its host and the session cookie it leaves.
pub const SIGN_IN: (&str, &str, &str) = ("https://www.mixcloud.com/login/", "mixcloud.com", "c");
/// A list a hit opens, as the hub opens a playlist: one maker's uploads, or a tag's most played.
pub const MAKER: &str = "playlist:mixcloud-user:";
pub const TAG: &str = "playlist:mixcloud-tag:";
/// The signed-in account's own lists.
pub const FAVOURITES: &str = "favorites";
pub const FOLLOWS: &str = "following";
const AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
/// What the addresses are scrambled with, repeated along them.
const KEY: &[u8] = b"IFYOUWANTTHEARTISTSTOGETPAIDDONOTDOWNLOADFROMMIXCLOUD";
const TIMEOUT: Duration = Duration::from_secs(20);
const PAGE: usize = 20;

#[derive(Debug, Default)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub more: Option<String>,
}

/// One song of a mix: who and what, and where in the mix it starts when the uploader said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub artist: String,
    pub title: String,
    pub start: Option<u32>,
}

/// A mix's tracklist and where it came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tracklist {
    pub name: String,
    pub tracks: Vec<Track>,
    /// Read from the notes rather than the uploader's own list: the two names may be either way round.
    pub from_notes: bool,
}

#[derive(Debug, Default)]
pub struct Mixcloud {
    /// The session cookie and the account's username, once signed in.
    pass: Mutex<(String, String)>,
}

impl Mixcloud {
    fn pass(&self) -> (String, String) {
        self.pass.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn signed_in(&self) -> bool {
        !self.pass().0.is_empty()
    }

    pub fn sign_out(&self) {
        *self.pass.lock().unwrap_or_else(PoisonError::into_inner) = Default::default();
    }

    /// Takes the session from the sign-in page's cookies, kept or fresh; the username kept beside them.
    pub fn restore(&self, cookies: &str) {
        let take = |name: &str| {
            cookies.split(';').find_map(|p| p.trim().strip_prefix(name)?.strip_prefix('=')).map(str::to_owned)
        };
        let session = take(SIGN_IN.2).unwrap_or_default();
        let user = take("mixcloud_user").unwrap_or_default();
        *self.pass.lock().unwrap_or_else(PoisonError::into_inner) =
            if session.is_empty() { Default::default() } else { (session, user) };
    }

    /// Signs in with the page's cookies: the account's username, to be kept with them as `mixcloud_user`.
    pub fn sign_in(&self, cookies: &str) -> Result<String> {
        self.restore(cookies);
        let (session, _) = self.pass();
        if session.is_empty() {
            return Err(Error::Refused("the sign-in page left no session cookie".into()));
        }
        let v =
            ask(json!({ "query": WHO }), Some(&format!("{}={session}", SIGN_IN.2))).inspect_err(|_| self.sign_out())?;
        let me = &v["data"]["viewer"]["me"];
        let Some(user) = me["username"].as_str().filter(|u| !u.is_empty()) else {
            self.sign_out();
            return Err(Error::Refused("Mixcloud did not take the session".into()));
        };
        self.pass.lock().unwrap_or_else(PoisonError::into_inner).1 = user.to_owned();
        Ok(user.to_owned())
    }

    /// The account's username, kept with the cookies so a restart needs no question.
    pub fn username(&self) -> String {
        self.pass().1
    }

    /// Mixes by name, led on the first page by the makers and tags of that name, which open as lists. `@maker`
    /// and `#tag` open those at once. `more` is how many hits were already given.
    pub fn search(&self, query: &str, more: Option<&str>) -> Result<Page> {
        let q = query.trim();
        if let Some(user) = q.strip_prefix('@').filter(|u| !u.is_empty()) {
            return self.list(&format!("{MAKER}{user}"), more);
        }
        if let Some(tag) = q.strip_prefix('#').filter(|t| !t.is_empty()) {
            return self.list(&format!("{TAG}{}", slug(tag)), more);
        }
        let from: usize = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let v = get(&format!("{API}/search/?q={}&type=cloudcast&limit={PAGE}&offset={from}", encode(q)))?;
        let mut hits: Vec<Hit> = Vec::new();
        if from == 0 {
            // A missed side search costs only its rows.
            for kind in ["user", "tag"] {
                if let Ok(v) = get(&format!("{API}/search/?q={}&type={kind}&limit=3", encode(q))) {
                    hits.extend(v["data"].as_array().into_iter().flatten().filter_map(opener));
                }
            }
        }
        hits.extend(v["data"].as_array().into_iter().flatten().filter_map(hit));
        let more = v["paging"]["next"].is_string().then(|| (from + PAGE).to_string());
        Ok(Page { hits, more })
    }

    /// A list a hit opened, or the account's own: a maker's uploads, a tag's most played, the account's
    /// favourites or the makers it follows. `more` is how many were already given.
    pub fn list(&self, list: &str, more: Option<&str>) -> Result<Page> {
        let from: usize = more.and_then(|m| m.parse().ok()).unwrap_or(0);
        let named =
            |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'%'));
        let me = self.username();
        let path = if let Some(user) = list.strip_prefix(MAKER).filter(|u| named(u)) {
            format!("{user}/cloudcasts")
        } else if let Some(tag) = list.strip_prefix(TAG).filter(|t| named(t)) {
            format!("discover/{tag}/popular")
        } else if (list == FAVOURITES || list == FOLLOWS) && named(&me) {
            format!("{me}/{list}")
        } else {
            return Err(Error::Refused("Not a Mixcloud list".into()));
        };
        let v = get(&format!("{API}/{path}/?limit={PAGE}&offset={from}"))?;
        let all = v["data"].as_array().into_iter().flatten();
        let hits = if list == FOLLOWS { all.filter_map(opener).collect() } else { all.filter_map(hit).collect() };
        let more = v["paging"]["next"].is_string().then(|| (from + PAGE).to_string());
        Ok(Page { hits, more })
    }

    /// The songs in a mix: the uploader's own tracklist, or failing one what its notes list.
    pub fn tracklist(&self, id: &str) -> Result<Tracklist> {
        let Some((maker, mix)) = split(id) else { return Err(Error::Refused("Not a Mixcloud mix".into())) };
        let v = ask(json!({ "query": LISTED, "variables": { "user": maker, "slug": mix } }), None)?;
        Ok(listed(&v["data"]["cloudcastLookup"]))
    }

    /// `id` is the mix's address: `maker/mix`, as the site has it.
    pub fn fetch(&self, id: &str, dir: &Path, progress: crate::Progress<'_>) -> Result<PathBuf> {
        let Some((maker, mix)) = split(id) else {
            return Err(Error::Refused("Not a Mixcloud mix".into()));
        };
        let (maker, mix) = (maker.as_str(), mix.as_str());
        let stem = file_stem(id);
        let to = dir.join(format!("{stem}.m4a"));
        if to.is_file() {
            return Ok(to);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        if let Some(Ok(file)) = crate::ahead::download_kept(dir, &stem, &[], progress) {
            return Ok(file);
        }
        let url = stream_of(maker, mix)?;
        crate::http::download(&url, &[], &to, None, 4, progress).map(|_| to)
    }

    /// Gets the mix's link and its front ahead of a tap, for its download to start on: the bytes got.
    pub fn ahead(&self, id: &str, dir: &Path) -> Result<u64> {
        let Some((maker, mix)) = split(id) else { return Ok(0) };
        let (maker, mix) = (maker.as_str(), mix.as_str());
        let stem = file_stem(id);
        let to = dir.join(format!("{stem}.m4a"));
        if to.is_file() || crate::ahead::kept(dir, &stem) {
            return Ok(0);
        }
        std::fs::create_dir_all(dir).map_err(net)?;
        let began = std::time::Instant::now();
        let url = stream_of(maker, mix)?;
        crate::note(&format!("mixcloud {id}: resolve {} ms", began.elapsed().as_millis()));
        crate::ahead::front(&url, &[], &to, std::time::Duration::from_secs(3600))
    }
}

/// The address of a mix's sound, asked of Mixcloud's site.
fn stream_of(maker: &str, mix: &str) -> Result<String> {
    let v = ask(json!({ "query": ASKED, "variables": { "user": maker, "slug": mix } }), None)?;
    let info = &v["data"]["cloudcastLookup"]["streamInfo"];
    info["url"].as_str().and_then(unscramble).ok_or(Error::Refused("This mix can't be streamed".into()))
}

/// An address as the site sends it: written in base64 over the key.
fn unscramble(sent: &str) -> Option<String> {
    let bytes = crate::botguard::b64_decode(sent)?;
    let plain: Vec<u8> = bytes.iter().zip(KEY.iter().cycle()).map(|(b, k)| b ^ k).collect();
    String::from_utf8(plain).ok().filter(|u| u.starts_with("https://"))
}

fn get(url: &str) -> Result<Value> {
    let (status, body) = read(agent().get(url).config().timeout_global(Some(TIMEOUT)).build().call())?;
    if status >= 400 {
        return Err(Error::Status(status));
    }
    serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))
}

fn hit(t: &Value) -> Option<Hit> {
    Some(Hit {
        id: t["key"].as_str()?.trim_matches('/').to_owned(),
        title: t["name"].as_str()?.to_owned(),
        artist: t["user"]["name"].as_str().unwrap_or_default().to_owned(),
        seconds: t["audio_length"].as_u64().unwrap_or(0) as u32,
        art: t["pictures"]["large"].as_str().unwrap_or_default().to_owned(),
        isrc: None,
    })
}

/// Asks the site's own query, with the session when there is one; the cookie is never logged.
fn ask(body: Value, cookie: Option<&str>) -> Result<Value> {
    let mut req = agent().post(QUERY).config().timeout_global(Some(TIMEOUT)).build().header("User-Agent", AGENT);
    if let Some(c) = cookie {
        req = req.header("Cookie", c);
    }
    match read(req.send_json(body))? {
        (200..=299, text) => serde_json::from_str::<Value>(&text).map_err(|_| Error::Parse("not JSON")),
        (s, _) => Err(Error::Status(s)),
    }
}

/// A mix's address as maker and slug, the slug's `%` escapes undone for the query.
fn split(id: &str) -> Option<(String, String)> {
    let named =
        |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'%'));
    let (m, t) = id.split_once('/').filter(|(m, t)| named(m) && named(t))?;
    Some((crate::tidal::decode(m), crate::tidal::decode(t)))
}

/// The file a mix is kept in, without its ending: only letters, digits, `-` and `_`, and never too long.
fn file_stem(id: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(100).collect()
    };
    let (maker, mix) = id.split_once('/').unwrap_or((id, ""));
    format!("mc-{}-{}", clean(maker), clean(mix))
}

/// A tag's address from its name: `Greek Music` is `greek-music`.
fn slug(tag: &str) -> String {
    let words: Vec<String> = tag.split_whitespace().map(str::to_lowercase).collect();
    encode(&words.join("-"))
}

/// A maker or tag among search answers, as a hit that opens its list.
fn opener(t: &Value) -> Option<Hit> {
    let key = t["key"].as_str()?.trim_matches('/');
    let (id, artist) = match key.strip_prefix("genres/").or_else(|| key.strip_prefix("tag/")) {
        Some(tag) => (format!("{TAG}{tag}"), "Mixcloud tag"),
        None if !key.contains('/') => (format!("{MAKER}{key}"), "Mixcloud maker"),
        None => return None,
    };
    Some(Hit {
        id,
        title: t["name"].as_str()?.to_owned(),
        artist: artist.to_owned(),
        seconds: 0,
        art: t["pictures"]["large"].as_str().unwrap_or_default().to_owned(),
        isrc: None,
    })
}

/// The tracklist the query gave: its sections, or what the notes list.
fn listed(c: &Value) -> Tracklist {
    let name = c["name"].as_str().unwrap_or_default().to_owned();
    let tracks: Vec<Track> = (c["sections"].as_array().into_iter().flatten())
        .filter(|s| s["__typename"] == "TrackSection")
        .filter_map(|s| {
            let (artist, title) = (s["artistName"].as_str()?.trim(), s["songName"].as_str()?.trim());
            // Some uploads fill the artist with the form's own word; the title alone is searched then.
            let artist = if PLACEHOLDER.iter().any(|p| artist.eq_ignore_ascii_case(p)) { "" } else { artist };
            (!title.is_empty()).then(|| Track {
                artist: artist.to_owned(),
                title: title.to_owned(),
                start: s["startSeconds"].as_u64().map(|n| n as u32),
            })
        })
        .collect();
    if !tracks.is_empty() {
        return Tracklist { name, tracks, from_notes: false };
    }
    let tracks = notes(c["description"].as_str().unwrap_or_default());
    Tracklist { name, tracks, from_notes: true }
}

/// What some uploads put for an artist they did not name.
const PLACEHOLDER: [&str; 6] = ["title", "artist", "unknown", "id", "unknown artist", "-"];

/// Words in a last bracket that make it part of the title, not the label.
const VERSION: [&str; 12] =
    ["mix", "remix", "edit", "version", "dub", "vip", "rework", "bootleg", "feat", "live", "extended", "instrumental"];

/// The songs a mix's notes list, one a line: `01. Artist - Title`, `Artist - Title [Label]`, `[12:30] Artist -
/// Title`, `Artist – Title (03:15)`. One or two such lines are a title or a remark, not a list, so fewer than three give none;
/// a second list numbered from 1 again (books spoken of, say) ends it.
pub fn notes(text: &str) -> Vec<Track> {
    let mut tracks = Vec::new();
    let mut numbered = false;
    for line in text.lines() {
        let line = line.trim().trim_start_matches(['-', '*', '•', '>', '#']).trim();
        if line.is_empty() || line.contains("http") || line.contains("www.") {
            continue;
        }
        let (start, rest) = lead_time(line);
        let (number, rest) = lead_number(rest);
        if number == Some(1) && numbered && !tracks.is_empty() {
            break;
        }
        numbered |= number.is_some();
        let (rest, end_time) = tail_time(rest);
        let (start, rest) = match start {
            Some(s) => (Some(s), rest),
            None => {
                let (s, r) = lead_time(rest);
                (s.or(end_time), r)
            }
        };
        let Some((artist, title)) = split_names(rest) else { continue };
        let title = drop_label(title);
        let ok = |s: &str| !s.is_empty() && s.chars().count() <= 80 && !s.ends_with(':');
        if ok(artist) && ok(&title) {
            tracks.push(Track { artist: artist.to_owned(), title, start });
        }
    }
    if tracks.len() < 3 { Vec::new() } else { tracks }
}

/// `h:mm:ss` or `mm:ss`, bare or in brackets, at the line's front, and what follows it.
fn lead_time(line: &str) -> (Option<u32>, &str) {
    let open = line.strip_prefix(['[', '(']).unwrap_or(line);
    let end = open.find(|c: char| !(c.is_ascii_digit() || c == ':')).unwrap_or(open.len());
    match clock(&open[..end]) {
        Some(t) => {
            let rest = open[end..].trim_start_matches([']', ')']).trim_start();
            (Some(t), rest.trim_start_matches(['-', '–', '—', '|', '.']).trim_start())
        }
        None => (None, line),
    }
}

/// A time at the line's end, as `(03:15)` or `- 1:02:03`, and what was before it.
fn tail_time(line: &str) -> (&str, Option<u32>) {
    let body = line.trim_end_matches([']', ')']);
    let begin = (body.char_indices().rev())
        .find(|&(_, c)| !(c.is_ascii_digit() || c == ':'))
        .map_or(0, |(i, c)| i + c.len_utf8());
    match clock(&body[begin..]) {
        Some(t) if begin > 0 => {
            let before = body[..begin].trim_end().trim_end_matches(['[', '(', '-', '–', '|', '@']).trim_end();
            (before, Some(t))
        }
        _ => (line, None),
    }
}

/// Seconds from `h:mm:ss` or `mm:ss`.
fn clock(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.split(':').collect();
    if !(2..=3).contains(&parts.len()) || parts.iter().any(|p| p.is_empty() || p.len() > 2) {
        return None;
    }
    let n: Vec<u32> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    if n[1..].iter().any(|&x| x > 59) {
        return None;
    }
    Some(n.iter().fold(0, |a, &x| a * 60 + x))
}

/// A track number at the front (`01.`, `1)`, `#3`, `07 `) and what follows. A bare number with no leading zero
/// is a name (`50 Cent`), kept.
fn lead_number(line: &str) -> (Option<u32>, &str) {
    let digits = line.find(|c: char| !c.is_ascii_digit()).unwrap_or(line.len());
    if digits == 0 || digits > 3 {
        return (None, line);
    }
    let n: Option<u32> = line[..digits].parse().ok();
    let rest = &line[digits..];
    if let Some(r) = rest.strip_prefix(['.', ')', ':']).filter(|r| r.starts_with(' ')) {
        return (n, r.trim_start());
    }
    if line.starts_with('0') && rest.starts_with([' ', '\t']) {
        return (n, rest.trim_start().trim_start_matches(['-', '–']).trim_start());
    }
    (None, line)
}

/// `Artist - Title` by its first spaced dash of any kind.
fn split_names(line: &str) -> Option<(&str, &str)> {
    [" - ", " – ", " — ", " -- "]
        .iter()
        .filter_map(|d| line.find(d).map(|at| (at, d.len())))
        .min()
        .map(|(at, len)| (line[..at].trim(), line[at + len..].trim()))
}

/// The title without a label in its last bracket: `Title [Label]`, or `Title (Label Records)`.
fn drop_label(title: &str) -> String {
    let t = title.trim();
    let Some(close) = t.chars().last().filter(|c| matches!(c, ']' | ')')) else { return t.to_owned() };
    let open = if close == ']' { '[' } else { '(' };
    let Some(at) = t.rfind(open) else { return t.to_owned() };
    let inside = t[at + 1..t.len() - 1].to_lowercase();
    let version = VERSION.iter().any(|w| inside.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w));
    let label = ["records", "recordings", "rcrds", "music", "label", "recs"]
        .iter()
        .any(|w| inside.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w));
    let before = t[..at].trim_end();
    if !version && !before.is_empty() && (close == ']' || label) { before.to_owned() } else { t.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notes as uploaders wrote them, taken from live mixes (trimmed).
    const STEIN: &str = "TRACKLIST:\n\n01. Sambo – Early Hours (Get On The Dancefloor)  \n02. Gianni Firmaio – Aura\n03. Tony Cortez – Favela  \n04. Tony Cortez, Allan Nunez feat. El Guacala – Gimmi  \n05. Chus & Ceballos – Somos Uno  \n";
    const LUCA: &str = "Lex Luca Live in the mix - Best Tracks of 2026 [Pt1]\n\nOdyssey Inc. - Get Back To You (Trois Garcon)\nDJ Chus & Harry Romero - Celebrate Life (Nervous Records)\nDarius Syrossian & Melon Bomb - Party People [Basement Mix] (MOXY MUZIK)\nKristin Velvet - Build That Beat (Hot Creations)\nJavi Bora & Matheo Velez - Funky Sister Girl (ORIGINS RCRDS)\n";
    const GREEK: &str = "1. Raphael Meleteas - Day Off\n2. A.A. Williams – Wolves\n7. Γιώργος Κωστογιώργης & Κατερίνα Σισίννι - Τα πρωινά λεωφορεία\n8. Μπλε Υποσυνείδητο - Ρεμέτζο Ρομάντζο\n\n1. Φώντας Τρούσας – Underground Πρωτοπορία και αμφισβήτηση\n2. Χίλντα Παπαδημητρίου – Κομπολόι στο χώμα\n";

    fn names(t: &[Track]) -> Vec<(&str, &str, Option<u32>)> {
        t.iter().map(|t| (t.artist.as_str(), t.title.as_str(), t.start)).collect()
    }

    #[test]
    fn reads_numbered_notes() {
        let t = notes(STEIN);
        assert_eq!(t.len(), 5);
        assert_eq!(names(&t)[0], ("Sambo", "Early Hours (Get On The Dancefloor)", None));
        assert_eq!(names(&t)[3].0, "Tony Cortez, Allan Nunez feat. El Guacala");
    }

    #[test]
    fn reads_labels_off_and_keeps_versions() {
        let t = notes(LUCA);
        // The heading names the show, not a song, but reads as one: it leads the list.
        assert_eq!(t.len(), 6);
        assert_eq!(names(&t)[1], ("Odyssey Inc.", "Get Back To You (Trois Garcon)", None));
        assert_eq!(names(&t)[2].1, "Celebrate Life");
        assert_eq!(names(&t)[3].1, "Party People [Basement Mix] (MOXY MUZIK)");
        assert_eq!(names(&t)[5].1, "Funky Sister Girl");
        assert_eq!(drop_label("Water [Mark Francis Remix] [BBE]"), "Water [Mark Francis Remix]");
        assert_eq!(drop_label("Madan [Defected]"), "Madan");
    }

    #[test]
    fn reads_greek_and_stops_at_a_second_list() {
        let t = notes(GREEK);
        assert_eq!(t.len(), 4);
        assert_eq!(names(&t)[2], ("Γιώργος Κωστογιώργης & Κατερίνα Σισίννι", "Τα πρωινά λεωφορεία", None));
    }

    #[test]
    fn reads_times_at_either_end() {
        let t = notes(
            "[00:00] Bicep - Glue\n03:15 - Ross From Friends – Talk To Me You'll Understand\n1:02:03 Fred again.. - Delilah\nJamie xx - Gosh (58:10)\n",
        );
        assert_eq!(
            names(&t),
            vec![
                ("Bicep", "Glue", Some(0)),
                ("Ross From Friends", "Talk To Me You'll Understand", Some(195)),
                ("Fred again..", "Delilah", Some(3723)),
                ("Jamie xx", "Gosh", Some(3490)),
            ]
        );
        assert_eq!(
            names(&notes("50 Cent - In Da Club\n2 Unlimited - No Limit\n3LAU - How You Love Me"))[0].0,
            "50 Cent"
        );
    }

    #[test]
    fn a_title_or_prose_is_no_list() {
        assert!(notes("Greek Soul - Lets Go Greek 2014\r\n\r\nFirst Mix in 2014 - Enjoyyy").is_empty());
        assert!(notes("Greek Hits Summer 2026").is_empty());
        assert!(notes("FB Page : https://www.facebook.com/x - y\nIG : z").is_empty());
    }

    #[test]
    fn reads_sections_before_notes() {
        // As the query answered for DasPeet's mix: times there, and for HRPTY's: none.
        let c = json!({"name": "Xmas", "description": "A - B\nC - D", "sections": [
            {"__typename": "TrackSection", "artistName": "JAMES BROWN", "songName": "FUNKY CHRISTMAS", "startSeconds": 0},
            {"__typename": "TrackSection", "artistName": "Martin Garrix & Ed Sheeran", "songName": "Repeat It (2015 Version)", "startSeconds": null},
            {"__typename": "TrackSection", "artistName": "TITLE", "songName": "Parafora", "startSeconds": null},
            {"__typename": "ChapterSection"}]});
        let l = listed(&c);
        assert!(!l.from_notes);
        assert_eq!(
            names(&l.tracks),
            vec![
                ("JAMES BROWN", "FUNKY CHRISTMAS", Some(0)),
                ("Martin Garrix & Ed Sheeran", "Repeat It (2015 Version)", None),
                ("", "Parafora", None)
            ]
        );
        let l = listed(&json!({"name": "Wolf X DJ Norita", "description": null, "sections": []}));
        assert!(l.tracks.is_empty() && l.from_notes);
    }

    #[test]
    fn opens_makers_and_tags() {
        let u = opener(&json!({"key": "/GreekBeatRadio/", "name": "GreekBeat Radio"})).unwrap();
        assert_eq!(u.id, format!("{MAKER}GreekBeatRadio"));
        let t = opener(&json!({"key": "/genres/greek/", "name": "Greek"})).unwrap();
        assert_eq!(t.id, format!("{TAG}greek"));
        assert_eq!(slug("Greek Music"), "greek-music");
        assert!(Mixcloud::default().list("playlist:mixcloud-user:../x", None).is_err());
        assert!(Mixcloud::default().list(FAVOURITES, None).is_err());
        let m = Mixcloud::default();
        m.restore("a=1; c=abc; mixcloud_user=me");
        assert!(m.signed_in() && m.username() == "me");
        assert_eq!(file_stem("dj/a-mix"), "mc-dj-a-mix");
        assert_eq!(split("kasetophono/%CE%B3").map(|s| s.1), Some("γ".into()));
    }

    #[test]
    #[ignore = "network: talks to Mixcloud"]
    fn live_tracklists() {
        let m = Mixcloud::default();
        assert!(m.tracklist("djnori/wolf-x-dj-norita").unwrap().tracks.is_empty());
        let l = m.tracklist("djsteinofficial/dj-stein-live-at-catedral-deejay-ex-friends-guarda-2026").unwrap();
        assert!(l.from_notes && l.tracks.len() >= 10, "{l:?}");
        let tag = m.search("#greek", None).unwrap();
        assert!(tag.hits.len() > 5);
        let users = m.search("greek", None).unwrap();
        assert!(users.hits.iter().any(|h| h.id.starts_with(MAKER)));
    }

    #[test]
    fn reads_a_hit_and_an_address() {
        let t = json!({"key": "/dj/a-mix/", "name": "Mix", "audio_length": 3600,
            "user": {"name": "DJ"}, "pictures": {"large": "https://x/y.jpg"}});
        let h = hit(&t).unwrap();
        assert_eq!((h.id.as_str(), h.artist.as_str(), h.seconds), ("dj/a-mix", "DJ", 3600));
        assert_eq!(hit(&json!({"name": "x"})), None);
        let scrambled: Vec<u8> =
            b"https://dl.mixcloud.com/a.m4a".iter().zip(KEY.iter().cycle()).map(|(b, k)| b ^ k).collect();
        assert_eq!(unscramble(&crate::botguard::b64_url(&scrambled)).as_deref(), Some("https://dl.mixcloud.com/a.m4a"));
        assert_eq!(unscramble("!!"), None);
        assert!(Mixcloud::default().fetch("../x", Path::new("."), &|_, _| true).is_err());
    }

    #[test]
    #[ignore = "network: talks to Mixcloud"]
    fn live_search_and_stream() {
        let page = Mixcloud::default().search("deep house", None).unwrap();
        assert!(page.hits.len() > 5 && page.more.is_some());
        let (maker, mix) = page.hits[0].id.split_once('/').unwrap();
        let v = json!({ "query": ASKED, "variables": { "user": maker, "slug": mix } });
        let (_, body) = read(agent().post(QUERY).send_json(v)).unwrap();
        let v: Value = serde_json::from_str(&body).unwrap();
        assert!(unscramble(v["data"]["cloudcastLookup"]["streamInfo"]["url"].as_str().unwrap()).is_some());
    }
}
