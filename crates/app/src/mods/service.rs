//! Service mods, `.djsmod`: a streaming service described in two text files and run by the app's own engine.
//! A mod holds no code. It names its hosts, and the engine asks only those, over HTTPS, at its pace and within
//! size caps; each ask goes through the network gate, so a hidden mod reaches nothing. See `docs/mods.md`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::manifest::Manifest;
use super::zip;
use crate::prepare::sources::{Keep, Source, TrackRef};

/// The most a `.djsmod` and each of its files may be.
pub const LIMITS: zip::Limits = zip::Limits { entries: 8, file: 32 << 10, total: 64 << 10 };
/// The most an answer to a search or a look-up may be, and a song's file.
const ANSWER: u64 = 2 << 20;
const SONG: u64 = 300 << 20;
const TIMEOUT: Duration = Duration::from_secs(20);
const SONG_TIMEOUT: Duration = Duration::from_secs(600);
/// Redirects followed, each to one of the mod's own hosts.
const HOPS: usize = 3;

/// The keys `service.txt` may hold; anything else is refused, so a mistyped key is never silently ignored.
const KEYS: [&str; 24] = [
    "search.url",
    "search.list",
    "search.paging",
    "search.size",
    "radio.url",
    "radio.list",
    "fetch.url",
    "fetch.item",
    "fetch.file",
    "fetch.extension",
    "hit.id",
    "hit.title",
    "hit.artist",
    "hit.duration",
    "hit.duration_as",
    "hit.artwork",
    "hit.licence",
    "hit.licence_url",
    "hit.page",
    "limits.per_minute",
    "login.kind",
    "login.label",
    "login.url",
    "terms.text",
];
/// The keys `mod.txt` may hold.
const MOD_KEYS: [&str; 9] = ["id", "name", "version", "author", "kind", "min_app", "gives", "hosts", "format"];

/// How a mod is signed in to: not at all, or with a key the user gets from the service and pastes in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Login {
    None,
    Key { label: String, url: String },
}

/// One ask: a URL template and its query and header templates.
#[derive(Clone, Debug, Default, PartialEq)]
struct Ask {
    url: String,
    params: Vec<(String, String)>,
    headers: Vec<(String, String)>,
}

/// Where a hit's fields are in an answer, each a path like `files.0.download_url`, `a|b` taking the first found.
#[derive(Clone, Debug, Default, PartialEq)]
struct Map {
    id: String,
    title: String,
    artist: String,
    duration: String,
    duration_as: String,
    artwork: String,
    licence: String,
    licence_url: String,
    page: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paging {
    /// `{offset}` counts songs, from 0.
    Offset,
    /// `{page}` counts pages, from 1.
    Page,
}

/// An installed service mod, checked whole.
#[derive(Debug)]
pub struct ModService {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub hosts: Vec<String>,
    pub login: Login,
    pub terms: String,
    /// What it gives, as bits of [`crate::services::can`].
    pub gives: u32,
    search: Ask,
    list: String,
    paging: Paging,
    size: u32,
    fetch: Ask,
    /// Songs like one, by its artist and title, read as a search's answer is.
    radio: Option<(Ask, String)>,
    item: String,
    file: String,
    extension: String,
    hit: Map,
    gap: Duration,
    last: Mutex<Option<Instant>>,
    /// The installed file, removed by Remove.
    pub path: PathBuf,
}

/// Whether `h` is a plain host name: letters, digits, dashes and dots, with a dot inside.
fn host_name(h: &str) -> bool {
    let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.');
    h.len() <= 253 && h.contains('.') && h.chars().all(ok) && !h.starts_with(['.', '-']) && !h.ends_with('.')
}

/// The host of an `https://` address, lower-cased; none for any other scheme.
fn https_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let auth = rest.split(['/', '?', '#']).next()?;
    (!auth.contains(['@', '{', '}'])).then(|| auth.split(':').next().unwrap_or_default().to_ascii_lowercase())
}

/// A word as a query value carries it.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The value at `path` in `v`, as text: `a|b` gives the first of them found; numbers as written.
fn pick(v: &Value, path: &str) -> String {
    path.split('|')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .find_map(|p| {
            let at = p.split('.').try_fold(v, |v, step| match step.parse::<usize>() {
                Ok(n) if v.is_array() => v.get(n),
                _ => v.get(step),
            })?;
            let text = match at {
                Value::String(s) => s.trim().to_owned(),
                Value::Number(n) => n.as_u64().map_or_else(|| n.to_string(), |n| n.to_string()),
                Value::Bool(b) => b.to_string(),
                _ => return None,
            };
            (!text.is_empty()).then_some(text)
        })
        .unwrap_or_default()
}

/// A length read as the mod says it is written: whole seconds, milliseconds, or `m:ss` and `h:mm:ss`.
fn seconds(text: &str, written: &str) -> u32 {
    match written {
        "clock" => text.split(':').try_fold(0u32, |acc, p| p.trim().parse::<u32>().ok().map(|n| acc * 60 + n)),
        "ms" => text.parse::<f64>().ok().map(|ms| (ms / 1000.0).round() as u32),
        _ => text.parse::<f64>().ok().map(|s| s.round() as u32),
    }
    .unwrap_or(0)
}

/// A song's id kept as a file name: only plain letters, so a mod's answer never picks where a file goes.
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// `major.minor.patch` as numbers, to compare versions.
fn version(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.trim().split('.').map(|p| p.parse::<u32>().ok());
    Some([parts.next()??, parts.next().unwrap_or(Some(0))?, parts.next().unwrap_or(Some(0))?])
}

impl ModService {
    /// Reads and checks a `.djsmod`: refused whole on anything it does not know or allow.
    pub fn open(bytes: &[u8], path: PathBuf) -> Result<Self, String> {
        let entries = zip::list(bytes, &LIMITS)?;
        let text = |name: &str| -> Result<Manifest, String> {
            let e = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)).ok_or(format!("no {name} inside"))?;
            Ok(Manifest::parse(&zip::read(bytes, e)?))
        };
        let (m, s) = (text("mod.txt")?, text("service.txt")?);
        if let Some(k) = m.keys().find(|k| !MOD_KEYS.contains(k)) {
            return Err(format!("mod.txt: {k} is not a mod key"));
        }
        let given = |k: &str| m.get(k).map(str::to_owned).ok_or(format!("mod.txt has no {k}"));
        let id = given("id")?.to_ascii_lowercase();
        if id.len() > 32 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err("mod.txt: an id is up to 32 letters, digits and dashes".into());
        }
        if given("kind")? != "service" {
            return Err("mod.txt: this build installs only kind = service".into());
        }
        let (want, have) = (version(&given("min_app")?), version(env!("CARGO_PKG_VERSION")));
        if want.is_none_or(|w| have.is_some_and(|h| w > h)) {
            return Err(format!("made for DJ Sugar {} or newer; update the app", given("min_app")?));
        }
        use crate::services::can;
        let mut gives = 0;
        for g in given("gives")?.to_ascii_lowercase().split(',').map(str::trim) {
            gives |= match g {
                "search" => can::SEARCH,
                "audio" => can::AUDIO,
                "radio" => can::RADIO,
                _ => return Err("mod.txt: a service mod gives search, audio, radio or some of them".into()),
            };
        }
        let hosts: Vec<String> = given("hosts")?.split(',').map(|h| h.trim().to_ascii_lowercase()).collect();
        if hosts.len() > 8 || !hosts.iter().all(|h| host_name(h)) {
            return Err("mod.txt: hosts are up to 8 plain host names".into());
        }
        let ours = |url: &str| https_host(url).is_some_and(|h| hosts.iter().any(|o| sugar_net::gate::owns(o, &h)));
        let known = |k: &str| KEYS.contains(&k) || ["search", "fetch", "radio"].iter().any(|a| ask_key(k, a));
        if let Some(k) = s.keys().find(|k| !known(k)) {
            return Err(format!("service.txt: {k} is not a service key"));
        }
        let ask = |a: &str| -> Result<Ask, String> {
            let url = s.get(&format!("{a}.url")).unwrap_or_default().to_owned();
            if !ours(&url) {
                return Err(format!("service.txt: {a}.url must be https:// on one of the mod's hosts"));
            }
            let all = |what: &str| -> Vec<(String, String)> {
                let head = format!("{a}.{what}.");
                s.keys().filter_map(|k| Some((k.strip_prefix(&head)?.to_owned(), s.get(k)?.to_owned()))).collect()
            };
            let headers = all("header");
            if headers.iter().any(|(h, _)| matches!(h.as_str(), "host" | "cookie" | "content-length")) {
                return Err("service.txt: a mod may not set Host, Cookie or Content-Length".into());
            }
            Ok(Ask { url, params: all("param"), headers })
        };
        let field = |k: &str| s.get(k).unwrap_or_default().to_owned();
        let hit = Map {
            id: field("hit.id"),
            title: field("hit.title"),
            artist: field("hit.artist"),
            duration: field("hit.duration"),
            duration_as: field("hit.duration_as"),
            artwork: field("hit.artwork"),
            licence: field("hit.licence"),
            licence_url: field("hit.licence_url"),
            page: field("hit.page"),
        };
        if hit.id.is_empty() || hit.title.is_empty() {
            return Err("service.txt: hit.id and hit.title are needed".into());
        }
        if !matches!(hit.duration_as.as_str(), "" | "seconds" | "ms" | "clock") {
            return Err("service.txt: hit.duration_as is seconds, ms or clock".into());
        }
        let login = match field("login.kind").as_str() {
            "" | "none" => Login::None,
            "key" => Login::Key { label: field("login.label"), url: field("login.url") },
            other => return Err(format!("service.txt: login.kind {other} is not none or key")),
        };
        let paging = match field("search.paging").as_str() {
            "" | "offset" => Paging::Offset,
            "page" => Paging::Page,
            _ => return Err("service.txt: search.paging is offset or page".into()),
        };
        let radio = match (gives & can::RADIO != 0, s.get("radio.url").is_some()) {
            (true, true) => Some((ask("radio")?, field("radio.list"))),
            (false, false) => None,
            _ => return Err("service.txt: a [radio] goes with gives = radio, and only with it".into()),
        };
        let per_minute = s.number("limits.per_minute", 1.0, 120.0).unwrap_or(30.0);
        let extension = s.get("fetch.extension").unwrap_or("mp3").to_ascii_lowercase();
        if !matches!(extension.as_str(), "mp3" | "ogg" | "opus" | "flac" | "m4a" | "wav") {
            return Err("service.txt: fetch.extension is an audio file's".into());
        }
        Ok(ModService {
            name: given("name")?.chars().take(40).collect(),
            version: given("version")?,
            author: m.get("author").unwrap_or_default().chars().take(60).collect(),
            terms: field("terms.text"),
            search: ask("search")?,
            list: field("search.list"),
            paging,
            size: s.number("search.size", 1.0, 100.0).unwrap_or(20.0) as u32,
            fetch: ask("fetch")?,
            radio,
            gives,
            item: field("fetch.item"),
            file: field("fetch.file"),
            extension,
            hit,
            gap: Duration::from_secs_f32(60.0 / per_minute),
            last: Mutex::new(None),
            login,
            hosts,
            id,
            path,
        })
    }

    /// The key it goes by in the gate, in Settings and in a saved song: `mod-` and its id.
    pub fn key(&self) -> String {
        format!("mod-{}", self.id)
    }

    /// The user's key for it, kept beside the installed file; empty when none was given.
    pub fn user_key(&self) -> String {
        std::fs::read_to_string(self.path.with_extension("key")).map(|k| k.trim().to_owned()).unwrap_or_default()
    }

    pub fn set_user_key(&self, key: &str) -> std::io::Result<()> {
        let key: String = key.trim().chars().filter(|c| c.is_ascii_graphic()).take(200).collect();
        std::fs::write(self.path.with_extension("key"), key)
    }

    /// Whether it can be asked: shown, and given its key when it needs one.
    pub fn ready(&self) -> bool {
        crate::services::key_shown(&self.key()) && (self.login == Login::None || !self.user_key().is_empty())
    }

    /// A template filled in: each `{name}` from `words`, encoded for a URL when `url` says so; `{=path}` from `at`.
    fn fill(&self, template: &str, words: &[(&str, &str)], at: &Value, url: bool) -> String {
        let key = self.user_key();
        let mut out = template.to_owned();
        for (name, value) in words.iter().copied().chain([("key", key.as_str())]) {
            let v = if url { encode(value) } else { value.to_owned() };
            out = out.replace(&format!("{{{name}}}"), &v);
        }
        while let Some(from) = out.find("{=") {
            let Some(len) = out[from..].find('}') else { break };
            let v = pick(at, &out[from + 2..from + len]);
            out.replace_range(from..=from + len, &if url { encode(&v) } else { v });
        }
        out
    }

    /// The address and headers of `ask`, filled in.
    fn build(&self, ask: &Ask, words: &[(&str, &str)], at: &Value) -> (String, Vec<(String, String)>) {
        let mut url = self.fill(&ask.url, words, at, false);
        for (n, (k, v)) in ask.params.iter().enumerate() {
            url.push(if n == 0 && !url.contains('?') { '?' } else { '&' });
            url += &format!("{}={}", encode(k), self.fill(v, words, at, true));
        }
        (url, ask.headers.iter().map(|(k, v)| (k.clone(), self.fill(v, words, at, false))).collect())
    }

    /// Waits out the mod's pace since its last ask.
    fn pace(&self) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(wait) = last.map(|l| self.gap.saturating_sub(l.elapsed())) {
            std::thread::sleep(wait);
        }
        *last = Some(Instant::now());
    }

    /// Asks `url`, redirects followed only to the mod's hosts; the answer handed to `take` with its size capped.
    fn ask<T>(
        &self,
        url: &str,
        headers: &[(String, String)],
        wait: Duration,
        take: impl FnOnce(&mut dyn Read) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut url = url.to_owned();
        for _ in 0..=HOPS {
            let host = https_host(&url).filter(|h| self.hosts.iter().any(|o| sugar_net::gate::owns(o, h)));
            if host.is_none() {
                return Err(format!("{} asked for an address off its hosts", self.name));
            }
            if !crate::services::key_shown(&self.key()) {
                return Err(crate::services::UNKNOWN.into());
            }
            self.pace();
            let mut req = sugar_net::http::agent().get(&url);
            for (k, v) in headers {
                req = req.header(k.as_str(), v.as_str());
            }
            let req = req.config().max_redirects(0).http_status_as_error(false).timeout_global(Some(wait)).build();
            let mut resp = req.call().map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            if (300..400).contains(&status) {
                let to = resp.headers().get("location").and_then(|l| l.to_str().ok()).unwrap_or_default();
                url = match to.strip_prefix('/') {
                    Some(path) if !to.starts_with("//") => format!("https://{}/{path}", host.unwrap_or_default()),
                    _ => to.to_owned(),
                };
                continue;
            }
            if status >= 400 {
                return Err(format!("{} answered {status}", self.name));
            }
            let most = if wait == SONG_TIMEOUT { SONG } else { ANSWER };
            let mut body = resp.body_mut().with_config().limit(most + 1).reader();
            return take(&mut body);
        }
        Err(format!("{} sent too many redirects", self.name))
    }

    /// An answer read as JSON, refused when it is bigger than an answer may be.
    fn json(&self, url: &str, headers: &[(String, String)]) -> Result<Value, String> {
        self.ask(url, headers, TIMEOUT, |r| {
            serde_json::from_slice(&capped(r)?).map_err(|_| "its answer is not JSON".to_owned())
        })
    }

    /// A hit read from one item of an answer; none without an id that can name a file, or a title.
    fn hit(&self, item: &Value) -> Option<sugar_net::Hit> {
        let id = pick(item, &self.hit.id);
        let title = pick(item, &self.hit.title);
        (safe_id(&id) && !title.is_empty()).then(|| sugar_net::Hit {
            id,
            title,
            artist: pick(item, &self.hit.artist),
            seconds: seconds(&pick(item, &self.hit.duration), &self.hit.duration_as),
            art: Some(pick(item, &self.hit.artwork)).filter(|a| https_host(a).is_some()).unwrap_or_default(),
            isrc: None,
        })
    }

    /// The hits in a whole search answer, its list at `path` or the answer itself.
    fn hits_at(&self, answer: &Value, path: &str) -> Vec<sugar_net::Hit> {
        let list = if path.is_empty() { Some(answer) } else { list_at(answer, path) };
        list.and_then(Value::as_array).map(|a| a.iter().filter_map(|i| self.hit(i)).collect()).unwrap_or_default()
    }

    /// Songs by words; `page` counts from 0.
    pub fn search(&self, words: &str, page: u32) -> Result<Vec<sugar_net::Hit>, String> {
        let (size, offset) = (self.size.to_string(), (page * self.size).to_string());
        let number = if self.paging == Paging::Page { (page + 1).to_string() } else { offset.clone() };
        let fill = [("query", words), ("limit", size.as_str()), ("offset", offset.as_str()), ("page", number.as_str())];
        let (url, headers) = self.build(&self.search, &fill, &Value::Null);
        Ok(self.hits_at(&self.json(&url, &headers)?, &self.list))
    }

    /// Songs like the one by `artist` called `title`, from its radio; none when it keeps no radio.
    pub fn radio(&self, artist: &str, title: &str) -> Result<Vec<sugar_net::Hit>, String> {
        let Some((ask, list)) = &self.radio else { return Ok(Vec::new()) };
        let query = format!("{artist} {title}");
        let fill = [("artist", artist), ("title", title), ("query", query.trim()), ("limit", "20")];
        let (url, headers) = self.build(ask, &fill, &Value::Null);
        Ok(self.hits_at(&self.json(&url, &headers)?, if list.is_empty() { &self.list } else { list }))
    }

    /// How many songs a page of its search holds.
    pub fn page_size(&self) -> usize {
        self.size as usize
    }

    /// The hub's tab for it.
    pub fn service(&self) -> crate::hub::Service {
        crate::hub::Service::Mod(slot(&self.key(), &self.name))
    }

    /// What its licence asks shown with a song, from the song's item in an answer.
    fn credit(&self, item: &Value) -> String {
        let at = |path: &str| pick(item, path);
        let by = at(&self.hit.artist);
        let title =
            format!("\"{}\"{}", at(&self.hit.title), if by.is_empty() { String::new() } else { format!(" by {by}") });
        let lines = [title, at(&self.hit.licence), at(&self.hit.licence_url), at(&self.hit.page), self.terms.clone()];
        lines.into_iter().filter(|l| !l.is_empty()).map(|l| l + "\n").collect()
    }

    /// Where the song `id` is kept in `dir`.
    pub fn kept(&self, id: &str, dir: &Path) -> PathBuf {
        dir.join(format!("{}-{id}.{}", self.key(), self.extension))
    }

    /// The song `id`'s file in `dir`, with its credit beside it; `going` says false to stop.
    pub fn fetch(&self, id: &str, dir: &Path, going: &(dyn Fn() -> bool + Sync)) -> Result<PathBuf, String> {
        if !safe_id(id) {
            return Err(format!("not a song of {}", self.name));
        }
        if !crate::services::key_shown(&self.key()) {
            return Err(format!("{} is hidden", self.name));
        }
        let to = self.kept(id, dir);
        if to.is_file() {
            return Ok(to);
        }
        let (url, headers) = self.build(&self.fetch, &[("id", id)], &Value::Null);
        let (item, file) = if self.file.is_empty() {
            (Value::Null, url)
        } else {
            let answer = self.json(&url, &headers)?;
            let item =
                if self.item.is_empty() { answer } else { list_at(&answer, &self.item).cloned().unwrap_or_default() };
            let file = pick(&item, &self.file);
            (item, file)
        };
        let (_, headers) =
            self.build(&Ask { headers: self.fetch.headers.clone(), ..Ask::default() }, &[("id", id)], &item);
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let part = to.with_extension("part");
        self.ask(&file, &headers, SONG_TIMEOUT, |r| copy(r, &part, going))?;
        std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
        if item != Value::Null {
            let _ = std::fs::write(to.with_extension("licence.txt"), self.credit(&item));
        }
        Ok(to)
    }
}

/// An answer read whole, refused when it is bigger than an answer may be.
fn capped(r: &mut dyn Read) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    r.take(ANSWER + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > ANSWER { Err("its answer is too big".into()) } else { Ok(bytes) }
}

/// Whether `k` is one of an ask's query or header keys.
fn ask_key(k: &str, ask: &str) -> bool {
    k.strip_prefix(ask)
        .and_then(|r| r.strip_prefix('.'))
        .is_some_and(|r| r.strip_prefix("param.").or(r.strip_prefix("header.")).is_some_and(|n| !n.is_empty()))
}

/// The value at a dotted path, kept as JSON.
fn list_at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, step| match step.parse::<usize>() {
        Ok(n) if v.is_array() => v.get(n),
        _ => v.get(step),
    })
}

/// Copies a song's file to `part`, stopped when `going` says so, refused past the most a song may be.
fn copy(r: &mut dyn Read, part: &Path, going: &(dyn Fn() -> bool + Sync)) -> Result<(), String> {
    use std::io::Write;
    let mut out = std::fs::File::create(part).map_err(|e| e.to_string())?;
    let (mut buf, mut total) = (vec![0u8; 64 << 10], 0u64);
    let done = loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => n,
            Err(e) => break Err(e.to_string()),
        };
        total += n as u64;
        if total > SONG {
            break Err("the song's file is too big".into());
        }
        if !going() {
            break Err("stopped".into());
        }
        if let Err(e) = out.write_all(&buf[..n]) {
            break Err(e.to_string());
        }
    };
    if done.is_err() {
        let _ = std::fs::remove_file(part);
    }
    done
}

/// A mod's place in the hub, kept for the whole run: its key, and its name as a tab and as running text show it.
struct Slot {
    key: String,
    name: &'static str,
    title: &'static str,
}

/// Every mod seen this run, by the place its [`crate::hub::Service::Mod`] names; a removed one keeps its place,
/// so its songs show as an unknown service rather than as another mod's.
static SLOTS: RwLock<Vec<Slot>> = RwLock::new(Vec::new());

/// The place of the mod by `key`, given one the first time it is seen.
fn slot(key: &str, name: &str) -> u8 {
    if let Some(n) = SLOTS.read().unwrap_or_else(PoisonError::into_inner).iter().position(|s| s.key == key) {
        return n as u8;
    }
    let mut all = SLOTS.write().unwrap_or_else(PoisonError::into_inner);
    if all.len() >= usize::from(u8::MAX) {
        return u8::MAX;
    }
    // Named once a run each, so the hub's names stay plain borrowed text.
    let title: &'static str = Box::leak(name.to_owned().into_boxed_str());
    all.push(Slot { key: key.to_owned(), name: Box::leak(name.to_uppercase().into_boxed_str()), title });
    (all.len() - 1) as u8
}

/// The key, tab name and running name of the mod at place `n`; none for a place never given.
pub fn slotted(n: u8) -> Option<(String, &'static str, &'static str)> {
    let all = SLOTS.read().unwrap_or_else(PoisonError::into_inner);
    all.get(usize::from(n)).map(|s| (s.key.clone(), s.name, s.title))
}

/// The installed mod at place `n`.
pub fn at(n: u8) -> Option<Arc<ModService>> {
    let (key, _, _) = slotted(n)?;
    installed().into_iter().find(|m| m.key() == key)
}

/// The installed service mods, in the order their files sort.
static INSTALLED: RwLock<Vec<Arc<ModService>>> = RwLock::new(Vec::new());

pub fn installed() -> Vec<Arc<ModService>> {
    INSTALLED.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Reads every `.djsmod` in `dir`, tells the gate their hosts, and keeps those that check; the rest are logged.
pub fn load(dir: &Path) {
    let mut all = Vec::new();
    for path in super::folders::files_in(dir) {
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("djsmod")) {
            continue;
        }
        let read = std::fs::read(&path).map_err(|e| e.to_string());
        match read.and_then(|b| ModService::open(&b, path.clone())) {
            Ok(m) if all.iter().all(|o: &Arc<ModService>| o.id != m.id) => {
                let hosts = sugar_net::gate::Hosts { key: m.key(), hosts: m.hosts.clone() };
                if sugar_net::gate::add(hosts) {
                    sugar_net::gate::set(&m.key(), !crate::services::key_shown(&m.key()));
                    m.service();
                    all.push(Arc::new(m));
                }
            }
            Ok(_) => crate::log::note(&format!("mods: {} has an id another mod has", path.display())),
            Err(why) => crate::log::note(&format!("mods: {} not loaded: {why}", path.display())),
        }
    }
    *INSTALLED.write().unwrap_or_else(PoisonError::into_inner) = all;
}

/// Removes an installed mod, its key with it; the songs fetched from it stay, shown as an unknown service.
pub fn remove(id: &str) -> Result<(), String> {
    let Some(m) = installed().into_iter().find(|m| m.id == id) else { return Err("no such mod".into()) };
    std::fs::remove_file(&m.path).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(m.path.with_extension("key"));
    sugar_net::gate::set(&m.key(), true);
    INSTALLED.write().unwrap_or_else(PoisonError::into_inner).retain(|o| o.id != id);
    Ok(())
}

/// Where a checked `.djsmod` is installed under the data folder, and whether one by its id is there already.
pub fn destination(root: &Path, bytes: &[u8]) -> Result<(PathBuf, bool), String> {
    let m = ModService::open(bytes, PathBuf::new())?;
    let to = root.join(super::folders::Folder::Mods.name()).join(format!("{}.djsmod", m.id));
    let clash = to.exists();
    Ok((to, clash))
}

/// A mod's files packed as a `.djsmod`, by the app's own zip writer.
#[cfg(test)]
fn pack(mod_txt: &[u8], service_txt: &[u8]) -> Vec<u8> {
    zip::write(&[("mod.txt", mod_txt), ("service.txt", service_txt)])
}

/// A service mod as Prepare plans with it, beside the built-in services.
#[derive(Debug)]
pub struct ModSource {
    service: Arc<ModService>,
    key: String,
    cache: PathBuf,
}

impl ModSource {
    pub fn new(service: Arc<ModService>, cache: PathBuf) -> Self {
        ModSource { key: service.key(), service, cache }
    }
}

impl Source for ModSource {
    fn key(&self) -> &str {
        &self.key
    }
    fn label(&self) -> &str {
        if crate::services::key_shown(&self.key) { &self.service.name } else { crate::services::UNKNOWN }
    }
    fn keep(&self) -> Keep {
        Keep::Offline
    }
    fn ready(&self) -> bool {
        self.service.ready()
    }
    fn search(&self, words: &str) -> Result<Vec<TrackRef>, String> {
        Ok(self.service.search(words, 0)?.iter().map(|h| TrackRef::of_hit(&self.key, h)).collect())
    }
    fn kept(&self, t: &TrackRef) -> Option<PathBuf> {
        Some(self.service.kept(&t.id, &self.cache)).filter(|p| safe_id(&t.id) && p.is_file())
    }
    fn fetch(&self, t: &TrackRef, going: &(dyn Fn() -> bool + Sync)) -> Result<PathBuf, String> {
        if !self.service.ready() {
            return Err(crate::services::UNKNOWN.into());
        }
        self.service.fetch(&t.id, &self.cache, going)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CC_MOD: &str = include_str!("../../../../res/mods/ccmixter/mod.txt");
    const CC_SERVICE: &str = include_str!("../../../../res/mods/ccmixter/service.txt");
    const JAMENDO_MOD: &str = include_str!("../../../../res/mods/jamendo/mod.txt");
    const JAMENDO_SERVICE: &str = include_str!("../../../../res/mods/jamendo/service.txt");
    /// A search answer from ccMixter's query service, cut to two uploads.
    const CC_ANSWER: &str = include_str!("../../tests/fixtures/ccmixter_search.json");
    /// A search answer shaped as Jamendo's API documents it.
    const JAMENDO_ANSWER: &str = include_str!("../../tests/fixtures/jamendo_search.json");

    fn shipped(m: &str, s: &str) -> ModService {
        ModService::open(&pack(m.as_bytes(), s.as_bytes()), PathBuf::from("x.djsmod")).expect("the shipped mod reads")
    }

    fn with(m: &str, s: &str) -> Result<ModService, String> {
        ModService::open(&pack(m.as_bytes(), s.as_bytes()), PathBuf::new())
    }

    #[test]
    fn the_shipped_ccmixter_mod_maps_a_recorded_answer_to_songs() {
        let cc = shipped(CC_MOD, CC_SERVICE);
        assert_eq!((cc.id.as_str(), cc.login.clone()), ("ccmixter", Login::None));
        let hits = cc.hits_at(&serde_json::from_str(CC_ANSWER).unwrap(), &cc.list);
        assert_eq!(hits.len(), 2);
        let h = &hits[0];
        assert_eq!(
            (h.id.as_str(), h.title.as_str(), h.artist.as_str(), h.seconds),
            ("46164", "A Foolish Game", "Madam Snowflake", 193)
        );
        assert_eq!(hits[1].artist, "morgantj");
        let item: Value = serde_json::from_str::<Value>(CC_ANSWER).unwrap()[0].clone();
        assert!(cc.credit(&item).contains("Attribution (3.0)\nhttp://creativecommons.org/licenses/by/3.0/"));
    }

    #[test]
    fn the_shipped_jamendo_mod_asks_for_a_key_and_maps_its_answer() {
        let j = shipped(JAMENDO_MOD, JAMENDO_SERVICE);
        assert!(matches!(j.login, Login::Key { .. }));
        let hits = j.hits_at(&serde_json::from_str(JAMENDO_ANSWER).unwrap(), &j.list);
        assert_eq!((hits[0].id.as_str(), hits[0].title.as_str(), hits[0].seconds), ("1532771", "Wind of Change", 214));
        assert!(hits[0].art.starts_with("https://"));
    }

    #[test]
    fn a_radio_is_read_only_where_the_mod_says_it_gives_one() {
        let radio = format!("{CC_SERVICE}\n[radio]\nurl = https://ccmixter.org/api/query\nparam.search = {{artist}}\n");
        let gives = CC_MOD.replace("gives = search, audio", "gives = search, audio, radio");
        let cc = with(&gives, &radio).expect("a mod with a radio reads");
        assert!(cc.gives & crate::services::can::RADIO != 0);
        let (url, _) = cc.build(&cc.radio.clone().unwrap().0, &[("artist", "Madam Snowflake")], &Value::Null);
        assert!(url.ends_with("search=Madam%20Snowflake"), "{url}");
        assert!(with(CC_MOD, &radio).is_err());
        assert!(with(&gives, CC_SERVICE).is_err());
    }

    /// The installed mods and the gate's hosts are one list a run, so tests that load mods take turns.
    static LOADING: Mutex<()> = Mutex::new(());

    /// Installs a mod that needs no key and one that does, as the only mods, until the guard is let go.
    fn two_installed() -> std::sync::MutexGuard<'static, ()> {
        let turn = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = std::env::temp_dir().join(format!("djsmod-two-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The services start first, so their own loading of the mods folder comes before this one.
        crate::services::start(&dir.join("hidden.txt"));
        let tab = CC_MOD.replace("id = ccmixter", "id = tabtest").replace("name = ccMixter", "name = Tab Test");
        std::fs::write(dir.join("tabtest.djsmod"), pack(tab.as_bytes(), CC_SERVICE.as_bytes())).unwrap();
        let key = JAMENDO_MOD.replace("id = jamendo", "id = keytest").replace("name = Jamendo", "name = Key Test");
        std::fs::write(dir.join("keytest.djsmod"), pack(key.as_bytes(), JAMENDO_SERVICE.as_bytes())).unwrap();
        load(&dir);
        turn
    }

    #[test]
    fn an_installed_mod_is_a_tab_and_searched_with_every_service_until_hidden() {
        let _turn = two_installed();
        let sv = installed().iter().find(|m| m.id == "tabtest").expect("installed").service();
        assert_eq!((sv.title(), crate::hub::Service::named("TAB TEST")), ("Tab Test", Some(sv)));
        assert!(crate::services::in_use().any(|s| s == sv));
        assert!(crate::every::sources(&[]).contains(&sv));
        crate::services::set_hidden(sv, true);
        assert!(!crate::services::in_use().any(|s| s == sv) && !crate::every::sources(&[]).contains(&sv));
        assert_eq!(sv.label(), crate::services::UNKNOWN);
        crate::services::set_hidden(sv, false);
    }

    #[test]
    fn a_key_typed_in_the_window_readies_its_mod() {
        use crate::state::{Key, Mods, State, Target};
        let _turn = two_installed();
        let n = installed().iter().position(|m| m.id == "keytest").expect("installed");
        let sv = installed()[n].service();
        assert!(!crate::services::in_use().any(|s| s == sv), "with no key it is not searched");
        let mut s = State::new(None, |_| None, None, 48_000);
        s.press(Target::ModKey(n as u8), 0.0, 0.0);
        assert!(s.typing());
        s.name_buf.clear();
        s.type_text("ab12cd34");
        s.key(Key::Enter, Mods::default());
        assert!(s.naming.is_none() && s.naming_key.is_none());
        assert_eq!(installed()[n].user_key(), "ab12cd34");
        assert!(crate::services::in_use().any(|s| s == sv));
    }

    #[test]
    fn a_search_address_is_filled_in_and_encoded() {
        let cc = shipped(CC_MOD, CC_SERVICE);
        let (url, _) =
            cc.build(&cc.search, &[("query", "drum & bass"), ("offset", "20"), ("limit", "20")], &Value::Null);
        assert!(url.starts_with("https://ccmixter.org/api/query?"), "{url}");
        assert!(url.contains("search=drum%20%26%20bass") && url.contains("offset=20"), "{url}");
    }

    #[test]
    fn a_header_takes_a_value_from_the_looked_up_song() {
        let cc = shipped(CC_MOD, CC_SERVICE);
        let item: Value = serde_json::from_str::<Value>(CC_ANSWER).unwrap()[0].clone();
        let (_, headers) = cc.build(&Ask { headers: cc.fetch.headers.clone(), ..Ask::default() }, &[], &item);
        assert_eq!(headers, [("referer".to_owned(), "https://ccmixter.org/files/snowflake/46164".to_owned())]);
    }

    #[test]
    fn addresses_off_its_hosts_or_not_https_are_refused() {
        let off = CC_SERVICE.replace("url = https://ccmixter.org/api/query", "url = https://elsewhere.example/q");
        assert!(with(CC_MOD, &off).unwrap_err().contains("search.url"));
        let plain = CC_SERVICE.replace("https://ccmixter.org/api/query", "http://ccmixter.org/api/query");
        assert!(with(CC_MOD, &plain).is_err());
        let templated = CC_SERVICE.replace("https://ccmixter.org/api/query", "https://{query}.ccmixter.org/q");
        assert!(with(CC_MOD, &templated).is_err());
        let cc = shipped(CC_MOD, CC_SERVICE);
        let refused = cc.ask("https://evil.example/song.mp3", &[], TIMEOUT, |_| Ok(()));
        assert!(refused.unwrap_err().contains("off its hosts"));
        assert!(cc.ask("https://ccmixter.org.evil.example/", &[], TIMEOUT, |_| Ok(())).is_err());
    }

    #[test]
    fn unknown_keys_kinds_and_newer_apps_are_refused() {
        assert!(with(CC_MOD, &format!("{CC_SERVICE}\n[run]\ncommand = rm\n")).unwrap_err().contains("run.command"));
        assert!(with(&CC_MOD.replace("kind = service", "kind = skin"), CC_SERVICE).is_err());
        assert!(with(&CC_MOD.replace("min_app = 0.1.0", "min_app = 99.0"), CC_SERVICE).unwrap_err().contains("update"));
        assert!(with(&CC_MOD.replace("hosts = ccmixter.org", "hosts = *.org"), CC_SERVICE).is_err());
        let cookie = CC_SERVICE.replace("[hit]", "header.cookie = x\n[hit]");
        assert!(with(CC_MOD, &cookie).is_err());
    }

    #[test]
    fn an_oversize_mod_or_answer_is_refused() {
        let big = format!("{CC_SERVICE}\n# {}\n", "x".repeat(40 << 10));
        assert!(with(CC_MOD, &big).is_err());
        assert!(capped(&mut std::io::repeat(b' ').take(ANSWER + 1)).is_err());
        assert!(capped(&mut std::io::repeat(b' ').take(ANSWER)).is_ok());
        let part = std::env::temp_dir().join(format!("djsmod-cap-{}.part", std::process::id()));
        assert!(copy(&mut std::io::repeat(0).take(SONG + 1), &part, &|| true).is_err() && !part.exists());
    }

    #[test]
    fn ids_that_could_name_another_file_are_never_used() {
        let cc = shipped(CC_MOD, CC_SERVICE);
        assert!(cc.fetch("../../etc/passwd", Path::new("."), &|| true).is_err());
        let v: Value = serde_json::json!({"upload_id": "../x", "upload_name": "Song"});
        assert!(cc.hit(&v).is_none());
    }

    #[test]
    fn lengths_read_as_the_mod_says_they_are_written() {
        assert_eq!((seconds("3:13", "clock"), seconds("1:02:03", "clock"), seconds("214", "")), (193, 3723, 214));
        assert_eq!((seconds("214500", "ms"), seconds("", "clock")), (215, 0));
    }

    #[test]
    fn a_mod_installs_loads_and_is_removed() {
        let _turn = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
        crate::services::start(&std::env::temp_dir().join("djsmod-hidden.txt"));
        let root = std::env::temp_dir().join(format!("djsmod-install-{}", std::process::id()));
        let bytes = pack(CC_MOD.as_bytes(), CC_SERVICE.as_bytes());
        let taken = super::super::route::take(&root, "ccmixter.djsmod", "", &bytes).expect("it installs");
        assert_eq!(taken.kept, [root.join("mods/ccmixter.djsmod")]);
        load(&root.join("mods"));
        assert!(installed().iter().any(|m| m.id == "ccmixter"));
        remove("ccmixter").unwrap();
        assert!(!root.join("mods/ccmixter.djsmod").exists() && installed().iter().all(|m| m.id != "ccmixter"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_hidden_mod_service_sends_no_request() {
        let _turn = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
        crate::services::start(&std::env::temp_dir().join("djsmod-hidden.txt"));
        let mut cc = shipped(CC_MOD, CC_SERVICE);
        cc.id = "hidden-probe".into();
        assert!(sugar_net::gate::add(sugar_net::gate::Hosts { key: cc.key(), hosts: cc.hosts.clone() }));
        crate::services::set_mod_hidden(&cc.key(), true);
        assert!(!cc.ready());
        assert!(cc.search("summer", 0).is_err());
        let fresh = std::env::temp_dir().join(format!("djsmod-unfetched-{}", std::process::id()));
        assert!(cc.fetch("46164", &fresh, &|| true).is_err());
        assert_eq!(sugar_net::gate::counted(&cc.key()).0, 0);
        crate::services::set_mod_hidden(&cc.key(), false);
    }

    #[test]
    #[ignore = "network: talks to ccmixter.org"]
    fn live_the_ccmixter_mod_searches_and_downloads_a_whole_song() {
        let cc = shipped(CC_MOD, CC_SERVICE);
        let hits = cc.search("summer", 0).unwrap();
        assert!(hits.len() > 3, "{hits:?}");
        let dir = std::env::temp_dir().join("djsmod-live");
        let file = cc.fetch(&hits[0].id, &dir, &|| true).unwrap();
        assert!(std::fs::metadata(&file).unwrap().len() > 500_000);
        assert!(std::fs::read_to_string(file.with_extension("licence.txt")).unwrap().contains("creativecommons.org"));
    }

    #[test]
    fn the_site_copy_is_the_shipped_files_packed() {
        let packed = pack(CC_MOD.as_bytes(), CC_SERVICE.as_bytes());
        let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/mods/plugins/ccmixter.djsmod");
        if std::env::var_os("DJSUGAR_WRITE_MODS").is_some() {
            std::fs::write(&site, &packed).unwrap();
        }
        assert_eq!(std::fs::read(&site).expect("site/mods/plugins/ccmixter.djsmod"), packed);
        assert!(packed.len() < 50 << 10);
    }
}
