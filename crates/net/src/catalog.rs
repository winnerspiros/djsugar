//! The catalogues of Deezer and Apple Music, no account needed: they name tracks, their makers, lengths and
//! covers, and a playlist's link searched opens the list it names. Neither gives a DJ the sound, so a track is
//! played from its match elsewhere.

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

/// The number of the public playlist a searched Deezer link names, when the words are one.
fn deezer_playlist(query: &str) -> Option<String> {
    let rest = &query[query.find("deezer.com")? + "deezer.com".len()..];
    let rest = &rest[rest.find("/playlist/")? + "/playlist/".len()..];
    let id: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!id.is_empty()).then_some(id)
}

/// The shop and number of the public playlist a searched Apple Music link names, when the words are one.
fn apple_playlist(query: &str) -> Option<(String, String)> {
    let rest = &query[query.find("music.apple.com/")? + "music.apple.com/".len()..];
    let id = rest.split(['/', '?', '#']).find(|p| p.starts_with("pl."))?.to_owned();
    // A link that names no two-letter shop: the American one has every list.
    let first = rest.split('/').next().unwrap_or_default();
    let country = if first.len() == 2 && first.bytes().all(|b| b.is_ascii_alphabetic()) { first } else { "us" };
    Some((country.to_owned(), id))
}

/// A page of tracks matching `query`, or the playlist its words link to; `more` is how many were already given,
/// or for an Apple list the path of the next page.
pub fn search(which: Which, query: &str, more: Option<&str>) -> Result<Page> {
    let from: usize = more.and_then(|m| m.parse().ok()).unwrap_or(0);
    let (hits, got): (Vec<Hit>, usize) = match which {
        Which::Deezer => {
            let url = match deezer_playlist(query) {
                Some(id) => format!("https://api.deezer.com/playlist/{id}/tracks?index={from}&limit={PAGE}"),
                None => format!("https://api.deezer.com/search?q={}&index={from}&limit={PAGE}", encode(query)),
            };
            let v = get(&url)?;
            let all = v["data"].as_array().map_or(&[][..], Vec::as_slice);
            (all.iter().filter_map(deezer).collect(), all.len())
        }
        Which::Apple => {
            if let Some((country, id)) = apple_playlist(query) {
                let (hits, more) = crate::apple::public_playlist(&country, &id, more)?;
                return Ok(Page { hits, more });
            }
            let v = get(&format!(
                "https://itunes.apple.com/search?term={}&media=music&entity=song&limit={PAGE}&offset={from}",
                encode(query)
            ))?;
            let all = v["results"].as_array().map_or(&[][..], Vec::as_slice);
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
    /// Who made it, where a list of records by many says; an artist's own page does not.
    pub artist: String,
}

fn album(a: &Value) -> Option<Album> {
    Some(Album {
        id: a["id"].as_u64()?.to_string(),
        title: a["title"].as_str()?.to_owned(),
        art: a["cover_big"].as_str().unwrap_or_default().to_owned(),
        date: a["release_date"].as_str().unwrap_or_default().to_owned(),
        single: matches!(a["record_type"].as_str(), Some("single" | "ep")),
        artist: a["artist"]["name"].as_str().unwrap_or_default().to_owned(),
    })
}

fn artist(a: &Value) -> Option<Artist> {
    Some(Artist {
        id: a["id"].as_u64()?.to_string(),
        name: a["name"].as_str()?.to_owned(),
        // With no picture of them Deezer gives a grey head, told by the empty name in its address: then the
        // address names them for [`face`] to find one.
        art: match a["picture_big"].as_str().filter(|u| !u.contains("/artist//")) {
            Some(u) => u.to_owned(),
            None => format!("{FACE}{}", a["id"].as_u64()?),
        },
        fans: a["nb_fan"].as_u64().unwrap_or(0) as u32,
    })
}

/// The start of the picture address of an artist Deezer has no picture of; their number follows.
pub const FACE: &str = "deezer-face:";

/// A picture standing for an artist Deezer has none of, by their number: the cover of their most played song,
/// or else of their newest record, or else Apple's picture of them by their name. Theirs by number, so no
/// stranger's record is taken for them.
pub fn face(id: &str) -> Result<Option<String>> {
    let top = listed(&get(&format!("https://api.deezer.com/artist/{id}/top?limit=5"))?, deezer);
    if let Some(h) = top.into_iter().find(|h| !h.art.is_empty()) {
        return Ok(Some(h.art));
    }
    let albums = listed(&get(&format!("https://api.deezer.com/artist/{id}/albums?limit=5"))?, album);
    if let Some(a) = albums.into_iter().map(|a| a.art).find(|a| !a.is_empty()) {
        return Ok(Some(a));
    }
    let who = artist(&get(&format!("https://api.deezer.com/artist/{id}"))?).ok_or(Error::Parse("no artist"))?;
    crate::apple::face(&who.name)
}

fn listed<T>(v: &Value, one: fn(&Value) -> Option<T>) -> Vec<T> {
    v["data"].as_array().map(|all| all.iter().filter_map(one).collect()).unwrap_or_default()
}

/// What is played most: songs, and the records most played. A record with several songs among them stands for
/// those songs, so a new album takes one place and leaves the rest to other songs.
#[derive(Clone, Debug, Default)]
pub struct Chart {
    pub songs: Vec<Hit>,
    pub albums: Vec<Album>,
}

/// How many of a record's songs are played most before the record stands for them.
const FOLD: usize = 3;
/// How many songs and records a chart shows at most.
const SHOWN: usize = 30;

/// Leaves out the songs of records that have [`FOLD`] or more among `songs` (each with its record's ID) and are
/// among `albums`; those records come first among the albums, in the order their songs were played.
fn folded(songs: Vec<(String, Hit)>, mut albums: Vec<Album>) -> Chart {
    let mut full: Vec<&str> = Vec::new();
    for (id, _) in &songs {
        let many = songs.iter().filter(|s| s.0 == *id).count() >= FOLD;
        if many && !id.is_empty() && !full.contains(&id.as_str()) && albums.iter().any(|a| a.id == *id) {
            full.push(id);
        }
    }
    let place = |a: &Album| full.iter().position(|id| *id == a.id).unwrap_or(usize::MAX);
    albums.sort_by_key(place);
    let songs = songs.iter().filter(|s| !full.contains(&s.0.as_str())).map(|s| s.1.clone()).take(SHOWN).collect();
    albums.truncate(SHOWN);
    Chart { songs, albums }
}

/// What is played most right now: the songs and albums, and those who are.
pub fn chart() -> Result<(Chart, Vec<Artist>)> {
    let v = get("https://api.deezer.com/chart/0?limit=50")?;
    let tracks = v["tracks"]["data"].as_array().map_or(&[][..], Vec::as_slice);
    let songs = tracks.iter().filter_map(|t| Some((t["album"]["id"].as_u64()?.to_string(), deezer(t)?))).collect();
    let albums = listed(&v["albums"], album).into_iter().filter(|a| !a.single).collect();
    let mut artists = listed(&v["artists"], artist);
    artists.truncate(24);
    Ok((folded(songs, albums), artists))
}

/// What Apple Music has under a record's or a song's number in a country: its name, length and the rest.
fn looked_up(ids: &[&str], country: &str) -> Vec<Value> {
    let mut out = Vec::new();
    // A request names so many at most.
    for some in ids.chunks(150) {
        let url = format!("https://itunes.apple.com/lookup?id={}&country={country}&limit=200", some.join(","));
        if let Ok(v) = get(&url) {
            out.extend(v["results"].as_array().cloned().unwrap_or_default());
        }
    }
    out
}

/// What is played most where the phone is, by Apple Music's count there: the country's name, its songs and
/// albums most played, and those of the songs out lately (the last 60 days), the newest first.
pub fn local_chart() -> Result<(String, Chart, Vec<Hit>)> {
    // Deezer says where a request comes from.
    let here = get("https://api.deezer.com/infos")?;
    let code = here["country_iso"].as_str().unwrap_or("US").to_lowercase();
    let name = here["country"].as_str().unwrap_or_default().to_owned();
    let feed = |what: &str| -> Result<Vec<Value>> {
        let v = get(&format!("https://rss.marketingtools.apple.com/api/v2/{code}/music/most-played/{what}.json"))?;
        Ok(v["feed"]["results"].as_array().cloned().unwrap_or_default())
    };
    let all = feed("100/songs")?;
    // The feed says neither how long a song runs nor which record it is on; the catalogue does, for all at once.
    let ids: Vec<&str> = all.iter().filter_map(|t| t["id"].as_str()).collect();
    let known = looked_up(&ids, &code);
    let of = |id: &str| {
        let id: u64 = id.parse().ok()?;
        known.iter().find(|k| k["trackId"].as_u64() == Some(id))
    };
    let today = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
    let mut top = Vec::new();
    let mut new: Vec<(u64, Hit)> = Vec::new();
    for t in &all {
        let Some(mut hit) = feed_song(t) else { continue };
        let more = of(&hit.id);
        hit.seconds = more.map_or(0, |k| (k["trackTimeMillis"].as_u64().unwrap_or(0) / 1000) as u32);
        // A single is a record of one song, or of a song and its other takes: never one to stand for its songs.
        let record = more
            .filter(|k| k["trackCount"].as_u64().unwrap_or(0) > FOLD as u64)
            .and_then(|k| k["collectionId"].as_u64())
            .map(|n| format!("{APPLE}{code}:{n}"))
            .unwrap_or_default();
        if let Some(day) = t["releaseDate"].as_str().and_then(day_of)
            && today.saturating_sub(day) <= NEW_DAYS
        {
            new.push((day, hit.clone()));
        }
        top.push((record, hit));
    }
    new.sort_by_key(|n| std::cmp::Reverse(n.0));
    // The albums are a list of their own, and may fail to come without the songs failing.
    let albums = feed("50/albums").unwrap_or_default().iter().filter_map(|a| feed_album(a, &code)).collect();
    Ok((name, folded(top, albums), new.into_iter().map(|(_, h)| h).take(SHOWN).collect()))
}

/// How recent a song is to count as new.
const NEW_DAYS: u64 = 60;
/// What an Apple Music record's ID begins with, to tell it from one of Deezer's; the country whose shop has it
/// and its number there follow, as `apple:gr:123`.
const APPLE: &str = "apple:";

fn feed_song(t: &Value) -> Option<Hit> {
    Some(Hit {
        id: t["id"].as_str()?.to_owned(),
        title: t["name"].as_str()?.to_owned(),
        artist: t["artistName"].as_str().unwrap_or_default().to_owned(),
        seconds: 0,
        art: t["artworkUrl100"].as_str().unwrap_or_default().replace("100x100", "600x600"),
        isrc: None,
    })
}

fn feed_album(a: &Value, country: &str) -> Option<Album> {
    let title = a["name"].as_str()?;
    // Apple lists a single as a record of its own, named for it.
    if title.ends_with(" - Single") {
        return None;
    }
    Some(Album {
        id: format!("{APPLE}{country}:{}", a["id"].as_str()?),
        title: title.trim_end_matches(" - EP").to_owned(),
        art: a["artworkUrl100"].as_str().unwrap_or_default().replace("100x100", "600x600"),
        date: a["releaseDate"].as_str().unwrap_or_default().to_owned(),
        single: false,
        artist: a["artistName"].as_str().unwrap_or_default().to_owned(),
    })
}

/// Whether a record is one of Apple Music's, whose songs are got as that service's.
pub fn of_apple(album: &str) -> bool {
    album.starts_with(APPLE)
}

/// Songs for a listener who plays `artists` (the most played first): what Deezer plays after each of them, dealt
/// out in turn, no more than two by anyone.
pub fn picks(artists: &[String], want: usize) -> Vec<Hit> {
    let mut each: Vec<std::vec::IntoIter<Hit>> = Vec::new();
    for name in artists {
        let found = get(&format!("https://api.deezer.com/search/artist?q={}&limit=3", encode(name)));
        let all = found.map(|v| listed(&v, artist)).unwrap_or_default();
        let who = all.iter().find(|a| a.name.eq_ignore_ascii_case(name)).or(all.first());
        let Some(who) = who else { continue };
        let radio = get(&format!("https://api.deezer.com/artist/{}/radio?limit=40", who.id));
        each.push(radio.map(|v| listed(&v, deezer)).unwrap_or_default().into_iter());
    }
    let mut out: Vec<Hit> = Vec::new();
    loop {
        let before = out.len();
        for hits in &mut each {
            let fresh = hits.find(|h| {
                let by = out.iter().filter(|o| o.artist.eq_ignore_ascii_case(&h.artist)).count();
                by < 2 && !out.iter().any(|o| o.id == h.id || o.title.eq_ignore_ascii_case(&h.title))
            });
            out.extend(fresh);
        }
        if out.len() == before || out.len() >= want {
            break;
        }
    }
    out.truncate(want);
    out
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

/// The albums `query` names, the likeliest first.
pub fn albums(query: &str) -> Result<Vec<Album>> {
    Ok(listed(&get(&format!("https://api.deezer.com/search/album?q={}&limit=12", encode(query)))?, album))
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
    let faceless = who.art.starts_with(FACE);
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
            .or_else(|| crate::apple::face(&who.name).ok().flatten())
            .unwrap_or_default();
    }
    Ok(ArtistPage { who, top, albums, near })
}

/// The songs on an album, in order, each with the album's cover `art`.
pub fn album_songs(id: &str, art: &str) -> Result<Vec<Hit>> {
    let mut songs = match id.strip_prefix(APPLE) {
        Some(id) => {
            let (country, id) = id.split_once(':').ok_or(Error::Parse("no country"))?;
            let v = get(&format!("https://itunes.apple.com/lookup?id={id}&entity=song&country={country}&limit=200"))?;
            let all = v["results"].as_array().map_or(&[][..], Vec::as_slice);
            all.iter().filter(|t| t["wrapperType"].as_str() == Some("track")).filter_map(apple).collect()
        }
        None => listed(&get(&format!("https://api.deezer.com/album/{id}/tracks?limit=200"))?, deezer),
    };
    for s in &mut songs {
        if s.art.is_empty() {
            s.art = art.to_owned();
        }
    }
    Ok(songs)
}

/// The recording code of a song, from Deezer's catalogue: the track `deezer` names when it is one of Deezer's,
/// else the one by that artist and title that runs as long, to 3 s. None where Deezer has none.
pub fn isrc(deezer: Option<&str>, artist: &str, title: &str, seconds: u32) -> Option<String> {
    let id = match deezer {
        Some(id) => id.to_owned(),
        None => {
            let q = format!("artist:\"{artist}\" track:\"{title}\"");
            let v = get(&format!("https://api.deezer.com/search?q={}&limit=10", encode(&q))).ok()?;
            let near = |t: &&Value| t["duration"].as_u64().is_some_and(|d| d.abs_diff(u64::from(seconds)) <= 3);
            v["data"].as_array()?.iter().find(near)?["id"].as_u64()?.to_string()
        }
    };
    let v = get(&format!("https://api.deezer.com/track/{id}")).ok()?;
    v["isrc"].as_str().filter(|i| !i.is_empty()).map(str::to_owned)
}

fn deezer(t: &Value) -> Option<Hit> {
    if let Some(id) = t["id"].as_u64() {
        crate::deezer::note_tempo(&id.to_string(), t["bpm"].as_f64().unwrap_or(0.0));
    }
    Some(Hit {
        id: t["id"].as_u64()?.to_string(),
        title: t["title"].as_str()?.to_owned(),
        artist: t["artist"]["name"].as_str().unwrap_or_default().to_owned(),
        seconds: t["duration"].as_u64().unwrap_or(0) as u32,
        art: t["album"]["cover_big"].as_str().unwrap_or_default().to_owned(),
        isrc: crate::code(t["isrc"].as_str()),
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
        isrc: None,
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
        assert_eq!(
            artist(&grey).map(|a| a.art).as_deref(),
            Some("deezer-face:1"),
            "a grey head is looked for by number"
        );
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
    fn a_record_with_many_songs_played_stands_for_them() {
        let song = |id: &str, of: &str| (of.to_owned(), Hit { id: id.into(), ..Hit::default() });
        let record = |id: &str| Album { id: id.into(), ..Album::default() };
        let songs = vec![song("1", "a"), song("2", "b"), song("3", "a"), song("4", ""), song("5", "a"), song("6", "c")];
        let songs = songs.into_iter().chain([song("7", "c"), song("8", "c")]).collect();
        // "c" has three songs too, but is not among the albums: its songs stay.
        let chart = folded(songs, vec![record("b"), record("a")]);
        assert_eq!(chart.songs.iter().map(|h| &*h.id).collect::<Vec<_>>(), ["2", "4", "6", "7", "8"]);
        assert_eq!(chart.albums.iter().map(|a| &*a.id).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn apple_names_singles_as_records() {
        let a =
            |name: &str| serde_json::json!({"id": "9", "name": name, "artistName": "Who", "releaseDate": "2026-12-03"});
        assert!(feed_album(&a("KAKO DUO - Single"), "gr").is_none());
        let ep = feed_album(&a("Nights - EP"), "gr").unwrap();
        assert_eq!((ep.id.as_str(), ep.title.as_str(), ep.artist.as_str()), ("apple:gr:9", "Nights", "Who"));
        assert!(of_apple(&ep.id) && !of_apple("1156649081"));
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
    fn a_searched_link_names_a_playlist() {
        assert_eq!(
            deezer_playlist("https://www.deezer.com/us/playlist/1313621735?utm_source=x"),
            Some("1313621735".into())
        );
        assert_eq!(deezer_playlist("deezer.com/playlist/908622995"), Some("908622995".into()));
        assert_eq!(deezer_playlist("deezer.com/track/62710442"), None);
        // A song named like a number stays a search.
        assert_eq!(deezer_playlist("2002"), None);
        let long = "https://music.apple.com/us/playlist/essential-christmas/pl.b0e04e25887741ea845e1d5c88397fd4";
        assert_eq!(apple_playlist(long), Some(("us".into(), "pl.b0e04e25887741ea845e1d5c88397fd4".into())));
        assert_eq!(
            apple_playlist("music.apple.com/gr/playlist/pl.abc123?l=en"),
            Some(("gr".into(), "pl.abc123".into()))
        );
        assert_eq!(apple_playlist("https://music.apple.com/playlist/pl.abc123").unwrap().0, "us");
        assert_eq!(apple_playlist("one more time"), None);
    }

    #[test]
    #[ignore = "network: talks to Deezer and Apple Music"]
    fn live_playlist_links() {
        let dz = search(Which::Deezer, "https://www.deezer.com/playlist/1313621735", None).unwrap();
        assert!(!dz.hits.is_empty() && dz.hits.iter().all(|h| h.seconds > 0));
        let link = "https://music.apple.com/us/playlist/essential-christmas/pl.b0e04e25887741ea845e1d5c88397fd4";
        let ap = search(Which::Apple, link, None).unwrap();
        assert!(!ap.hits.is_empty() && ap.hits.iter().all(|h| !h.artist.is_empty()));
    }

    #[test]
    #[ignore = "network: talks to Deezer and Apple"]
    fn live_search() {
        for which in [Which::Deezer, Which::Apple] {
            assert!(!search(which, "mazonakis ores mikres", None).unwrap().hits.is_empty());
        }
    }

    #[test]
    #[ignore = "network: talks to Deezer and Apple"]
    fn live_charts_and_picks() {
        let (world, artists) = chart().unwrap();
        assert!(!world.songs.is_empty() && !world.albums.is_empty() && !artists.is_empty());
        let (country, local, _) = local_chart().unwrap();
        assert!(!country.is_empty() && !local.songs.is_empty() && !local.albums.is_empty());
        assert!(local.songs.iter().any(|h| h.seconds > 0), "the catalogue tells how long the songs run");
        for album in [&world.albums[0], &local.albums[0]] {
            let songs = album_songs(&album.id, &album.art).unwrap();
            assert!(!songs.is_empty() && !album.artist.is_empty(), "{album:?}");
        }
        let picked = picks(&["Daft Punk".into(), "Moloko".into()], 12);
        assert_eq!(picked.len(), 12);
        println!("{country}: {} songs, {} albums; picked {:?}", local.songs.len(), local.albums.len(), picked[0]);
    }
}
