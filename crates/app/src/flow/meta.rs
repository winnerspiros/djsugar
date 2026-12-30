//! What the catalogues say of a song, for Flow: genre and style tags with how much each is believed and who said
//! it, the recording code, year and the catalogue's tempo. TIDAL while signed in, then Deezer, MusicBrainz,
//! Wikidata and iTunes, all free; a few small asks a song, off the UI thread, kept on disk so each is asked once.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// MusicBrainz and Wikidata turn away callers without a way to reach them.
const AGENT: &str = "DJSugar/0.1 (https://github.com/winnerspiros/djsugar; winnerspiros@users.noreply.github.com)";
/// A catalogue's song is the same recording when its length is this close, in seconds.
const NEAR: f64 = 3.0;

/// Who said a tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Tidal,
    Deezer,
    MusicBrainz,
    Wikidata,
    Itunes,
    AcousticBrainz,
    /// Measured from the song's catalogue preview (Deezer's or Apple Music's).
    Preview,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Tidal => "tidal",
            Source::Deezer => "deezer",
            Source::MusicBrainz => "musicbrainz",
            Source::Wikidata => "wikidata",
            Source::Itunes => "itunes",
            Source::AcousticBrainz => "acousticbrainz",
            Source::Preview => "preview",
        }
    }

    fn parse(s: &str) -> Option<Source> {
        [
            Source::Tidal,
            Source::Deezer,
            Source::MusicBrainz,
            Source::Wikidata,
            Source::Itunes,
            Source::AcousticBrainz,
            Source::Preview,
        ]
        .into_iter()
        .find(|k| k.name() == s)
    }
}

/// A genre or style word, 0 to 1 believed, and every source that said it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub name: String,
    pub confidence: f32,
    pub sources: Vec<Source>,
}

/// What was said of one song, merged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub isrc: String,
    /// The first release's year, 0 where none said.
    pub year: u16,
    /// The catalogues' tempo, [`vote`] over `tempos`: settles a grid's metric level; 0 where none said.
    pub bpm: f64,
    /// Each source's tempo for the song, in the order asked.
    pub tempos: Vec<(Source, f64)>,
    /// TIDAL's key as a DJ writes it, empty where not said.
    pub key: String,
    /// The artist's country, ISO 3166 two letters, empty where not said.
    pub country: String,
    /// Most believed first.
    pub tags: Vec<Tag>,
}

/// One source's word before the merge, weighed by how near the song it was said (track, album or artist).
#[derive(Clone, Debug, PartialEq)]
struct Said {
    word: String,
    weight: f32,
    from: Source,
}

const TRACK: f32 = 0.9;
const ALBUM: f32 = 0.65;
const ARTIST: f32 = 0.5;

/// Words that say only that it is music from somewhere: kept only where nothing finer was said.
const CATCH_ALL: [&str; 6] = ["worldwide", "world", "international", "world music", "music", "other"];

/// A tag as one vocabulary spells it: lower case, accents dropped, "&" as "and".
fn word(s: &str) -> String {
    let fold = |c: char| match c {
        'à' | 'á' | 'â' | 'ä' | 'ã' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        c => c,
    };
    let s: String = s.trim().to_lowercase().chars().map(fold).collect();
    s.replace(" & ", " and ").replace('/', " / ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words merged by the research's rules: a word several sources agree on gains, a catch-all counts only
/// where it is all there is, track words outweigh album and artist ones (set in each word's weight).
fn merge(said: &[Said]) -> Vec<Tag> {
    let mut tags: Vec<Tag> = Vec::new();
    for s in said {
        let name = word(&s.word);
        if name.is_empty() {
            continue;
        }
        match tags.iter_mut().find(|t| t.name == name) {
            Some(t) => {
                t.confidence = 1.0 - (1.0 - t.confidence) * (1.0 - s.weight);
                if !t.sources.contains(&s.from) {
                    t.sources.push(s.from);
                }
            }
            None => tags.push(Tag { name, confidence: s.weight, sources: vec![s.from] }),
        }
    }
    let fine = tags.iter().any(|t| !CATCH_ALL.contains(&t.name.as_str()));
    if fine {
        tags.retain(|t| !CATCH_ALL.contains(&t.name.as_str()));
    }
    // Said by one source alone it is believed less than where another agrees.
    for t in &mut tags {
        if t.sources.len() == 1 {
            t.confidence *= 0.8;
        }
    }
    tags.sort_by(|a, b| b.confidence.total_cmp(&a.confidence).then_with(|| a.name.cmp(&b.name)));
    tags
}

fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn get(url: &str) -> Option<Value> {
    let (body, _) =
        sugar_net::http::get_if(url, None, &[("User-Agent", AGENT), ("Accept", "application/json")]).ok()??;
    serde_json::from_str(&body).ok()
}

/// MusicBrainz serves one ask a second from each caller.
fn musicbrainz(path: &str) -> Option<Value> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(t) = *last {
            std::thread::sleep(Duration::from_millis(1100).saturating_sub(t.elapsed()));
        }
        *last = Some(Instant::now());
    }
    get(&format!("https://musicbrainz.org/ws/2/{path}"))
}

/// The year a date as the catalogues write it ("2014-12-16") starts with.
fn year(s: &str) -> u16 {
    s.get(..4).and_then(|y| y.parse().ok()).filter(|y| (1900..2100).contains(y)).unwrap_or(0)
}

/// The earliest of the years said, 0 left out: a re-release only makes a song look newer.
fn earliest(a: u16, b: u16) -> u16 {
    match (a, b) {
        (0, y) | (y, 0) => y,
        (a, b) => a.min(b),
    }
}

/// What is asked about: the song as the library names it.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub artist: String,
    pub title: String,
    pub seconds: f64,
    /// Known already (a TIDAL or Deezer row), else empty.
    pub isrc: String,
    /// The tempo measured from the song's preview, 0 none yet.
    pub measured: f64,
}

#[derive(Default)]
struct Found {
    meta: Meta,
    said: Vec<Said>,
}

/// Deezer's search row tempo for the song, voted where its track row said none.
fn deezer_row_tempo(row: Option<f32>, f: &mut Found) {
    let had = f.meta.tempos.iter().any(|t| t.0 == Source::Deezer);
    if let Some(b) = row.map(f64::from).filter(|b| !had && (40.0..=300.0).contains(b)) {
        f.meta.tempos.push((Source::Deezer, b));
    }
}

/// `m` with the preview's measured tempo in its vote, last so a catalogue wins a tie; kept files are not rewritten.
fn with_measured(mut m: Meta, measured: f64) -> Meta {
    if (40.0..=300.0).contains(&measured) && !m.tempos.iter().any(|t| t.0 == Source::Preview) {
        m.tempos.push((Source::Preview, measured));
        m.bpm = vote(&m.tempos);
    }
    m
}

/// Deezer's track row: its code, tempo, date, and the album's genres.
fn deezer_track(t: &Value, f: &mut Found) {
    let text = |k: &str| t[k].as_str().unwrap_or_default();
    if f.meta.isrc.is_empty() {
        f.meta.isrc = text("isrc").to_owned();
    }
    if let Some(b) = t["bpm"].as_f64().filter(|b| (40.0..=300.0).contains(b)) {
        f.meta.tempos.push((Source::Deezer, b));
    }
    f.meta.year = earliest(f.meta.year, year(text("release_date")));
}

fn deezer_genres(album: &Value, f: &mut Found) {
    for g in album["genres"]["data"].as_array().into_iter().flatten() {
        if let Some(n) = g["name"].as_str() {
            f.said.push(Said { word: n.to_owned(), weight: ALBUM, from: Source::Deezer });
        }
    }
}

fn deezer_find(ask: &Ask, isrc: &str) -> Option<Value> {
    if !isrc.is_empty() {
        return get(&format!("https://api.deezer.com/track/isrc:{}", pct(isrc))).filter(|t| t["error"].is_null());
    }
    let q = pct(&format!("{} {}", ask.artist, ask.title));
    let hits = get(&format!("https://api.deezer.com/search?q={q}&limit=5"))?;
    let near = |h: &&Value| ask.seconds <= 0.0 || (h["duration"].as_f64().unwrap_or(0.0) - ask.seconds).abs() <= NEAR;
    let id = hits["data"].as_array()?.iter().find(near)?["id"].as_u64()?;
    get(&format!("https://api.deezer.com/track/{id}")).filter(|t| t["error"].is_null())
}

fn deezer(ask: &Ask, f: &mut Found) {
    let Some(t) = deezer_find(ask, &f.meta.isrc) else { return };
    deezer_track(&t, f);
    // The open catalogue says 0 for most songs: the tempo its search rows gave, where one came.
    let row = t["id"].as_u64().and_then(|id| sugar_net::deezer::tempo_of(&id.to_string()));
    deezer_row_tempo(row, f);
    if let Some(album) = t["album"]["id"].as_u64().and_then(|id| get(&format!("https://api.deezer.com/album/{id}"))) {
        deezer_genres(&album, f);
    }
}

/// A MusicBrainz entity's genres (curated) and its tags (anyone's, so believed less), weighed by its count.
fn mb_words(v: &Value, weight: f32, f: &mut Found) {
    for (k, w) in [("genres", weight), ("tags", weight * 0.6)] {
        for g in v[k].as_array().into_iter().flatten() {
            let votes = g["count"].as_f64().unwrap_or(1.0).max(1.0) as f32;
            if let Some(n) = g["name"].as_str() {
                let w = w * (0.6 + 0.4 * (votes / 5.0).min(1.0));
                f.said.push(Said { word: n.to_owned(), weight: w, from: Source::MusicBrainz });
            }
        }
    }
}

fn mb_recording(rec: &Value, f: &mut Found) -> Option<String> {
    mb_words(rec, TRACK, f);
    f.meta.year = earliest(f.meta.year, year(rec["first-release-date"].as_str().unwrap_or_default()));
    rec["artist-credit"][0]["artist"]["id"].as_str().map(str::to_owned)
}

fn mb_artist(a: &Value, f: &mut Found) {
    mb_words(a, ARTIST, f);
    if f.meta.country.is_empty() {
        f.meta.country = a["country"].as_str().unwrap_or_default().to_owned();
    }
}

fn mb(ask: &Ask, f: &mut Found) {
    let id = if f.meta.isrc.is_empty() {
        None
    } else {
        musicbrainz(&format!("isrc/{}?fmt=json", pct(&f.meta.isrc)))
            .and_then(|v| v["recordings"][0]["id"].as_str().map(str::to_owned))
    };
    let id = id.or_else(|| {
        let q = pct(&format!(r#"recording:"{}" AND artist:"{}""#, ask.title, ask.artist));
        let v = musicbrainz(&format!("recording?query={q}&limit=3&fmt=json"))?;
        let near = |r: &&Value| {
            let ms = r["length"].as_f64().unwrap_or(0.0);
            ask.seconds <= 0.0 || ms <= 0.0 || (ms / 1000.0 - ask.seconds).abs() <= NEAR
        };
        v["recordings"].as_array()?.iter().find(near)?["id"].as_str().map(str::to_owned)
    });
    let Some(id) = id else { return };
    acousticbrainz(&id, f);
    let Some(rec) = musicbrainz(&format!("recording/{id}?inc=genres+tags+artist-credits&fmt=json")) else { return };
    if let Some(a) = mb_recording(&rec, f).and_then(|a| musicbrainz(&format!("artist/{a}?inc=genres+tags&fmt=json"))) {
        mb_artist(&a, f);
    }
}

/// AcousticBrainz's measured tempo of MusicBrainz recording `id` (free, no key; kept read-only).
fn acousticbrainz(id: &str, f: &mut Found) {
    let url = format!("https://acousticbrainz.org/api/v1/low-level?recording_ids={id}&features=rhythm.bpm");
    if let Some(b) = get(&url).and_then(|v| acousticbrainz_bpm(&v, id)) {
        f.meta.tempos.push((Source::AcousticBrainz, b));
    }
}

fn acousticbrainz_bpm(v: &Value, id: &str) -> Option<f64> {
    v[id]["0"]["rhythm"]["bpm"].as_f64().filter(|b| (40.0..=300.0).contains(b))
}

/// Sources this near count as agreeing on a tempo.
const AGREE: f64 = 0.04;

/// The tempo the most sources agree on (within 4%), their median; ties go to the source asked first (TIDAL).
pub fn vote(tempos: &[(Source, f64)]) -> f64 {
    let with = |x: f64| {
        let mut v: Vec<f64> = tempos.iter().map(|t| t.1).filter(|y| (y / x - 1.0).abs() <= AGREE).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let best = tempos.iter().map(|t| with(t.1)).fold(Vec::new(), |a, b| if b.len() > a.len() { b } else { a });
    match best.len() {
        0 => 0.0,
        n if n % 2 == 1 => best[n / 2],
        n => (best[n / 2 - 1] + best[n / 2]) / 2.0,
    }
}

/// The artist's genres (P136) as Wikidata's English labels.
fn wikidata(ask: &Ask, f: &mut Found) {
    let name = ask.artist.replace(['"', '\\'], "");
    let q = format!(
        r#"SELECT ?l WHERE {{ ?a rdfs:label "{name}"@en; wdt:P136 ?g. ?g rdfs:label ?l. FILTER(lang(?l)="en") }} LIMIT 8"#
    );
    let Some(v) = get(&format!("https://query.wikidata.org/sparql?format=json&query={}", pct(&q))) else { return };
    wikidata_words(&v, f);
}

fn wikidata_words(v: &Value, f: &mut Found) {
    for b in v["results"]["bindings"].as_array().into_iter().flatten() {
        if let Some(l) = b["l"]["value"].as_str() {
            let l = l.strip_suffix(" music").unwrap_or(l);
            f.said.push(Said { word: l.to_owned(), weight: ARTIST * 0.9, from: Source::Wikidata });
        }
    }
}

/// iTunes's one genre a track, left out for a mixed or remixed version the library's song is not.
fn itunes_words(v: &Value, ask: &Ask, f: &mut Found) {
    let version = |s: &str| ["mix", "remix", "edit", "version"].iter().any(|w| s.to_lowercase().contains(w));
    let near = |r: &&Value| {
        let s = r["trackTimeMillis"].as_f64().unwrap_or(0.0) / 1000.0;
        ask.seconds <= 0.0 || (s - ask.seconds).abs() <= NEAR
    };
    let Some(r) = v["results"].as_array().and_then(|r| r.iter().find(near)) else { return };
    let name = r["trackName"].as_str().unwrap_or_default();
    if version(name) && !version(&ask.title) {
        return;
    }
    if let Some(g) = r["primaryGenreName"].as_str() {
        f.said.push(Said { word: g.to_owned(), weight: TRACK * 0.6, from: Source::Itunes });
    }
    f.meta.year = earliest(f.meta.year, year(r["releaseDate"].as_str().unwrap_or_default()));
}

fn itunes(ask: &Ask, f: &mut Found) {
    let q = pct(&format!("{} {}", ask.artist, ask.title));
    if let Some(v) = get(&format!("https://itunes.apple.com/search?term={q}&entity=song&limit=5")) {
        itunes_words(&v, ask, f);
    }
}

/// TIDAL's code, tempo and key for the song, while signed in (`tidal` is the kept sign-in).
fn tidal(ask: &Ask, kept: &str, f: &mut Found) {
    let account = sugar_net::tidal::Account::default();
    account.restore(kept);
    if !account.signed_in() {
        return;
    }
    let want = sugar_net::Hit {
        id: String::new(),
        title: ask.title.clone(),
        artist: ask.artist.clone(),
        seconds: ask.seconds as u32,
        art: String::new(),
        isrc: None,
    };
    let Ok((hits, _)) = account.search(&format!("{} {}", ask.artist, ask.title), None) else { return };
    let Some(about) = crate::spotify::closest(&hits, &want).and_then(|h| account.about(&h.id).ok()) else { return };
    f.meta.isrc.clone_from(&about.isrc);
    if (40.0..=300.0).contains(&about.bpm) {
        f.meta.tempos.push((Source::Tidal, about.bpm));
    }
    f.meta.key = about.key;
}

/// Everything said of `ask`, from the cache in `dir` where it was asked before. Blocks: call off the UI thread.
pub fn fetch(ask: &Ask, dir: &Path, tidal_kept: Option<&str>) -> Meta {
    let file = cached(dir, ask);
    // A file kept before each source's tempo was is asked again: the vote may find one now.
    let kept = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok());
    if let Some(m) = kept.filter(|v| v["tempos"].is_array()).as_ref().and_then(from_json) {
        crate::small_cache::touch(&file);
        return with_measured(m, ask.measured);
    }
    let mut f = Found::default();
    f.meta.isrc.clone_from(&ask.isrc);
    use crate::hub::Service;
    // A hidden service is not asked; what is found without it is not kept, so showing it again asks it.
    let shown = crate::services::shown;
    if let Some(kept) = tidal_kept.filter(|_| shown(Service::Tidal)) {
        tidal(ask, kept, &mut f);
    }
    if shown(Service::Deezer) {
        deezer(ask, &mut f);
    }
    mb(ask, &mut f);
    wikidata(ask, &mut f);
    if shown(Service::AppleMusic) {
        itunes(ask, &mut f);
    }
    f.meta.tags = merge(&f.said);
    f.meta.bpm = vote(&f.meta.tempos);
    if [Service::Tidal, Service::Deezer, Service::AppleMusic].into_iter().all(shown) {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(&file, to_json(&f.meta).to_string());
    }
    crate::small_cache::trim_soon();
    with_measured(f.meta, ask.measured)
}

/// The cache file for a song, by its folded artist and title.
fn cached(dir: &Path, ask: &Ask) -> PathBuf {
    let key = format!("{}|{}", word(&ask.artist), word(&ask.title));
    let h = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    dir.join(format!("{h:016x}.json"))
}

fn to_json(m: &Meta) -> Value {
    let tags: Vec<Value> = m
        .tags
        .iter()
        .map(|t| json!({"name": t.name, "confidence": t.confidence, "sources": t.sources.iter().map(|s| s.name()).collect::<Vec<_>>()}))
        .collect();
    let tempos: Vec<Value> = m.tempos.iter().map(|(s, b)| json!([s.name(), b])).collect();
    json!({"isrc": m.isrc, "year": m.year, "bpm": m.bpm, "tempos": tempos, "key": m.key, "country": m.country, "tags": tags})
}

fn from_json(v: &Value) -> Option<Meta> {
    let text = |k: &str| v[k].as_str().map(str::to_owned);
    let tag = |t: &Value| {
        let sources = t["sources"].as_array()?.iter().filter_map(|s| Source::parse(s.as_str()?)).collect();
        Some(Tag { name: t["name"].as_str()?.to_owned(), confidence: t["confidence"].as_f64()? as f32, sources })
    };
    Some(Meta {
        isrc: text("isrc")?,
        year: v["year"].as_u64().map_or(0, |y| y as u16),
        bpm: v["bpm"].as_f64().unwrap_or(0.0),
        tempos: v["tempos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| Some((Source::parse(t[0].as_str()?)?, t[1].as_f64()?)))
            .collect(),
        key: text("key").unwrap_or_default(),
        country: text("country").unwrap_or_default(),
        tags: v["tags"].as_array()?.iter().filter_map(tag).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(w: &str, weight: f32, from: Source) -> Said {
        Said { word: w.into(), weight, from }
    }

    #[test]
    fn agreeing_sources_beat_a_catch_all() {
        let tags = merge(&[
            said("Laïko", ARTIST, Source::Wikidata),
            said("laiko", ARTIST, Source::MusicBrainz),
            said("Worldwide", TRACK * 0.6, Source::Itunes),
            said("Pop", ALBUM, Source::Deezer),
        ]);
        assert_eq!(tags.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["laiko", "pop"]);
        assert_eq!(tags[0].sources, [Source::Wikidata, Source::MusicBrainz]);
        assert!(merge(&[said("Worldwide", 0.5, Source::Itunes)])[0].name == "worldwide");
    }

    #[test]
    fn reads_each_catalogue() {
        let mut f = Found::default();
        deezer_track(&json!({"isrc": "GRS010800016", "bpm": 189.7, "release_date": "2014-12-16"}), &mut f);
        deezer_genres(&json!({"genres": {"data": [{"name": "Rap/Hip Hop"}]}}), &mut f);
        wikidata_words(&json!({"results": {"bindings": [{"l": {"value": "pop music"}}]}}), &mut f);
        let ask = Ask { title: "Ypervoles".into(), seconds: 167.0, ..Ask::default() };
        let it = json!({"results": [{"trackName": "Ypervoles (Mixed)", "trackTimeMillis": 167000, "primaryGenreName": "Dance"}]});
        itunes_words(&it, &ask, &mut f);
        let rec = json!({"first-release-date": "2009", "genres": [{"name": "laiko", "count": 5}], "artist-credit": [{"artist": {"id": "x"}}]});
        assert_eq!(mb_recording(&rec, &mut f).as_deref(), Some("x"));
        let words: Vec<&str> = f.said.iter().map(|s| s.word.as_str()).collect();
        assert_eq!(words, ["Rap/Hip Hop", "pop", "laiko"]);
        assert_eq!((f.meta.isrc.as_str(), f.meta.year), ("GRS010800016", 2009));
        assert_eq!(word("Rap/Hip Hop"), "rap / hip hop");
        let ab = json!({"m": {"0": {"rhythm": {"bpm": 128.3}}}});
        assert_eq!((acousticbrainz_bpm(&ab, "m"), acousticbrainz_bpm(&ab, "n")), (Some(128.3), None));
        assert_eq!(f.meta.tempos, [(Source::Deezer, 189.7)]);
    }

    /// Deezer's search row tempo and the preview's measured one take part in the vote, never twice.
    #[test]
    fn the_row_and_preview_tempos_vote_too() {
        let mut f = Found::default();
        deezer_row_tempo(Some(128.0), &mut f);
        deezer_row_tempo(Some(64.0), &mut f);
        assert_eq!(f.meta.tempos, [(Source::Deezer, 128.0)]);
        let m = with_measured(
            Meta { tempos: vec![(Source::Tidal, 93.0), (Source::Deezer, 140.0)], ..Meta::default() },
            140.4,
        );
        assert_eq!(m.tempos.last(), Some(&(Source::Preview, 140.4)));
        assert!((m.bpm - 140.2).abs() < 1e-9, "the preview breaks the tie: {}", m.bpm);
        assert_eq!(with_measured(m.clone(), 90.0).tempos.len(), 3);
        assert_eq!(with_measured(Meta::default(), 0.0).bpm, 0.0);
        assert_eq!(Source::parse("preview"), Some(Source::Preview));
    }

    /// Songs TIDAL never had: the tempo is what most other sources agree on, and none is no tempo.
    #[test]
    fn the_tempo_is_the_sources_vote() {
        use Source::*;
        assert_eq!(vote(&[]), 0.0);
        assert_eq!(vote(&[(Deezer, 100.0)]), 100.0);
        assert_eq!(vote(&[(Tidal, 140.0), (Deezer, 70.0)]), 140.0, "a tie goes to the first asked");
        assert_eq!(vote(&[(Tidal, 93.3), (Deezer, 140.0), (AcousticBrainz, 139.8)]), 139.9, "two outvote one");
        assert_eq!(vote(&[(Deezer, 99.0), (AcousticBrainz, 101.0), (Tidal, 100.0)]), 100.0, "the median");
    }

    #[test]
    fn keeps_on_disk() {
        let m = Meta {
            isrc: "X".into(),
            year: 2001,
            bpm: 140.0,
            tempos: vec![(Source::Deezer, 140.0), (Source::AcousticBrainz, 139.6)],
            tags: vec![Tag { name: "house".into(), confidence: 0.5, sources: vec![Source::Deezer] }],
            ..Meta::default()
        };
        assert_eq!(from_json(&to_json(&m)), Some(m));
    }
}
