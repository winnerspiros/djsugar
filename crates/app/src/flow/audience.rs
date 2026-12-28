//! Flow's audience: what the owner's country plays now (charts of several services, fetched once a day and kept
//! small), how well the owner and a crowd know a song, how singable and how hype a song is, and the set's state.
//! All of it reaches the planner and the mix scorer as features whose weights are learned, not as rules.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::lyrics::{Index, Role};
use super::structure::{Label, Structure};

const AGENT: &str = "DJSugar/0.1 (https://github.com/winnerspiros/djsugar; winnerspiros@users.noreply.github.com)";
/// Days of charts kept, for how a song rose and peaked; a chart's weight halves over [`HALF_LIFE`] days.
const KEEP_DAYS: u32 = 90;
const HALF_LIFE: f32 = 7.0;
/// Charts older than this count for nothing: a phone long without a connection plays as if none were known.
const STALE_DAYS: u32 = 7;

/// A song's audience features: its trend in the country, how fast it rises, its best place, how widely it is known,
/// how well the owner knows it, how well a crowd would, its throwback value, how singable, how early its hook
/// comes and how hype its form is; each 0 to 1 (rising -1 to 1).
pub const A: usize = 10;
pub type Crowd = [f32; A];
pub const TREND: usize = 0;
pub const RISING: usize = 1;
pub const PEAK: usize = 2;
pub const KNOWN: usize = 3;
pub const OWNER: usize = 4;
pub const FAMOUS: usize = 5;
pub const THROWBACK: usize = 6;
pub const SING: usize = 7;
pub const HOOK: usize = 8;
pub const HYPE: usize = 9;

/// The set's state, see [`state`].
pub const Z: usize = 6;

fn today() -> u32 {
    (SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86_400) as u32
}

fn dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("flow-trends"))
}

/// Artist and title as charts and the library may both write them: lower case, letters and digits only, the
/// first artist alone, the title without what follows a bracket or " - ".
pub fn norm(artist: &str, title: &str) -> String {
    let first = artist.split([',', '&', ';', '/']).next().unwrap_or("").split(" feat").next().unwrap_or("");
    let title = title.split(['(', '[']).next().unwrap_or("").split(" - ").next().unwrap_or("");
    let fold = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    format!("{}|{}", fold(first), fold(title))
}

// ---- Countries ----

/// The country picked for trends, two letters, or None for the device's own.
pub fn chosen_country() -> Option<String> {
    let t = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("trend_country")).ok())?;
    let t = t.trim().to_lowercase();
    (t.len() == 2).then_some(t)
}

/// Picks the trend country (None: the device's own); the next pick fetches its charts.
pub fn choose_country(code: Option<&str>) {
    let Some(d) = crate::store::dir() else { return };
    let _ = match code {
        Some(c) => std::fs::write(d.join("trend_country"), c),
        None => std::fs::remove_file(d.join("trend_country")),
    };
    if let Some(t) = dir() {
        let _ = std::fs::remove_file(t.join("fetched"));
    }
}

/// Every country the platform knows, as (two letters, English name), sorted by name.
pub fn countries() -> &'static [(String, String)] {
    static ALL: OnceLock<Vec<(String, String)>> = OnceLock::new();
    ALL.get_or_init(|| {
        #[cfg(target_os = "android")]
        let codes = crate::android::countries();
        #[cfg(not(target_os = "android"))]
        let codes: Vec<String> = iso_codes()
            .and_then(|v| {
                v["3166-1"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|c| c["alpha_2"].as_str().map(str::to_lowercase)).collect())
            })
            .unwrap_or_default();
        let mut all: Vec<(String, String)> = codes
            .into_iter()
            .map(|c| {
                let n = country_name(&c);
                (c.to_lowercase(), n)
            })
            .collect();
        all.sort_by(|a, b| a.1.cmp(&b.1));
        all
    })
}

#[cfg(not(target_os = "android"))]
fn iso_codes() -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string("/usr/share/iso-codes/json/iso_3166-1.json").ok()?).ok()
}

/// The trend country: the one picked, else the device's own (its locale), else where its connection is, as
/// Deezer sees it.
pub fn country() -> String {
    static GOT: OnceLock<String> = OnceLock::new();
    if let Some(c) = chosen_country() {
        return c;
    }
    GOT.get_or_init(|| {
        let local = locale_country();
        if local.len() == 2 {
            return local;
        }
        get("https://api.deezer.com/infos")
            .and_then(|v| v["country_iso"].as_str().map(str::to_lowercase))
            .unwrap_or_default()
    })
    .clone()
}

/// The device's own country as its locale says, without asking the network; empty where it names none.
pub fn device_country() -> String {
    locale_country()
}

fn locale_country() -> String {
    #[cfg(target_os = "android")]
    let raw = crate::android::locale_country();
    #[cfg(not(target_os = "android"))]
    let raw = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok()).unwrap_or_default();
    // "el_GR.UTF-8", "en-US" or a bare "GR".
    let code = raw.split('.').next().unwrap_or("").rsplit(['_', '-']).next().unwrap_or("");
    if code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) { code.to_lowercase() } else { String::new() }
}

/// The country's English name, for services asked by name; the code where the platform has no names.
pub fn country_name(code: &str) -> String {
    #[cfg(target_os = "android")]
    let name = crate::android::country_name(code);
    #[cfg(not(target_os = "android"))]
    let name = iso_codes()
        .and_then(|v| {
            v["3166-1"]
                .as_array()?
                .iter()
                .find(|c| c["alpha_2"].as_str().is_some_and(|a| a.eq_ignore_ascii_case(code)))
                .and_then(|c| c["common_name"].as_str().or(c["name"].as_str()).map(str::to_string))
        })
        .unwrap_or_default();
    if name.is_empty() { code.to_uppercase() } else { name }
}

// ---- Sources ----

/// One chart row: its place (1 first) and the song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub pos: u16,
    pub isrc: String,
    pub artist: String,
    pub title: String,
}

/// A chart service: asked for a country (code and name), it answers with charts, each with the region it is of
/// ("global" where the country has none), or nothing; it never fails louder than a line in the log.
pub trait Source: Send {
    fn name(&self) -> &'static str;
    /// How far its places are believed, 0 to 1.
    fn trust(&self) -> f32;
    fn charts(&self, code: &str, country: &str) -> Vec<(String, Vec<Row>)>;
}

fn get(url: &str) -> Option<Value> {
    serde_json::from_str(&text(url)?).ok()
}

fn text(url: &str) -> Option<String> {
    let (body, _) = sugar_net::http::get_if(url, None, &[("User-Agent", AGENT)]).ok()??;
    Some(body)
}

fn pct(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A chart of one country, or the global one with a word in the log when the country has none.
fn or_global(source: &str, code: &str, local: Vec<Row>, global: impl FnOnce() -> Vec<Row>) -> Vec<(String, Vec<Row>)> {
    if !local.is_empty() {
        return vec![(code.to_string(), local)];
    }
    crate::log::note(&format!("flow trends: {source} has no chart for {code:?}, its global one stands in"));
    let g = global();
    if g.is_empty() { Vec::new() } else { vec![("global".into(), g)] }
}

/// Deezer: its chart (the caller's country, from the phone's own connection) and its editorial `"Top <country>"`
/// playlist, found by searching; "Top Worldwide" where there is none.
struct Deezer;

fn deezer_rows(v: &Value) -> Vec<Row> {
    let list = v["data"].as_array().or(v["tracks"]["data"].as_array()).map_or(&[][..], Vec::as_slice);
    list.iter()
        .enumerate()
        .map(|(i, t)| Row {
            pos: i as u16 + 1,
            isrc: t["isrc"].as_str().unwrap_or("").into(),
            artist: t["artist"]["name"].as_str().unwrap_or("").into(),
            title: t["title"].as_str().unwrap_or("").into(),
        })
        .filter(|r| !r.title.is_empty())
        .collect()
}

fn deezer_top(name: &str) -> Vec<Row> {
    let want = format!("top {}", name.to_lowercase());
    let Some(found) = get(&format!("https://api.deezer.com/search/playlist?q={}&limit=10", pct(&want))) else {
        return Vec::new();
    };
    let id = found["data"].as_array().into_iter().flatten().find_map(|p| {
        let t = p["title"].as_str()?.to_lowercase();
        if t == want { p["id"].as_u64() } else { None }
    });
    id.and_then(|id| get(&format!("https://api.deezer.com/playlist/{id}/tracks?limit=100")))
        .map(|v| deezer_rows(&v))
        .unwrap_or_default()
}

impl Source for Deezer {
    fn name(&self) -> &'static str {
        "deezer"
    }
    fn trust(&self) -> f32 {
        0.8
    }
    fn charts(&self, code: &str, country: &str) -> Vec<(String, Vec<Row>)> {
        let mut out = or_global("deezer", code, deezer_top(country), || deezer_top("worldwide"));
        if let Some(v) = get("https://api.deezer.com/chart/0/tracks?limit=100") {
            out.push((code.to_string(), deezer_rows(&v)));
        }
        out
    }
}

/// Apple Music's most played per country (any ISO code), and the iTunes store's older feed for the rest.
struct Apple;

fn apple_rows(v: &Value) -> Vec<Row> {
    let list = v["feed"]["results"].as_array().map_or(&[][..], Vec::as_slice);
    list.iter()
        .enumerate()
        .map(|(i, t)| Row {
            pos: i as u16 + 1,
            isrc: String::new(),
            artist: t["artistName"].as_str().unwrap_or("").into(),
            title: t["name"].as_str().unwrap_or("").into(),
        })
        .collect()
}

fn itunes_rows(v: &Value) -> Vec<Row> {
    let list = v["feed"]["entry"].as_array().map_or(&[][..], Vec::as_slice);
    list.iter()
        .enumerate()
        .map(|(i, t)| Row {
            pos: i as u16 + 1,
            isrc: String::new(),
            artist: t["im:artist"]["label"].as_str().unwrap_or("").into(),
            title: t["im:name"]["label"].as_str().unwrap_or("").into(),
        })
        .collect()
}

impl Source for Apple {
    fn name(&self) -> &'static str {
        "apple"
    }
    fn trust(&self) -> f32 {
        0.7
    }
    fn charts(&self, code: &str, _: &str) -> Vec<(String, Vec<Row>)> {
        let feed = |cc: &str| {
            let v = get(&format!("https://rss.marketingtools.apple.com/api/v2/{cc}/music/most-played/100/songs.json"));
            let rows = v.map(|v| apple_rows(&v)).unwrap_or_default();
            if !rows.is_empty() {
                return rows;
            }
            get(&format!("https://itunes.apple.com/{cc}/rss/topsongs/limit=100/json"))
                .map(|v| itunes_rows(&v))
                .unwrap_or_default()
        };
        // Apple has no world chart: the US one stands in for it.
        or_global("apple", code, feed(code), || feed("us"))
    }
}

/// Kworb's daily Spotify and YouTube country charts: the login-free stand-in for both, any country it covers.
struct Kworb;

/// Rows of a Kworb table: `<td class="text mp"><div>` with "Artist - Title", the names maybe in links.
pub fn kworb_rows(html: &str) -> Vec<Row> {
    let strip = |s: &str| {
        let mut out = String::new();
        let mut tag = false;
        for c in s.chars() {
            match c {
                '<' => tag = true,
                '>' => tag = false,
                c if !tag => out.push(c),
                _ => {}
            }
        }
        out.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"")
    };
    html.split("<td class=\"text mp\">")
        .skip(1)
        .filter_map(|cell| {
            let whole = strip(cell.split("</td>").next()?);
            let (artist, title) = whole.split_once(" - ")?;
            Some((artist.trim().to_string(), title.split(" (w/").next()?.trim().to_string()))
        })
        .enumerate()
        .map(|(i, (artist, title))| Row { pos: i as u16 + 1, isrc: String::new(), artist, title })
        .collect()
}

impl Source for Kworb {
    fn name(&self) -> &'static str {
        "kworb"
    }
    fn trust(&self) -> f32 {
        0.9
    }
    fn charts(&self, code: &str, _: &str) -> Vec<(String, Vec<Row>)> {
        let page = |url: String| text(&url).map(|h| kworb_rows(&h)).unwrap_or_default();
        let mut out = or_global(
            "kworb spotify",
            code,
            page(format!("https://kworb.net/spotify/country/{code}_daily.html")),
            || page("https://kworb.net/spotify/country/global_daily.html".into()),
        );
        out.extend(or_global(
            "kworb youtube",
            code,
            page(format!("https://kworb.net/youtube/insights/{code}_daily.html")),
            || page("https://kworb.net/youtube/insights/global_daily.html".into()),
        ));
        out
    }
}

/// Last.fm's country chart, only with a key of the owner's (`DJSUGAR_LASTFM_KEY`).
struct LastFm(String);

impl Source for LastFm {
    fn name(&self) -> &'static str {
        "lastfm"
    }
    fn trust(&self) -> f32 {
        0.6
    }
    fn charts(&self, code: &str, country: &str) -> Vec<(String, Vec<Row>)> {
        let base = format!("https://ws.audioscrobbler.com/2.0/?api_key={}&format=json&limit=100", pct(&self.0));
        let rows = |v: Option<Value>| -> Vec<Row> {
            let v = v.unwrap_or_default();
            let list = v["tracks"]["track"].as_array().map_or(&[][..], Vec::as_slice);
            list.iter()
                .enumerate()
                .map(|(i, t)| Row {
                    pos: i as u16 + 1,
                    isrc: String::new(),
                    artist: t["artist"]["name"].as_str().unwrap_or("").into(),
                    title: t["name"].as_str().unwrap_or("").into(),
                })
                .collect()
        };
        let local = rows(get(&format!("{base}&method=geo.gettoptracks&country={}", pct(country))));
        or_global("lastfm", code, local, || rows(get(&format!("{base}&method=chart.gettoptracks"))))
    }
}

/// Playlists by a query or a place code, as (id, title).
pub type FindLists = Box<dyn Fn(&str) -> Vec<(String, String)> + Send>;
/// A playlist's rows by its id.
pub type ListRows = Box<dyn Fn(&str) -> Vec<Row> + Send>;

/// A signed-in service's playlists: found by searching `"<country> Top 50"`, "Viral", "Trending" and the like (and
/// its own charts page where it has one), kept where the title names the country and a chart; else the world's.
pub struct Lists {
    pub name: &'static str,
    pub trust: f32,
    /// The playlists a search finds, as (id, title).
    pub find: FindLists,
    /// A charts page by two-letter code ("zz" the world's), where the service has one.
    pub charts: Option<FindLists>,
    pub rows: ListRows,
}

/// Whether a playlist's title reads as a chart of `place`.
pub fn is_chart(title: &str, place: &str) -> bool {
    let t = title.to_lowercase();
    let chart = ["top", "viral", "trending", "chart", "hot 100", "hits"].iter().any(|w| t.contains(w));
    chart && !place.is_empty() && t.contains(&place.to_lowercase())
}

impl Lists {
    fn found(&self, code: &str, place: &str) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        if let Some(c) = &self.charts {
            // A charts page is the country's own: its playlists need not name it.
            ids.extend(c(code).into_iter().map(|(id, _)| id).take(3));
        }
        for q in ["Top 50", "Viral 50", "Top", "Trending"] {
            for (id, title) in (self.find)(&format!("{q} {place}")) {
                if is_chart(&title, place) && !ids.contains(&id) && ids.len() < 4 {
                    ids.push(id);
                }
            }
        }
        ids
    }
}

impl Source for Lists {
    fn name(&self) -> &'static str {
        self.name
    }
    fn trust(&self) -> f32 {
        self.trust
    }
    fn charts(&self, code: &str, country: &str) -> Vec<(String, Vec<Row>)> {
        let rows = |ids: Vec<String>| -> Vec<Row> {
            let mut out: Vec<Row> = Vec::new();
            for id in ids {
                out.extend((self.rows)(&id).into_iter().take(100));
            }
            out
        };
        let local = rows(self.found(code, country));
        or_global(self.name, code, local, || {
            let mut ids = self.found("zz", "global");
            if ids.is_empty() {
                ids = self.found("zz", "world");
            }
            rows(ids)
        })
    }
}

fn sources() -> Vec<Box<dyn Source>> {
    let mut s: Vec<Box<dyn Source>> = vec![Box::new(Deezer), Box::new(Apple), Box::new(Kworb)];
    if let Some(key) = std::env::var("DJSUGAR_LASTFM_KEY").ok().filter(|k| !k.is_empty()) {
        s.push(Box::new(LastFm(key)));
    }
    s
}

// ---- The kept charts ----

/// One kept chart row: its day, source, region and place.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    day: u32,
    source: String,
    region: String,
    pos: u16,
    trust: f32,
    isrc: String,
    song: String,
}

fn parse(line: &str) -> Option<Entry> {
    let mut f = line.split('\t');
    Some(Entry {
        day: f.next()?.parse().ok()?,
        source: f.next()?.into(),
        region: f.next()?.into(),
        pos: f.next()?.parse().ok()?,
        trust: f.next()?.parse().ok()?,
        isrc: f.next()?.into(),
        song: f.next()?.into(),
    })
}

fn line(e: &Entry) -> String {
    format!("{}\t{}\t{}\t{}\t{:.2}\t{}\t{}\n", e.day, e.source, e.region, e.pos, e.trust, e.isrc, e.song)
}

/// What the charts say of one song.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trend {
    /// Σ trust/√place, fading with a chart's age: the country's charts, and the world's.
    pub local: f32,
    pub global: f32,
    /// This week's trend against the week before, -1 to 1.
    pub rising: f32,
    /// Its best place, and on how many days it charted.
    pub peak: u16,
    pub days: u16,
}

#[derive(Debug, Default)]
pub struct Trends {
    by_isrc: HashMap<String, Trend>,
    by_song: HashMap<String, Trend>,
    /// The biggest local and global trends, to scale by.
    top: (f32, f32),
}

impl Trends {
    fn build(entries: &[Entry], now: u32) -> Self {
        let mut t = Trends::default();
        let mut weeks: HashMap<String, (f32, f32)> = HashMap::new();
        // Charts not fetched for a week are not believed at all.
        let newest = entries.iter().map(|e| e.day).max().unwrap_or(0);
        if newest + STALE_DAYS < now {
            return t;
        }
        for e in entries.iter().filter(|e| e.day + KEEP_DAYS >= now) {
            let age = now.saturating_sub(e.day) as f32;
            let w = e.trust / f32::from(e.pos.max(1)).sqrt();
            let fade = 0.5f32.powf(age / HALF_LIFE);
            for (map, key) in [(&mut t.by_isrc, &e.isrc), (&mut t.by_song, &e.song)] {
                if key.is_empty() {
                    continue;
                }
                let s = map.entry(key.clone()).or_default();
                if e.region == "global" {
                    s.global += w * fade
                } else {
                    s.local += w * fade
                };
                s.peak = if s.peak == 0 { e.pos } else { s.peak.min(e.pos) };
                s.days = s.days.saturating_add(1);
            }
            let wk = weeks.entry(e.song.clone()).or_default();
            if age < 7.0 {
                wk.0 += w;
            } else if age < 14.0 {
                wk.1 += w;
            }
        }
        for (song, (now_w, before)) in weeks {
            if let Some(s) = t.by_song.get_mut(&song) {
                s.rising = ((now_w - before) / (now_w + before).max(1e-3)).clamp(-1.0, 1.0);
            }
        }
        for s in t.by_song.values() {
            t.top = (t.top.0.max(s.local), t.top.1.max(s.global));
        }
        t
    }

    /// The song's trend, by its ISRC first.
    pub fn of(&self, isrc: &str, artist: &str, title: &str) -> Option<Trend> {
        let by_song = self.by_song.get(&norm(artist, title)).copied();
        let by_isrc = (!isrc.is_empty()).then(|| self.by_isrc.get(isrc).copied()).flatten();
        by_isrc.map(|i| Trend { rising: by_song.map_or(0.0, |s| s.rising), ..i }).or(by_song)
    }

    /// How high a trend stands in the country's charts, 0 to 1.
    pub fn local(&self, t: Trend) -> f32 {
        self.scaled(t).0.min(1.0)
    }

    fn scaled(&self, t: Trend) -> (f32, f32) {
        ((t.local / self.top.0.max(1e-3)).sqrt(), (t.global / self.top.1.max(1e-3)).sqrt())
    }
}

fn kept() -> Vec<Entry> {
    let text = dir().and_then(|d| std::fs::read_to_string(d.join("charts.tsv")).ok()).unwrap_or_default();
    text.lines().filter_map(parse).collect()
}

/// The charts as kept, read again after each fetch.
pub fn trends() -> std::sync::MutexGuard<'static, Trends> {
    static T: OnceLock<Mutex<Trends>> = OnceLock::new();
    let m = T.get_or_init(|| Mutex::new(Trends::build(&kept(), today())));
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Fetches today's charts once a day on a thread of its own: about half a megabyte, so mobile data is fine.
pub fn refresh_soon(signed: impl FnOnce() -> Vec<Box<dyn Source>>) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    let Some(dir) = dir() else { return };
    let stamp = dir.join("fetched");
    let fresh = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if fresh.is_some_and(|e| e.as_secs() < 86_400) || BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let signed = signed();
    let _ = std::thread::Builder::new().name("flow-trends".into()).spawn(move || {
        djsugar_engine::background::lower_priority();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(&stamp, b"");
        let code = country();
        let (day, name) = (today(), country_name(&code));
        let mut entries: Vec<Entry> = kept()
            .into_iter()
            .filter(|e| e.day + KEEP_DAYS >= day && e.day != day && (e.region == code || e.region == "global"))
            .collect();
        for s in sources().into_iter().chain(signed) {
            let charts = s.charts(&code, &name);
            let n: usize = charts.iter().map(|c| c.1.len()).sum();
            crate::log::note(&format!("flow trends: {} gave {n} rows for {code:?}", s.name()));
            for (region, rows) in charts {
                entries.extend(rows.into_iter().map(|r| Entry {
                    day,
                    source: s.name().into(),
                    region: region.clone(),
                    pos: r.pos,
                    trust: s.trust(),
                    isrc: r.isrc.replace('\t', ""),
                    song: norm(&r.artist, &r.title),
                }));
            }
        }
        let text: String = entries.iter().map(line).collect();
        let _ = std::fs::write(dir.join("charts.tsv"), text);
        *trends() = Trends::build(&entries, day);
        crate::small_cache::trim_soon();
        BUSY.store(false, Ordering::Relaxed);
    });
}

// ---- Song features ----

/// A song's sing-along, hook and hype numbers, read from its lyrics and form when it was on a deck and kept.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    pub sing: f32,
    pub hook: f32,
    pub hype: f32,
}

/// Sing-along-ability from the lyric index: how much of it is hook or refrain, how often lines come back, and how
/// short and plain its hook words are (after Pawley & Müllensiefen); and how early the first hook comes, 1 at once.
pub fn sing_along(index: &Index, length: f64) -> (f32, f32) {
    let lines = &index.lines;
    if lines.is_empty() {
        return (0.0, 0.0);
    }
    let hooks: Vec<_> = lines.iter().filter(|l| matches!(l.role, Role::Hook | Role::Refrain)).collect();
    let share = hooks.len() as f32 / lines.len() as f32;
    let repeats = lines.iter().map(|l| l.repeats as f32).sum::<f32>() / lines.len() as f32;
    let words: Vec<&str> = hooks.iter().flat_map(|l| l.text.split_whitespace()).collect();
    let plain = if words.is_empty() {
        0.0
    } else {
        words.iter().filter(|w| w.chars().count() <= 6).count() as f32 / words.len() as f32
    };
    let sing = (0.45 * share + 0.35 * (repeats / 4.0).min(1.0) + 0.2 * plain).clamp(0.0, 1.0);
    let first = hooks.first().map_or(length, |l| l.t0);
    let hook = if length > 0.0 { (1.0 - first / length).clamp(0.0, 1.0) as f32 } else { 0.0 };
    (sing, hook)
}

/// Hype potential from the form: the strongest build into a drop or chorus, and the chorus's own energy.
pub fn hype(st: &Structure) -> f32 {
    let s = &st.sections;
    let lift = s
        .windows(2)
        .filter(|w| {
            matches!(w[0].label, Label::Build | Label::Break) && matches!(w[1].label, Label::Drop | Label::Chorus)
        })
        .map(|w| (w[1].energy - w[0].energy).max(0.0) * ((w[0].to - w[0].from) as f32 / 16.0).min(1.0))
        .fold(0.0, f32::max);
    let peak =
        s.iter().filter(|x| matches!(x.label, Label::Drop | Label::Chorus)).map(|x| x.energy).fold(0.0, f32::max);
    (0.6 * (lift * 2.0).min(1.0) + 0.4 * peak).clamp(0.0, 1.0)
}

fn heard_file() -> Option<PathBuf> {
    dir().map(|d| d.join("songs.tsv"))
}

fn heard_all() -> &'static Mutex<HashMap<String, Heard>> {
    static H: OnceLock<Mutex<HashMap<String, Heard>>> = OnceLock::new();
    H.get_or_init(|| {
        let text = heard_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let map = text
            .lines()
            .filter_map(|l| {
                let mut f = l.split('\t');
                let key = f.next()?.to_string();
                let mut n = || f.next().and_then(|v| v.parse::<f32>().ok());
                Some((key, Heard { sing: n()?, hook: n()?, hype: n()? }))
            })
            .collect();
        Mutex::new(map)
    })
}

/// Keeps a song's sing-along and hype numbers, read when it was on a deck.
pub fn keep_heard(key: &str, h: Heard) {
    let Ok(mut all) = heard_all().lock() else { return };
    if all.get(key) == Some(&h) || key.contains(['\t', '\n']) {
        return;
    }
    all.insert(key.to_string(), h);
    let text: String = all.iter().map(|(k, h)| format!("{k}\t{:.3}\t{:.3}\t{:.3}\n", h.sing, h.hook, h.hype)).collect();
    if let Some(f) = heard_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, text);
    }
}

/// What is known of a song for the features, besides the charts.
#[derive(Clone, Copy, Debug, Default)]
pub struct Known<'a> {
    pub key: &'a str,
    pub isrc: &'a str,
    pub artist: &'a str,
    pub title: &'a str,
    /// The first release's year, 0 unknown.
    pub year: u16,
    pub plays: u32,
    pub skips: u32,
    /// Days since last heard.
    pub age: Option<f32>,
}

fn year_now() -> f32 {
    1970.0 + today() as f32 / 365.2425
}

/// A song's audience features, see [`A`].
pub fn crowd(t: &Trends, k: &Known) -> Crowd {
    let trend = t.of(k.isrc, k.artist, k.title).unwrap_or_default();
    let (local, global) = t.scaled(trend);
    let peak = if trend.peak == 0 { 0.0 } else { 1.0 / f32::from(trend.peak).sqrt() };
    // Known widely: on charts a long while, or at their top once.
    let known = (global.max(local) * 0.5 + (f32::from(trend.days) / 60.0).min(1.0) * 0.3 + peak * 0.2).min(1.0);
    let recent = k.age.map_or(0.0, |d| 0.5f32.powf(d / 60.0));
    let heard = k.plays as f32;
    let owner = ((heard.sqrt() / 4.0).min(1.0)
        * (0.5 + 0.5 * recent)
        * (1.0 - k.skips as f32 / (heard + k.skips as f32 + 1.0)))
        .clamp(0.0, 1.0);
    // Years since release, with the reminiscence bump: songs 10 to 30 years old are the throwbacks a crowd knows.
    let years = if k.year > 0 { (year_now() - f32::from(k.year)).max(0.0) } else { 0.0 };
    let bump = if k.year == 0 { 0.0 } else { (-((years - 18.0) / 10.0).powi(2)).exp() };
    let famous = (known.max(owner * 0.5) * (0.6 + 0.4 * bump.max(f32::from(u8::from(years < 3.0))))).min(1.0);
    let h = heard_all().lock().ok().and_then(|m| m.get(k.key).copied()).unwrap_or_default();
    [local, trend.rising, peak, known.max(global), owner, famous, bump * known.max(owner), h.sing, h.hook, h.hype]
}

// ---- The set's state ----

#[derive(Clone, Copy, Debug, Default)]
struct Room {
    energy: f32,
    tension: f32,
    /// Songs since the last anthem (a song widely known, played at a peak).
    since_anthem: f32,
    /// How the room answers, -1 to 1: skips and turning down against, songs kept, likes, replays and motion for.
    response: f32,
    motion: f32,
    began: u64,
    /// Songs since the last hype move.
    since_hype: f32,
    /// Party mode's room loudness, and how much of the app's own sound the mic hears back.
    loud: f32,
    leak: f32,
    /// The crowd's energy as the camera sees it, while it is watched.
    crowd: Option<f32>,
}

fn room() -> std::sync::MutexGuard<'static, Room> {
    static R: Mutex<Room> = Mutex::new(Room {
        energy: 0.5,
        tension: 0.0,
        since_anthem: 0.0,
        response: 0.0,
        motion: 0.0,
        began: 0,
        since_hype: 9.0,
        loud: 0.0,
        leak: 0.0,
        crowd: None,
    });
    R.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A song began in the set: tension builds while the energy climbs without a big known song, which lets it go.
pub fn song_began(energy: f32, c: &Crowd) {
    let mut r = room();
    if r.began == 0 {
        r.began = secs();
    }
    let anthem = c[FAMOUS] > 0.7 && energy > 0.6;
    r.tension =
        if anthem { r.tension * 0.3 } else { (r.tension * 0.85 + (energy - r.energy).max(0.0) + 0.05).min(1.0) };
    r.since_anthem = if anthem { 0.0 } else { r.since_anthem + 1.0 };
    r.since_hype += 1.0;
    r.energy = energy;
}

/// The room answered: a skip -1, a song kept 0.3, a like 1, a replay 0.8, the volume up or down ±0.3.
pub fn answered(how: f32) {
    super::arc::answered(how);
    let mut r = room();
    r.response = (r.response * 0.8 + 0.2 * how).clamp(-1.0, 1.0);
}

/// A hype move was chosen for the coming mix.
pub fn hyped() {
    room().since_hype = 0.0;
}

/// How recent the last hype move is, 1 in this very song, fading over a few songs: a move used too often cheapens.
pub fn hype_recent() -> f32 {
    (-room().since_hype / 3.0).exp()
}

/// A volume move: a clear turn up or down (a tenth of the range from the last one counted) tells of the room.
pub fn volume(v: f32) {
    static LAST: Mutex<Option<f32>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else { return };
    let was = *last.get_or_insert(v);
    if (v - was).abs() >= 0.1 {
        *last = Some(v);
        drop(last);
        answered(if v > was { 0.3 } else { -0.3 });
    }
}

/// Party mode's room signals, asked each tick while it is on: the phone's motion, and with `mic` the room's
/// loudness less the app's own sound (`out`, the main output's level), each read on the device and kept as one
/// running number only.
pub fn sense(party: bool, mic: bool, out: f32) {
    super::arc::party(party);
    if !party {
        let mut r = room();
        (r.motion, r.loud) = (0.0, 0.0);
        #[cfg(target_os = "android")]
        crate::android::mic_level(false);
        return;
    }
    crate::tilt::lean(true);
    let (x, y) = crate::tilt::jolt();
    #[cfg(target_os = "android")]
    let heard = crate::android::mic_level(mic);
    #[cfg(not(target_os = "android"))]
    let heard = {
        let _ = mic;
        0.0f32
    };
    let mut r = room();
    r.motion = r.motion * 0.98 + 0.02 * (x.hypot(y) * 4.0).min(1.0);
    if heard > 0.0 {
        // The mic hears the app too: how much of its own level comes back follows the quietest ratio seen
        // (the room at its quietest), creeping up so a moved phone is followed; the rest is the room.
        if out > 0.02 {
            let ratio = heard / out;
            r.leak = if ratio < r.leak || r.leak == 0.0 { ratio } else { r.leak * 1.001 };
        }
        let room_only = (heard - r.leak * out).max(0.0);
        r.loud = r.loud * 0.97 + 0.03 * (room_only * 8.0).min(1.0);
    }
}

/// The crowd's energy from the camera, 0 to 1, or `None` once it is no longer watched.
pub fn seen(energy: Option<f32>) {
    room().crowd = energy;
}

#[cfg(test)]
pub fn sensed_crowd() -> Option<f32> {
    room().crowd
}

/// The room as sensed alone: party mode's motion and loudness, and the crowd the camera sees, 0 to 1.
pub fn sensed() -> f32 {
    let r = room();
    (r.motion + r.loud + r.crowd.unwrap_or(0.0)).min(1.0)
}

/// The set's state as the scorers weigh it: energy, tension, how long since an anthem, the room's response (with
/// party mode's motion), how late at night it is and how long the set has run.
pub fn state() -> [f32; Z] {
    let r = *room();
    let hour = ((secs() as i64 + crate::plays::local_offset()) % 86_400) as f32 / 3600.0;
    let hour = hour.rem_euclid(24.0);
    // 0 at noon, 1 at 2 in the morning.
    let night = (0.5 + 0.5 * (std::f32::consts::TAU * (hour - 14.0) / 24.0).cos()).clamp(0.0, 1.0);
    let run = if r.began == 0 { 0.0 } else { (secs().saturating_sub(r.began) as f32 / 14_400.0).min(1.0) };
    [
        r.energy,
        r.tension,
        (r.since_anthem / 6.0).min(1.0),
        (r.response + r.motion + r.loud + r.crowd.unwrap_or(0.0)).clamp(-1.0, 1.0),
        night,
        run,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fold_alike() {
        assert_eq!(norm("TOQUEL, FLY LO & Beyond", "MASSARI (Remix)"), norm("Toquel", "Massari"));
        assert_ne!(norm("A", "One"), norm("A", "Two"));
    }

    #[test]
    fn kworb_table_reads() {
        let html = r#"<tr><td>1</td><td class="text mp"><div><a href="x">TOQUEL</a> - <a href="y">MASSARI</a> (w/ <a>FLY LO</a>)</div></td></tr><tr><td class="text mp"><div>Giorgos Mazonakis - Ores Mikres</div></td>"#;
        let rows = kworb_rows(html);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].artist.as_str(), rows[0].title.as_str(), rows[0].pos), ("TOQUEL", "MASSARI", 1));
        assert_eq!(rows[1].title, "Ores Mikres");
    }

    #[test]
    fn trends_rise_and_fade() {
        let e = |day, pos| Entry {
            day,
            source: "kworb".into(),
            region: "gr".into(),
            pos,
            trust: 0.9,
            isrc: String::new(),
            song: norm("A", "Hit"),
        };
        let t = Trends::build(&[e(100, 50), e(108, 3), e(109, 1)], 110);
        let hit = t.of("", "A", "Hit").unwrap();
        assert!(hit.rising > 0.0 && hit.peak == 1 && hit.days == 3);
        assert!(t.of("", "B", "Other").is_none());
        let c = crowd(&t, &Known { artist: "A", title: "Hit", year: 2008, ..Known::default() });
        assert!(c[TREND] > 0.9 && c[THROWBACK] > 0.0);
    }

    #[test]
    fn tension_builds_and_an_anthem_lets_it_go() {
        let mut quiet = [0.0; A];
        song_began(0.5, &quiet);
        song_began(0.8, &quiet);
        let built = state()[1];
        assert!(built > 0.0);
        quiet[FAMOUS] = 0.9;
        song_began(0.9, &quiet);
        assert!(state()[1] < built && state()[2] == 0.0);
    }
}
