//! The catalogues of Deezer and Apple Music, no account needed: they name tracks, their makers, lengths and
//! covers. Neither gives a DJ the sound, so a track is played from its match elsewhere.

use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, read};
use crate::soundcloud::encode;
use crate::{Error, Hit, Result};

const TIMEOUT: Duration = Duration::from_secs(15);
const PAGE: usize = 25;

#[derive(Debug, Default)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub more: Option<String>,
}

/// Which catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Deezer,
    Apple,
}

fn get(url: &str) -> Result<Value> {
    let (status, body) = read(agent().get(url).config().timeout_global(Some(TIMEOUT)).build().call())?;
    if status >= 400 {
        return Err(Error::Status(status));
    }
    serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON"))
}

/// A page of tracks matching `query`; `more` is how many were already given.
pub fn search(which: Which, query: &str, more: Option<&str>) -> Result<Page> {
    let from: usize = more.and_then(|m| m.parse().ok()).unwrap_or(0);
    let (hits, got): (Vec<Hit>, usize) = match which {
        Which::Deezer => {
            let v = get(&format!("https://api.deezer.com/search?q={}&index={from}&limit={PAGE}", encode(query)))?;
            let all = v["data"].as_array().cloned().unwrap_or_default();
            (all.iter().filter_map(deezer).collect(), all.len())
        }
        Which::Apple => {
            let v = get(&format!(
                "https://itunes.apple.com/search?term={}&media=music&entity=song&limit={PAGE}&offset={from}",
                encode(query)
            ))?;
            let all = v["results"].as_array().cloned().unwrap_or_default();
            (all.iter().filter_map(apple).collect(), all.len())
        }
    };
    Ok(Page { hits, more: (got >= PAGE).then(|| (from + got).to_string()) })
}

/// The same picture as large as its host will make it: Apple and Deezer scale theirs on asking, Google's by size.
pub fn larger(url: &str) -> String {
    if url.contains("mzstatic.com") {
        return url.replace("600x600", "1200x1200").replace("250x250", "1200x1200").replace("100x100", "1200x1200");
    }
    if url.contains("dzcdn.net") {
        return url.replace("/500x500-", "/1000x1000-").replace("/250x250-", "/1000x1000-");
    }
    if (url.contains("googleusercontent.com") || url.contains("ggpht.com"))
        && let Some(at) = url.rfind('=')
    {
        return format!("{}=w1200-h1200-l90-rj", &url[..at]);
    }
    url.to_owned()
}

/// Large covers of `title` by `artist` from Deezer and Apple, for a song whose own picture is small or missing:
/// only those whose song and artist both match, so a stranger's record is not shown.
pub fn covers(artist: &str, title: &str) -> Vec<String> {
    let q = format!("{artist} {title}");
    let (a, t) = (artist.to_lowercase(), title.to_lowercase());
    let core = t.split(['(', '[', '-']).next().unwrap_or(&t).trim().to_owned();
    let fits = |ta: &str, tt: &str| {
        let (ta, tt) = (ta.to_lowercase(), tt.to_lowercase());
        !core.is_empty() && tt.contains(&core) && (a.contains(&ta) || ta.contains(&a) || a.is_empty())
    };
    let mut out = Vec::new();
    if let Ok(v) = get(&format!("https://api.deezer.com/search?q={}&limit=5", encode(&q))) {
        for s in v["data"].as_array().into_iter().flatten() {
            if fits(s["artist"]["name"].as_str().unwrap_or_default(), s["title"].as_str().unwrap_or_default())
                && let Some(u) = s["album"]["cover_xl"].as_str()
            {
                out.push(u.to_owned());
                break;
            }
        }
    }
    if let Ok(v) = get(&format!("https://itunes.apple.com/search?term={}&media=music&entity=song&limit=5", encode(&q)))
    {
        for s in v["results"].as_array().into_iter().flatten() {
            if fits(s["artistName"].as_str().unwrap_or_default(), s["trackName"].as_str().unwrap_or_default())
                && let Some(u) = s["artworkUrl100"].as_str()
            {
                out.push(u.replace("100x100", "1200x1200"));
                break;
            }
        }
    }
    out
}

/// Somebody who makes music, as Deezer knows them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub art: String,
    /// How many follow them there; nothing when a list does not say.
    pub fans: u32,
}

/// A record an artist put out, as Deezer knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Album {
    pub id: String,
    pub title: String,
    pub art: String,
    /// When it came out, as `yyyy-mm-dd`.
    pub date: String,
    /// Whether it is a single or an EP rather than an album.
    pub single: bool,
}

fn album(a: &Value) -> Option<Album> {
    Some(Album {
        id: a["id"].as_u64()?.to_string(),
        title: a["title"].as_str()?.to_owned(),
        art: a["cover_big"].as_str().unwrap_or_default().to_owned(),
        date: a["release_date"].as_str().unwrap_or_default().to_owned(),
        single: matches!(a["record_type"].as_str(), Some("single" | "ep")),
    })
}

fn artist(a: &Value) -> Option<Artist> {
    Some(Artist {
        id: a["id"].as_u64()?.to_string(),
        name: a["name"].as_str()?.to_owned(),
        // With no picture of them Deezer gives a grey head, told by the empty name in its address.
        art: a["picture_big"].as_str().filter(|u| !u.contains("/artist//")).unwrap_or_default().to_owned(),
        fans: a["nb_fan"].as_u64().unwrap_or(0) as u32,
    })
}

fn listed<T>(v: &Value, one: fn(&Value) -> Option<T>) -> Vec<T> {
    v["data"].as_array().map(|all| all.iter().filter_map(one).collect()).unwrap_or_default()
}

/// What is played most right now: the songs, and those who are.
pub fn chart() -> Result<(Vec<Hit>, Vec<Artist>)> {
    let v = get("https://api.deezer.com/chart/0?limit=24")?;
    Ok((listed(&v["tracks"], deezer), listed(&v["artists"], artist)))
}

/// What is played most where the phone is, by Apple Music's count there: the country's name, its songs most
/// played, and those of them out lately (the last 60 days), the newest first.
pub fn local_chart() -> Result<(String, Vec<Hit>, Vec<Hit>)> {
    // Deezer says where a request comes from.
    let here = get("https://api.deezer.com/infos")?;
    let code = here["country_iso"].as_str().unwrap_or("US").to_lowercase();
    let name = here["country"].as_str().unwrap_or_default().to_owned();
    let v = get(&format!("https://rss.marketingtools.apple.com/api/v2/{code}/music/most-played/100/songs.json"))?;
    let all = v["feed"]["results"].as_array().cloned().unwrap_or_default();
    let today = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
    let mut top = Vec::new();
    let mut new: Vec<(u64, Hit)> = Vec::new();
    for t in &all {
        let Some(hit) = feed_song(t) else { continue };
        if let Some(day) = t["releaseDate"].as_str().and_then(day_of)
            && today.saturating_sub(day) <= NEW_DAYS
        {
            new.push((day, hit.clone()));
        }
        top.push(hit);
    }
    new.sort_by_key(|n| std::cmp::Reverse(n.0));
    top.truncate(30);
    Ok((name, top, new.into_iter().map(|(_, h)| h).take(30).collect()))
}

/// How recent a song is to count as new.
const NEW_DAYS: u64 = 60;

fn feed_song(t: &Value) -> Option<Hit> {
    Some(Hit {
        id: t["id"].as_str()?.to_owned(),
        title: t["name"].as_str()?.to_owned(),
        artist: t["artistName"].as_str().unwrap_or_default().to_owned(),
        seconds: 0,
        art: t["artworkUrl100"].as_str().unwrap_or_default().replace("100x100", "600x600"),
    })
}

/// The days since 1970 of a `yyyy-mm-dd` date.
fn day_of(date: &str) -> Option<u64> {
    let mut it = date.get(..10)?.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    // Days from civil, counting years from March so the leap day falls last.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    u64::try_from(era * 146_097 + doe - 719_468).ok()
}

/// The artists `query` names, the likeliest first.
pub fn artists(query: &str) -> Result<Vec<Artist>> {
    let found = listed(&get(&format!("https://api.deezer.com/search/artist?q={}&limit=40", encode(query)))?, artist);
    Ok(named(found, query))
}

/// Those of `found` that `query` names, the ones it names whole first: Deezer answers "stan" with whoever sang a
/// song called so, and those are not who was asked for.
fn named(found: Vec<Artist>, query: &str) -> Vec<Artist> {
    let asked = query.trim().to_lowercase();
    let words = |name: &str| asked.split_whitespace().all(|w| name.contains(w));
    let mut kept: Vec<(bool, Artist)> = Vec::new();
    for a in found {
        let name = a.name.to_lowercase();
        if words(&name) {
            kept.push((name != asked, a));
        }
    }
    // Stable: among the whole and among the rest, Deezer's own order, the most heard first.
    kept.sort_by_key(|k| k.0);
    kept.into_iter().map(|k| k.1).take(8).collect()
}

/// An artist's own page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtistPage {
    pub who: Artist,
    /// Their songs most played.
    pub top: Vec<Hit>,
    /// What they put out, the newest first.
    pub albums: Vec<Album>,
    /// The artists their listeners also hear.
    pub near: Vec<Artist>,
}

/// An artist by their number, and all on their page.
pub fn artist_page(id: &str) -> Result<ArtistPage> {
    let who = artist(&get(&format!("https://api.deezer.com/artist/{id}"))?).ok_or(Error::Parse("no artist"))?;
    let mut top = listed(&get(&format!("https://api.deezer.com/artist/{id}/top?limit=20"))?, deezer);
    // Some have no chart of their own, audiobooks among them: then whatever is filed under their name.
    if top.is_empty() {
        top = search(Which::Deezer, &format!("artist:\"{}\"", who.name), None)?.hits;
        // That search is loose, and finds songs by anyone whose name is near theirs.
        let name = who.name.to_lowercase();
        top.retain(|h| h.artist.to_lowercase() == name);
        top.truncate(20);
    }
    // Without a picture of them, their newest record's cover stands for it.
    let faceless = who.art.is_empty();
    let near = listed(&get(&format!("https://api.deezer.com/artist/{id}/related?limit=20"))?, artist);
    let mut albums = listed(&get(&format!("https://api.deezer.com/artist/{id}/albums?limit=100"))?, album);
    albums.sort_by(|a, b| b.date.cmp(&a.date));
    albums.dedup_by(|a, b| a.title.eq_ignore_ascii_case(&b.title) && a.single == b.single);
    let mut who = who;
    if faceless {
        who.art = albums
            .iter()
            .map(|a| &a.art)
            .chain(top.iter().map(|h| &h.art))
            .find(|a| !a.is_empty())
            .cloned()
            .unwrap_or_default();
    }
    Ok(ArtistPage { who, top, albums, near })
}

/// The songs on an album, in order, each with the album's cover `art`.
pub fn album_songs(id: &str, art: &str) -> Result<Vec<Hit>> {
    let mut songs = listed(&get(&format!("https://api.deezer.com/album/{id}/tracks?limit=200"))?, deezer);
    for s in &mut songs {
        if s.art.is_empty() {
            s.art = art.to_owned();
        }
    }
    Ok(songs)
}

fn deezer(t: &Value) -> Option<Hit> {
    Some(Hit {
        id: t["id"].as_u64()?.to_string(),
        title: t["title"].as_str()?.to_owned(),
        artist: t["artist"]["name"].as_str().unwrap_or_default().to_owned(),
        seconds: t["duration"].as_u64().unwrap_or(0) as u32,
        art: t["album"]["cover_big"].as_str().unwrap_or_default().to_owned(),
    })
}

fn apple(t: &Value) -> Option<Hit> {
    Some(Hit {
        id: t["trackId"].as_u64()?.to_string(),
        title: t["trackName"].as_str()?.to_owned(),
        artist: t["artistName"].as_str().unwrap_or_default().to_owned(),
        seconds: (t["trackTimeMillis"].as_u64().unwrap_or(0) / 1000) as u32,
        // The cover comes at 100 px; the same address names larger ones.
        art: t["artworkUrl100"].as_str().unwrap_or_default().replace("100x100", "600x600"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_artist_search_keeps_only_those_named() {
        let who = |name: &str| Artist { name: name.into(), ..Artist::default() };
        let found = ["Eminem", "Dido", "Alexandra Stan", "Stan Getz", "Stan", "STAN"].map(who).to_vec();
        let names: Vec<String> = named(found, " stan ").into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["Stan", "STAN", "Alexandra Stan", "Stan Getz"]);
        let grey =
            json!({"id": 1, "name": "N", "picture_big": "https://cdn-images.dzcdn.net/images/artist//500x500.jpg"});
        assert_eq!(artist(&grey).map(|a| a.art), Some(String::new()));
    }

    #[test]
    fn pictures_are_asked_for_large() {
        assert_eq!(larger("https://is1.mzstatic.com/a/600x600bb.jpg"), "https://is1.mzstatic.com/a/1200x1200bb.jpg");
        assert_eq!(
            larger("https://e-cdns-images.dzcdn.net/i/c/500x500-0.jpg"),
            "https://e-cdns-images.dzcdn.net/i/c/1000x1000-0.jpg"
        );
        assert_eq!(
            larger("https://lh3.googleusercontent.com/x=w120-h120-l90-rj"),
            "https://lh3.googleusercontent.com/x=w1200-h1200-l90-rj"
        );
        assert_eq!(larger("https://i.ytimg.com/vi/a/mqdefault.jpg"), "https://i.ytimg.com/vi/a/mqdefault.jpg");
    }

    #[test]
    fn dates_count_days_from_1970() {
        assert_eq!(day_of("1970-01-01"), Some(0));
        assert_eq!(day_of("2000-03-01"), Some(11_017));
        assert_eq!(day_of("2026-11-13"), Some(20_770));
        assert_eq!(day_of("soon"), None);
    }

    #[test]
    fn reads_tracks() {
        let d = json!({"id": 7, "title": "T", "duration": 200, "artist": {"name": "A"}, "album": {"cover_big": "u"}});
        assert_eq!(deezer(&d).map(|h| (h.id, h.seconds)), Some(("7".into(), 200)));
        let a = json!({"trackId": 9, "trackName": "T", "artistName": "A", "trackTimeMillis": 201500,
            "artworkUrl100": "https://x/100x100bb.jpg"});
        let h = apple(&a).unwrap();
        assert_eq!((h.seconds, h.art.as_str()), (201, "https://x/600x600bb.jpg"));
        assert_eq!(apple(&json!({})), None);
    }

    #[test]
    #[ignore = "network: talks to Deezer and Apple"]
    fn live_search() {
        for which in [Which::Deezer, Which::Apple] {
            assert!(!search(which, "mazonakis ores mikres", None).unwrap().hits.is_empty());
        }
    }
}
