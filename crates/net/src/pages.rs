//! Lyrics read off the pages of sites that keep them as plain words: AZLyrics, whose pages go by the artist's and the
//! song's names, and LyricsTranslate, J-Lyric, GreekLyrics, stixoi.info, a Greek blog and akordebi.ge, searched.
//! Tone and LyricsWeb are read by the artist's page listing the songs', as neither may be searched by a program.

use std::time::Duration;

use crate::http::{agent, read};
use crate::{Error, Result};

/// AZLyrics and the Greek sites answer a browser.
const BROWSER: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
/// LyricsTranslate turns away what calls itself a browser and is none, and answers what says what it is.
pub(crate) const OURS: &str = "djsugar (https://github.com/winnerspiros/djsugar)";
const TIMEOUT: Duration = Duration::from_secs(12);
/// How many songs of one name stixoi.info is asked for.
const SAME: usize = 3;
const GREEK: &str = "https://www.greeklyrics.gr";
/// What AZLyrics puts right ahead of a song's words.
const AHEAD: &str = "<!-- Usage of azlyrics.com content";
/// What GreekLyrics opens each part of a song's words with.
const PART: &str = "class=\"lyrics-content";

/// A page's text; None when the site has no such page.
fn page(url: &str, who: &str) -> Result<Option<String>> {
    let call = agent().get(url).header("User-Agent", who).config().timeout_global(Some(TIMEOUT)).build().call();
    match read(call)? {
        (200..=299, body) => Ok(Some(body)),
        (404, _) => Ok(None),
        (s, _) => Err(Error::Status(s)),
    }
}

/// A piece of a page as the lines it shows.
fn shown(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    // Only the page's own breaks end a line: one for a line, two around a verse.
    let text = |out: &mut String, t: &str| out.extend(t.chars().filter(|c| !matches!(c, '\n' | '\r')));
    while let Some(at) = rest.find('<') {
        text(&mut out, &rest[..at]);
        let Some(end) = rest[at..].find('>') else { break };
        let tag = rest[at + 1..at + end].trim_start_matches('/');
        if tag.starts_with("br") {
            out.push('\n');
        } else if tag == "p" {
            out.push_str("\n\n");
        }
        rest = &rest[at + end + 1..];
    }
    text(&mut out, rest);
    for (code, c) in [
        ("&nbsp;", " "),
        ("&quot;", "\""),
        ("&#039;", "'"),
        ("&#x27;", "'"),
        ("&#39;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&amp;", "&"),
    ] {
        out = out.replace(code, c);
    }
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    // One empty line between verses, none at the ends.
    let mut kept: Vec<&str> = Vec::new();
    for l in lines {
        if !(l.is_empty() && kept.last().is_none_or(|k| k.is_empty())) {
            kept.push(l);
        }
    }
    kept.join("\n").trim().to_string()
}

/// A name as AZLyrics spells it in a page's address: its Latin letters and digits, lower case.
fn spelled(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// The words of a song on its AZLyrics page.
fn az_words(html: &str) -> Option<String> {
    let (_, rest) = html.split_once(AHEAD)?;
    let (_, rest) = rest.split_once("-->")?;
    let words = shown(rest.split_once("</div>")?.0);
    (!words.is_empty()).then_some(words)
}

/// A song's words from AZLyrics; None when it has no page by these names.
pub fn azlyrics(artist: &str, title: &str) -> Result<Option<String>> {
    let low = artist.trim().to_lowercase();
    let (a, t) = (spelled(low.strip_prefix("the ").unwrap_or(&low)), spelled(title));
    // A name in other letters spells to nothing, or to too little to be the song.
    if a.is_empty() || t.is_empty() || t.len() * 2 < title.trim().chars().filter(|c| c.is_alphanumeric()).count() {
        return Ok(None);
    }
    Ok(page(&format!("https://www.azlyrics.com/lyrics/{a}/{t}.html"), BROWSER)?.as_deref().and_then(az_words))
}

/// A name as Tone and LyricsWeb spell it in a page's address: its Latin words, lower case, joined by dashes.
fn dashed(name: &str) -> String {
    let low = name.to_lowercase().replace(['\'', '\u{2019}'], "");
    low.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

/// Lines as a page shows them, with section names ("\[Chorus\]") and doubled empty lines left out: an empty line
/// stands where a section began.
fn tidied<'a>(lines: impl Iterator<Item = (bool, &'a str)>) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for (new_part, line) in lines {
        let line = shown(line);
        let named = line.starts_with('[') && line.ends_with(']');
        if (new_part || named || line.is_empty()) && out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
        if !named && !line.is_empty() {
            out.push(line);
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    (!out.is_empty()).then(|| out.join("\n"))
}

/// The song pages an artist's page links to, as their addresses after `at`, in the order shown.
fn links<'a>(html: &'a str, at: &str) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for piece in html.split(&format!("href=\"{at}")).skip(1) {
        if let Some((path, _)) = piece.split_once('"')
            && !out.contains(&path)
        {
            out.push(path);
        }
    }
    out
}

/// Tone's songs of `title` among an artist's: its address is the title, or the title and a number after a dash.
fn tone_songs<'a>(html: &'a str, title: &str) -> Vec<&'a str> {
    let t = dashed(title);
    let of = |p: &&str| {
        let rest = p.strip_prefix(t.as_str());
        rest.is_some_and(|r| r.is_empty() || r.strip_prefix('-').is_some_and(|n| n.parse::<u32>().is_ok()))
    };
    links(html, "/en/song/").into_iter().filter(|p| !t.is_empty() && of(p)).collect()
}

/// The words of a Tone song page, if it is `artist`'s: each line in a span of its own, its section in its id.
fn tone_words(html: &str, artist: &str) -> Option<String> {
    let by = html.split_once("\"byArtist\":")?.1.split_once(']')?.0;
    let ours = |n: &str| dashed(n) == dashed(artist) || crate::latin::same_name(n, artist);
    if !by.split("\"name\":\"").skip(1).any(|n| ours(n.split('"').next().unwrap_or(""))) {
        return None;
    }
    let mut part = String::new();
    let lines = html.split("data-line-id=\"").skip(1).filter_map(|piece| {
        let (id, rest) = piece.split_once('"')?;
        let (_, rest) = rest.split_once("lyrics-line-text")?;
        let text = rest.split_once('>')?.1.split_once("</span>")?.0;
        let section = id.split_once('-').map_or(id, |(s, _)| s).to_string();
        let new_part = !part.is_empty() && part != section;
        part = section;
        Some((new_part, text))
    });
    tidied(lines)
}

/// A song's words from Tone, by its artist's page; None when Tone has neither.
pub fn tone(artist: &str, title: &str) -> Result<Option<String>> {
    let a = dashed(artist);
    if a.is_empty() {
        return Ok(None);
    }
    let Some(list) = page(&format!("https://tone.tr/en/artist/{a}"), BROWSER)? else { return Ok(None) };
    // A title many artists sang has a number after it; the page that is this artist's is the one.
    for song in tone_songs(&list, title).into_iter().take(2) {
        if let Some(words) =
            page(&format!("https://tone.tr/en/song/{song}"), BROWSER)?.and_then(|h| tone_words(&h, artist))
        {
            return Ok(Some(words));
        }
    }
    Ok(None)
}

/// The text of the first `lyrics` anywhere in a page's description of itself, however deep it is put.
fn sung(v: &serde_json::Value) -> Option<&str> {
    match v {
        serde_json::Value::Object(o) => {
            o.get("lyrics").and_then(|l| l.get("text")?.as_str()).or_else(|| o.values().find_map(sung))
        }
        serde_json::Value::Array(a) => a.iter().find_map(sung),
        _ => None,
    }
}

/// The words of a LyricsWeb song page, from the song as the page describes it to search engines.
fn web_words(html: &str) -> Option<String> {
    for block in html.split("application/ld+json\">").skip(1) {
        let Some((json, _)) = block.split_once("</script>") else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { continue };
        if let Some(text) = sung(&v) {
            // Every line has an empty one after it: the sections' names are what part the verses.
            return tidied(text.lines().filter(|l| !l.trim().is_empty()).map(|l| (false, l)));
        }
    }
    None
}

/// A song's words from LyricsWeb, by its artist's page; None when it has neither.
pub fn lyricsweb(artist: &str, title: &str) -> Result<Option<String>> {
    let (a, t) = (dashed(artist), dashed(title));
    if a.is_empty() || t.is_empty() {
        return Ok(None);
    }
    let Some(list) = page(&format!("https://lyricsweb.com/artist/{a}"), BROWSER)? else { return Ok(None) };
    let want = format!("{a}/{a}-{t}");
    if !links(&list, "/song/").contains(&want.as_str()) {
        return Ok(None);
    }
    Ok(page(&format!("https://lyricsweb.com/song/{want}"), BROWSER)?.as_deref().and_then(web_words))
}

/// A Greek name without its accents and its case, letters and digits only.
fn plain(name: &str) -> String {
    let bare = |c: char| match c {
        'ά' => 'α',
        'έ' => 'ε',
        'ή' => 'η',
        'ί' | 'ϊ' | 'ΐ' => 'ι',
        'ό' => 'ο',
        'ύ' | 'ϋ' | 'ΰ' => 'υ',
        'ώ' => 'ω',
        'ς' => 'σ',
        c => c,
    };
    name.to_lowercase()
        .chars()
        .map(bare)
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .collect::<String>()
        .trim()
        .to_string()
}

/// What a GreekLyrics search found: each song's page, name and artist.
fn rows(html: &str) -> Vec<(&str, String, String)> {
    let mut out = Vec::new();
    for row in html.split("<tr").skip(1) {
        let Some((_, rest)) = row.split_once("href=\"/songs/") else { continue };
        let Some((path, rest)) = rest.split_once('"') else { continue };
        let Some((_, rest)) = rest.split_once('>') else { continue };
        let Some((name, rest)) = rest.split_once("</a>") else { continue };
        let artist =
            rest.split_once("<td").and_then(|(_, r)| r.split_once('>')).and_then(|(_, r)| r.split_once("</td>"));
        if path.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            out.push((path, shown(name), artist.map(|a| shown(a.0)).unwrap_or_default()));
        }
    }
    out
}

/// The found song that is this one: of the same name, and by the artist when more than one is.
fn pick<'a>(rows: &[(&'a str, String, String)], artist: &str, title: &str) -> Option<&'a str> {
    let same: Vec<_> =
        rows.iter().filter(|r| plain(&r.1) == plain(title) || crate::latin::same_name(&r.1, title)).collect();
    let artist = plain(artist);
    let theirs = |r: &&&(&str, String, String)| {
        let known = format!("{} {}", plain(&r.2), r.0.to_lowercase().replace('-', " "));
        artist.split(' ').filter(|w| w.chars().count() > 2).any(|w| known.split(' ').any(|k| k == w))
            || crate::latin::same_name(&r.2, &artist)
    };
    match same.iter().find(theirs) {
        Some(r) => Some(r.0),
        None if same.len() == 1 && artist.is_empty() => Some(same[0].0),
        None => None,
    }
}

/// The words of a song on its GreekLyrics page, which shows them in parts.
fn greek_words(html: &str) -> Option<String> {
    let parts: Vec<String> =
        html.split(PART).skip(1).filter_map(|p| Some(shown(p.split_once('>')?.1.split_once("</div>")?.0))).collect();
    let words = parts.join("\n\n");
    (!words.trim().is_empty()).then_some(words)
}

/// A song's words from GreekLyrics; asked only for names in Greek letters.
pub fn greeklyrics(artist: &str, title: &str) -> Result<Option<String>> {
    if !greek(title) {
        return Ok(None);
    }
    let q = crate::soundcloud::encode(title.trim());
    let Some(found) = page(&format!("{GREEK}/search?q={q}"), BROWSER)? else { return Ok(None) };
    let Some(path) = pick(&rows(&found), artist, title) else { return Ok(None) };
    Ok(page(&format!("{GREEK}/songs/{path}"), BROWSER)?.as_deref().and_then(greek_words))
}

/// What a LyricsTranslate search found: each song's page, name and artist.
fn lt_rows(html: &str) -> Vec<(&str, String, String)> {
    let mut out = Vec::new();
    for row in html.split("class=\"table__trow\"").skip(1) {
        let Some((_, rest)) = row.split_once("data-href=\"/en/") else { continue };
        let Some((path, rest)) = rest.split_once('"') else { continue };
        let Some((_, rest)) = rest.split_once("class=\"title-text\">") else { continue };
        let Some((name, rest)) = rest.split_once("</span>") else { continue };
        let artist = rest.split_once("__author\">").and_then(|(_, r)| r.split_once("</div>"));
        // A name in other letters is followed by how it reads in Latin ones.
        let name = shown(name);
        let name = name.split_once(" (").map_or(name.as_str(), |n| n.0).to_string();
        if path.ends_with("-lyrics.html") && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.%".contains(&b)) {
            out.push((path, name, artist.map(|a| shown(a.0)).unwrap_or_default()));
        }
    }
    out
}

/// The words of a song on its LyricsTranslate page; None where they were taken down.
fn lt_words(html: &str) -> Option<String> {
    let (_, rest) = html.split_once("id=\"song-body\">")?;
    let body = rest.split_once("<div id=\"song-transliteration\"")?.0;
    // Each line is a block of its own, and each verse a block of those.
    let words = shown(&body.replace("</div>", "<br>"));
    (words.lines().count() > 2).then_some(words)
}

/// A song's words from LyricsTranslate; None when it has no such song, or not its words.
pub fn lyricstranslate(artist: &str, title: &str) -> Result<Option<String>> {
    if artist.trim().is_empty() || title.trim().is_empty() {
        return Ok(None);
    }
    let (a, t) = (crate::soundcloud::encode(artist.trim()), crate::soundcloud::encode(title.trim()));
    let search = format!("https://lyricstranslate.com/en/songs/0/{a}/{t}/0/none/0?order=relevance");
    let Some(found) = page(&search, OURS)? else { return Ok(None) };
    let Some(path) = pick(&lt_rows(&found), artist, title) else { return Ok(None) };
    Ok(page(&format!("https://lyricstranslate.com/en/{path}"), OURS)?.as_deref().and_then(lt_words))
}

/// What a stixoi.info search found: each song's number and name.
fn stixoi_rows(html: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    for row in html.split("href=\"/songs/").skip(1) {
        let Some((id, rest)) = row.split_once('"') else { continue };
        let Some((_, rest)) = rest.split_once("class=\"font-medium\">") else { continue };
        let Some((name, _)) = rest.split_once("</span>") else { continue };
        if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
            out.push((id, shown(name)));
        }
    }
    out
}

/// The words of a song on its stixoi.info page, which shows each line apart.
fn stixoi_words(html: &str) -> Option<String> {
    let line =
        |l: &str| Some(l.split_once("whitespace-pre-wrap")?.1.split_once('>')?.1.split_once("</span>")?.0.to_string());
    let lines: Vec<String> = html.split("data-line-index=").skip(1).filter_map(line).collect();
    let words = shown(&lines.join("<br>"));
    (words.lines().count() > 2).then_some(words)
}

/// A song's words from stixoi.info; asked only for names in Greek letters.
pub fn stixoi(artist: &str, title: &str) -> Result<Option<String>> {
    if !greek(title) {
        return Ok(None);
    }
    let q = crate::soundcloud::encode(title.trim());
    let Some(found) = page(&format!("https://stixoi.info/search?q={q}&scope=songs"), BROWSER)? else { return Ok(None) };
    let rows = stixoi_rows(&found);
    let same: Vec<&str> = rows.iter().filter(|r| plain(&r.1) == plain(title)).map(|r| r.0).take(SAME).collect();
    // The search names who wrote a song, not who sings it: the singer is looked for on each page of that name.
    let singer = plain(artist);
    let mut only = None;
    for id in &same {
        let Some(song) = page(&format!("https://stixoi.info/songs/{id}"), BROWSER)? else { continue };
        let known = plain(&shown(&song));
        if singer.split(' ').filter(|w| w.chars().count() > 2).any(|w| known.split(' ').any(|k| k == w)) {
            return Ok(stixoi_words(&song));
        }
        only = stixoi_words(&song);
    }
    Ok(only.filter(|_| same.len() == 1))
}

/// Whether a name has Greek letters in it.
fn greek(name: &str) -> bool {
    name.chars().any(|c| ('\u{370}'..='\u{3ff}').contains(&c))
}

/// Whether a name has Japanese letters in it: kana, or the characters shared with Chinese.
fn japanese(name: &str) -> bool {
    name.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}'))
}

/// What a J-Lyric search found: each song's page and name.
fn jlyric_rows(html: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    for row in html.split("<p class=\"mid\"><a href=\"/artist/").skip(1) {
        let Some((path, rest)) = row.split_once('"') else { continue };
        let Some((_, rest)) = rest.split_once('>') else { continue };
        let Some((name, _)) = rest.split_once("</a>") else { continue };
        if path.ends_with(".html") && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.".contains(&b)) {
            out.push((path, shown(name)));
        }
    }
    out
}

/// A song's words from J-Lyric, which is searched by song and singer; asked only for names in Japanese letters.
pub fn jlyric(artist: &str, title: &str) -> Result<Option<String>> {
    if artist.trim().is_empty() || !(japanese(title) || japanese(artist)) {
        return Ok(None);
    }
    let (a, t) = (crate::soundcloud::encode(artist.trim()), crate::soundcloud::encode(title.trim()));
    let search = format!("https://j-lyric.net/search.php?kt={t}&ct=2&ka={a}&ca=2&kl=&cl=2");
    let Some(found) = page(&search, BROWSER)? else { return Ok(None) };
    let rows = jlyric_rows(&found);
    let Some(path) = rows.iter().find(|r| plain(&r.1) == plain(title)).map(|r| r.0) else { return Ok(None) };
    let song = page(&format!("https://j-lyric.net/artist/{path}"), BROWSER)?;
    let words = song.as_deref().and_then(|s| Some(shown(s.split_once("id=\"Lyric\">")?.1.split_once("</p>")?.0)));
    Ok(words.filter(|w| w.lines().count() > 2))
}

/// The akordebi.ge song an artist sings of this name, the words alone first: its kind of page and address.
fn akordebi_pick(found: &serde_json::Value, artist: &str, title: &str) -> Option<(String, String)> {
    let rows = found["data"].as_array()?;
    let named = |r: &&serde_json::Value| {
        let (name, url) = (r["name"].as_str().unwrap_or_default(), r["url"].as_str().unwrap_or_default());
        let by = r["authors"].as_array().into_iter().flatten().filter_map(|a| a.as_str());
        // A song with no artist named may still say whose it is after its address's last dash.
        let whose = url.rsplit_once('-').map(|(_, a)| a.replace('_', " "));
        let sung = by.chain(whose.as_deref()).any(|a| crate::latin::same_spelled(a, artist));
        sung && crate::latin::same_spelled(name, title)
    };
    let mut hits: Vec<&serde_json::Value> = rows.iter().filter(named).collect();
    hits.sort_by_key(|r| r["notation_format"] != "song_text");
    let hit = hits.first()?;
    Some((hit["notation_format"].as_str()?.to_owned(), hit["url"].as_str()?.to_owned()))
}

/// The words of an akordebi.ge page, which keeps them in its data line by line, chords apart.
fn akordebi_words(html: &str) -> Option<String> {
    let data = html.split_once("id=\"__NEXT_DATA__\"")?.1.split_once('>')?.1.split_once("</script>")?.0;
    let data: serde_json::Value = serde_json::from_str(data).ok()?;
    let body = data["props"]["pageProps"]["song"]["body"].as_array()?;
    let lines = body.iter().filter_map(|b| match b["type"].as_str()? {
        "text" => Some(b["value"].as_str()?.trim()),
        "coupletChords" => Some(""),
        _ => None,
    });
    tidied(lines.map(|l| (l.is_empty(), l)))
}

/// A song's words from akordebi.ge, searched by the song's name in Georgian or Latin letters.
pub fn akordebi(artist: &str, title: &str) -> Result<Option<String>> {
    if artist.trim().is_empty() || title.trim().is_empty() {
        return Ok(None);
    }
    let req = agent().post("https://akordebi.ge/api/searchSongs").config().timeout_global(Some(TIMEOUT)).build();
    let body = serde_json::json!({ "searchText": title.trim() }).to_string();
    let found = match read(req.header("Content-Type", "application/json").header("User-Agent", BROWSER).send(body))? {
        (200..=299, text) => serde_json::from_str(&text).map_err(|_| Error::Parse("not JSON"))?,
        (s, _) => return Err(Error::Status(s)),
    };
    let Some((kind, url)) = akordebi_pick(&found, artist, title) else { return Ok(None) };
    let song = page(&format!("https://akordebi.ge/resource/{kind}/{}", crate::soundcloud::encode(&url)), BROWSER)?;
    Ok(song.as_deref().and_then(akordebi_words))
}

/// The post of a Blogger search that is this song's: its words. Posts are headed "artist - song".
fn post(feed: &serde_json::Value, artist: &str, title: &str) -> Option<String> {
    let singer = plain(artist);
    let ours = |e: &&serde_json::Value| {
        let head = e["title"]["$t"].as_str().unwrap_or_default();
        let Some((by, name)) = head.rsplit_once(" - ") else { return false };
        let by = plain(by);
        plain(name) == plain(title)
            && singer.split(' ').filter(|w| w.chars().count() > 2).any(|w| by.split(' ').any(|k| k == w))
    };
    let body = feed["feed"]["entry"].as_array()?.iter().find(ours)?["content"]["$t"].as_str()?;
    // The words are kept as typed, a line to a line.
    let words = shown(&body.replace('\n', "<br>").replace('\u{feff}', ""));
    (words.lines().count() > 2).then_some(words)
}

/// A song's words from the Greek hip hop lyrics blog; asked only for names in Greek letters.
pub fn hiphoplyrics(artist: &str, title: &str) -> Result<Option<String>> {
    if artist.trim().is_empty() || !greek(title) {
        return Ok(None);
    }
    let q = crate::soundcloud::encode(title.trim());
    let search = format!("https://hiphoplyrics.blogspot.com/feeds/posts/default?alt=json&max-results=8&q={q}");
    let Some(found) = page(&search, OURS)? else { return Ok(None) };
    let feed = serde_json::from_str(&found).map_err(|_| Error::Parse("not JSON"))?;
    Ok(post(&feed, artist, title))
}

/// A name as azlyrics.biz and Lyrics.lol spell it in an address: its words in any letters, lower case, joined by
/// dashes; what follows a bracket (\"(feat. X)\") left out.
fn slug(name: &str) -> String {
    let head = name.split(['(', '[']).next().unwrap_or(name).to_lowercase().replace(['\'', '\u{2019}'], "");
    head.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

/// Whether a song's address part (`rest`) is of `title`'s: it is the title, or the title and more after a dash;
/// a remix, live take or other version only when the title says so too.
fn titled(rest: &str, title: &str) -> bool {
    let t = slug(title);
    let more = match rest.strip_prefix(t.as_str()) {
        Some("") => return !t.is_empty(),
        Some(more) if more.starts_with('-') => more,
        _ => return false,
    };
    let other = ["remix", "live", "version", "acoustic", "instrumental", "edit", "mix", "cover"];
    !more.split('-').any(|w| other.contains(&w) && !t.split('-').any(|tw| tw == w))
}

/// Decodes `&#8217;` and the like, which azlyrics.biz writes its quotes and dashes as.
fn numbered(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("&#") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 2..];
        let end = tail.find(';').filter(|&e| e <= 7);
        match end.and_then(|e| tail[..e].parse::<u32>().ok()).and_then(char::from_u32) {
            Some(c) => {
                out.push(c);
                rest = &tail[end.unwrap_or(0) + 1..];
            }
            None => {
                out.push_str("&#");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// What azlyrics.biz puts around a song's words.
const KONTEN: &str = "<div id=\"konten\"></div>";

/// The words of an azlyrics.biz song page: between its two empty `konten` blocks, a paragraph a verse. The site
/// writes a dash inside a word as a plus (\"pre+chorus\", \"kick+ი\").
fn biz_words(html: &str) -> Option<String> {
    let body = html.split_once(KONTEN)?.1.split_once(KONTEN)?.0;
    // A singer's name over a verse (\"{mamaflex}\") is a section's name.
    let text = numbered(body).replace('{', "[").replace('}', "]");
    let fixed: String = text
        .char_indices()
        .map(|(i, c)| {
            let near = |s: &str| s.chars().next().is_some_and(char::is_alphanumeric);
            if c == '+' && near(&text[i + 1..]) && text[..i].chars().next_back().is_some_and(char::is_alphanumeric) {
                '-'
            } else {
                c
            }
        })
        .collect();
    // A paragraph a verse, a break a line: what is left of a break's tag ahead of a line is dropped.
    let lines = fixed.split("</p>").flat_map(|p| {
        p.split("<br")
            .enumerate()
            .map(|(i, l)| (i == 0, if i == 0 { l } else { l.split_once('>').map_or("", |x| x.1) }))
    });
    tidied(lines)
}

/// A song's words from azlyrics.biz, by its artist's page (`/<letter>/<artist>-lyrics/`), whose song addresses
/// are the artist's and the title's; None when it has neither. Its search answers no program, and a page of an
/// artist it lacks is its front page, which links no song of the artist.
pub fn azlyrics_biz(artist: &str, title: &str) -> Result<Option<String>> {
    let a = slug(artist);
    let Some(first) = a.chars().next() else { return Ok(None) };
    // Its addresses carry letters other than Latin as lower-case escapes.
    let low = |s: &str| crate::soundcloud::encode(s).to_lowercase();
    let at = format!("https://azlyrics.biz/{}/{}-lyrics/", low(&first.to_string()), low(&a));
    let Some(list) = page(&at, BROWSER)? else { return Ok(None) };
    let lead = format!("{a}-");
    let mut songs: Vec<&str> = links(&list, &at)
        .into_iter()
        .filter(|s| {
            let s = crate::tidal::decode(s);
            s.strip_suffix("-lyrics/").and_then(|s| s.strip_prefix(&lead)).is_some_and(|rest| titled(rest, title))
        })
        .collect();
    // The plain title before any version of it.
    songs.sort_by_key(|s| s.len());
    for song in songs.into_iter().take(2) {
        if let Some(words) = page(&format!("{at}{song}"), BROWSER)?.as_deref().and_then(biz_words) {
            return Ok(Some(words));
        }
    }
    Ok(None)
}

/// The words of a Lyrics.lol song page: a block of a verse each, a span a line, sections named apart.
fn lol_words(html: &str) -> Option<String> {
    let body = html.split_once("class=\"lBody\"")?.1;
    let body = body.split_once("</article>").map_or(body, |(b, _)| b);
    let lines = body.split("class=\"lPart\"").skip(1).flat_map(|part| {
        part.split("class=\"ln\"").skip(1).enumerate().filter_map(|(i, piece)| {
            let text = piece.split_once('>')?.1.split_once("</span>")?.0;
            Some((i == 0, text))
        })
    });
    tidied(lines)
}

/// The Lyrics.lol song of `artist` and `title` among a search's hits: `/artist/<n>-<Artist>/lyrics/<n>-<Title>`.
fn lol_song<'a>(html: &'a str, artist: &str, title: &str) -> Option<&'a str> {
    let a = slug(artist);
    links(html, "/artist/").into_iter().find(|path| {
        let Some((who, song)) = path.split_once("/lyrics/") else { return false };
        let name = |p: &str| p.split_once('-').map(|(_, n)| slug(&crate::tidal::decode(n))).unwrap_or_default();
        name(who) == a && titled(&name(song), title)
    })
}

/// A song's words from Lyrics.lol, by its search (which its robots.txt allows); None when it has no such song.
pub fn lyrics_lol(artist: &str, title: &str) -> Result<Option<String>> {
    if slug(artist).is_empty() || slug(title).is_empty() {
        return Ok(None);
    }
    let q = crate::soundcloud::encode(&format!("{artist} {title}"));
    let Some(found) = page(&format!("https://lyrics.lol/search?q={q}"), BROWSER)? else { return Ok(None) };
    let Some(song) = lol_song(&found, artist, title) else { return Ok(None) };
    Ok(page(&format!("https://lyrics.lol/artist/{song}"), BROWSER)?.as_deref().and_then(lol_words))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_azlyrics_biz_song_of_the_title() {
        let list = "<a href=\"https://azlyrics.biz/m/mamaflex-lyrics/mamaflex-yoga-yoga-lyrics/\">a</a>\
            <a href=\"https://azlyrics.biz/m/mamaflex-lyrics/mamaflex-medali-ft-mvxxpayne-lyrics/\">b</a>\
            <a href=\"https://azlyrics.biz/m/mamaflex-lyrics/mamaflex-medali-remix-lyrics/\">c</a>";
        let at = "https://azlyrics.biz/m/mamaflex-lyrics/";
        let songs: Vec<&str> = links(list, at)
            .into_iter()
            .filter(|s| {
                s.strip_suffix("-lyrics/")
                    .and_then(|s| s.strip_prefix("mamaflex-"))
                    .is_some_and(|r| titled(r, "Medali (feat. Mvxxpayne)"))
            })
            .collect();
        assert_eq!(songs, ["mamaflex-medali-ft-mvxxpayne-lyrics/"], "a remix only when the title says so");
        // Cut from the page of that song: Georgian lines, a dash written as a plus, a quote as a number.
        let page = "<h1>x</h1><div id=\"konten\"></div><p>{shviliflex}<br />\nმა, რატო ხარ ესეთი?<br />\n\
            ეს ახალი ერაა baby</p>\n<p>[pre+chorus]<br />\nშენ ხარ 808 მე სულ დაგყვები შენი kick+ი<br />\n\
            don&#8217;t stop</p>\n<div id=\"konten\"></div><p>not the song</p>";
        assert_eq!(
            biz_words(page).unwrap(),
            "მა, რატო ხარ ესეთი?\nეს ახალი ერაა baby\n\nშენ ხარ 808 მე სულ დაგყვები შენი kick-ი\ndon\u{2019}t stop"
        );
    }

    /// Asks the two sites for real: `cargo test -p sugar-net --lib -- --ignored asks_azlyrics_biz_and_lyrics_lol`.
    #[test]
    #[ignore = "asks the sites"]
    fn asks_azlyrics_biz_and_lyrics_lol() {
        for (a, t) in [
            ("Dua Lipa", "Levitating"),
            ("SNIK", "1987"),
            ("mamaflex", "Medali (feat. Mvxxpayne)"),
            ("Azo", "Napirebs"),
            // The ten songs of the owner's log that got no words.
            ("Dezy Dero", "KAPOTE"),
            ("Dezy Dero", "Trykimia"),
            ("Dj Nek", "Amartolo Filaki (Afro House Cover Remix)"),
            ("Salo_spirito", "მარტო შენია ეს ხელები, ლექსებნათევი"),
            ("Saly Betli & Miki Mo", "შენ რომ ცხოვრობდე ზღვასთან"),
            ("Saly Betli & Miki Mo", "შორს სადღაც შორს"),
            ("Master", "Bavshvoba"),
            ("Azo", "სადახარ?/Sadaxar?"),
            ("Streetview2D", "Papaya Salat Male made !"),
        ] {
            let began = std::time::Instant::now();
            let biz = azlyrics_biz(a, t).map(|w| w.map(|w| w.lines().count()));
            let mid = began.elapsed().as_millis();
            let lol = lyrics_lol(a, t).map(|w| w.map(|w| w.lines().count()));
            println!(
                "{a} - {t}: azlyrics.biz {biz:?} {mid} ms, lyrics.lol {lol:?} {} ms",
                began.elapsed().as_millis() - mid
            );
        }
    }

    #[test]
    fn reads_a_lyrics_lol_song_of_the_artist() {
        let found = "<a href=\"/artist/1-Snikers/lyrics/2-1987\">a</a><a href=\"/artist/130443-Snik/lyrics/7570829-1987\">b</a>";
        assert_eq!(lol_song(found, "SNIK", "1987"), Some("130443-Snik/lyrics/7570829-1987"));
        assert_eq!(lol_song(found, "SNIK", "Online"), None);
        let page = "<div class=\"lBody\" data-song=\"7570829\"><div class=\"lPart\" lang=\"el\"><span class=\"sec\">\
            [Verse 1]</span><br> <span class=\"ln\" id=\"L1\">Σου &#039;πα «θα ανεβούμε μαζί»</span><br> \
            <span class=\"ln\" id=\"L2\">Θα πέσεις μόνος</span></div><div class=\"lPart\"><span class=\"ln\" id=\"L3\">\
            Ποτέ δεν ήσουν</span></div></article><span class=\"ln\">not the song</span>";
        assert_eq!(lol_words(page).unwrap(), "Σου 'πα «θα ανεβούμε μαζί»\nΘα πέσεις μόνος\n\nΠοτέ δεν ήσουν");
    }

    #[test]
    fn reads_a_tone_song_of_the_right_artist() {
        let list = "<a href=\"/en/song/levitating\">x</a><a href=\"/en/song/levitating-don-diablo-remix\">y</a>\
            <a href=\"/en/song/levitating-2\">z</a><a href=\"/en/song/levitating\">again</a>";
        assert_eq!(tone_songs(list, "Levitating"), ["levitating", "levitating-2"]);
        let song = "<script type=\"application/ld+json\">{\"@type\":\"MusicRecording\",\"byArtist\":[{\"@type\":\"MusicGroup\",\
            \"name\":\"SNIK\"}],\"x\":1}</script><div data-slot=\"lyrics-line\" data-line-id=\"s1-l1\" class=\"a\">\
            <span data-slot=\"lyrics-line-text\" class=\"block\">Σου &#x27;πα θα ανεβούμε μαζί</span></div>\
            <div data-line-id=\"s1-l2\"><span data-slot=\"lyrics-line-text\" class=\"b\">Θα πέσεις μόνος</span></div>\
            <div data-line-id=\"s2-l1\"><span data-slot=\"lyrics-line-text\" class=\"b\">[Chorus]</span></div>\
            <div data-line-id=\"s2-l2\"><span data-slot=\"lyrics-line-text\" class=\"b\">Ποτέ δεν ήσουν</span></div>";
        assert_eq!(tone_words(song, "Snik").unwrap(), "Σου 'πα θα ανεβούμε μαζί\nΘα πέσεις μόνος\n\nΠοτέ δεν ήσουν");
        assert_eq!(tone_words(song, "Light"), None, "another artist's song of the name is not taken");
        assert!(tone_words(song, "Σνικ").is_some(), "the artist asked in Greek letters is the page's Latin one");
    }

    #[test]
    fn a_tone_address_after_the_title_must_be_a_dash_and_a_number() {
        let list = "<a href=\"/en/song/levitating\u{e9}5\">a</a><a href=\"/en/song/levitatingx2\">b</a>";
        assert!(tone_songs(list, "Levitating").is_empty());
    }

    #[test]
    fn reads_a_lyricsweb_song_and_drops_its_furniture() {
        let list = "<a href=\"/song/dua-lipa/dua-lipa-levitating\">a</a><a href=\"/song/dua-lipa/dua-lipa-levitating-remix\">b</a>";
        assert_eq!(links(list, "/song/"), ["dua-lipa/dua-lipa-levitating", "dua-lipa/dua-lipa-levitating-remix"]);
        assert_eq!(dashed("Don't Start Now (feat. X)"), "dont-start-now-feat-x");
        let song = "<script type=\"application/ld+json\">{\"@graph\":[{\"@type\":\"MusicComposition\",\"lyrics\":{\"@type\":\"CreativeWork\",\
            \"creditText\":\"Lyrics licensed and provided by LyricFind.\",\"text\":\"[Verse 1]\\n\\nIf you wanna run away\\n\\n\
            And I can take you &amp; me\\n\\n[Chorus]\\n\\nI got you\\n\"}}]}</script>";
        assert_eq!(web_words(song).unwrap(), "If you wanna run away\nAnd I can take you & me\n\nI got you");
        assert_eq!(web_words("<p>no song</p>"), None);
    }

    #[test]
    fn reads_the_words_off_an_azlyrics_page() {
        let html = "<div class=\"ringtone\"></div><div>\n<!-- Usage of azlyrics.com content by x. -->\nOne more time<br>\nWe&#39;re gonna celebrate<br>\n<br>\n<i>[Chorus]</i><br>\nOh yeah\n</div><div>after</div>";
        assert_eq!(az_words(html).unwrap(), "One more time\nWe're gonna celebrate\n\n[Chorus]\nOh yeah");
        assert_eq!(az_words("<div>no song</div>"), None);
        assert_eq!(spelled("Don't Stop (Me) Now!"), "dontstopmenow");
    }

    #[test]
    fn picks_the_greek_song_by_name_and_artist() {
        let html = "<table><tr><td><a class=\"x\" href=\"/songs/lidakis-manolis-to-zeibekiko\">Το ζεϊμπέκικο</a></td><td class=\"y\">Λιδάκης Μανώλης</td></tr>\
            <tr><td><a href=\"/songs/dalaras-giorgos-to-zeibekiko\">Το ζεϊμπέκικο</a></td><td>Νταλάρας Γιώργος</td></tr></table>";
        let found = rows(html);
        assert_eq!(found.len(), 2);
        let title = "το Ζειμπεκικο";
        // By the artist in Greek, by the artist in Latin letters as the page's address has it, and by nobody.
        assert_eq!(pick(&found, "Γιώργος Νταλάρας", title), Some("dalaras-giorgos-to-zeibekiko"));
        assert_eq!(pick(&found, "Giorgos Dalaras", title), Some("dalaras-giorgos-to-zeibekiko"));
        assert_eq!(pick(&found, "", title), None);
        assert_eq!(pick(&found[..1], "", title), Some("lidakis-manolis-to-zeibekiko"));
    }

    #[test]
    fn joins_the_parts_of_a_greek_page() {
        let html = "<div class=\"lyrics-content leading-tight\"><p>One\n<br/>Two</p><p>Three</p></div></div><div class=\"ad\"></div><div><div class=\"lyrics-content leading-tight\"><p>Four</p></div>";
        assert_eq!(greek_words(html).unwrap(), "One\nTwo\n\nThree\n\nFour");
    }

    #[test]
    fn reads_a_lyricstranslate_search_and_page() {
        let html = "<div class=\"table__trow\"><div data-href=\"/en/a-b-song-lyrics.html\"><a class=\"title-link\"><span class=\"title-text\">Το τραγούδι (To tragoudi)</span></a><div class=\"block-1-table__author-wrap\"><span class=\"block-1-table__author\"><span class=\"text\">Some Singer</span></span></div></div></div>";
        let found = lt_rows(html);
        assert_eq!(found, [("a-b-song-lyrics.html", "Το τραγούδι".to_string(), "Some Singer".to_string())]);
        assert_eq!(pick(&found, "Some Singer", "το τραγουδι"), Some("a-b-song-lyrics.html"));
        let song = "<div class=\"x\" id=\"song-body\">\n<div class=\"ltf\"><div class='par'><div class=\"ll-0-1\">One</div><div class=\"ll-0-2\">\nTwo&#039;s</div></div><div class='emptyline'>&nbsp;</div><div class='par'><div class=\"ll-1-1\">Three</div></div></div>\n</div>\n<div id=\"song-transliteration\" data-nosnippet></div>";
        assert_eq!(lt_words(song).unwrap(), "One\nTwo's\n\nThree");
        let gone = "<div id=\"song-body\">\n<p>Lyrics removed on request of copyright owners</p></div><div id=\"song-transliteration\">";
        assert_eq!(lt_words(gone), None);
    }

    #[test]
    fn reads_a_stixoi_search_and_page() {
        let html = "<li><a class=\"block\" href=\"/songs/1165\"><div><span><span class=\"font-medium\"><mark>Συννεφιασμένη</mark> <mark>Κυριακή</mark></span><span class=\"ml-2\">· Τσιτσάνης</span></span></div></a></li>";
        assert_eq!(stixoi_rows(html), [("1165", "Συννεφιασμένη Κυριακή".to_string())]);
        let line = |i: usize, c: &str, t: &str| {
            format!(
                "<div class=\"group\" data-line-index=\"{i}\"><div><span class=\"flex-1 whitespace-pre-wrap {c}\">{t}</span></div></div>"
            )
        };
        let song = [line(0, "", "One"), line(1, "", "Two"), line(2, "opacity-0", " "), line(3, "", "Three")].concat();
        assert_eq!(stixoi_words(&song).unwrap(), "One\nTwo\n\nThree");
    }

    #[test]
    fn picks_the_akordebi_song_of_the_artist_and_reads_its_lines() {
        let found = serde_json::json!({ "data": [
            { "name": "\u{10db}\u{10d7}\u{10d5}\u{10d0}\u{10e0}\u{10d4}", "url": "mtvare", "notation_format": "guitar_chord", "authors": [] },
            { "name": "\u{10db}\u{10d7}\u{10d5}\u{10d0}\u{10e0}\u{10d4}", "url": "mtvare-mgzavrebi", "notation_format": "guitar_chord", "authors": [] },
            { "name": "\u{10db}\u{10d7}\u{10d5}\u{10d0}\u{10e0}\u{10d4}", "url": "mtvare_x", "notation_format": "song_text",
              "authors": ["\u{10db}\u{10d2}\u{10d6}\u{10d0}\u{10d5}\u{10e0}\u{10d4}\u{10d1}\u{10d8}"] }] });
        let hit = akordebi_pick(&found, "MGZAVREBI", "Mt'vare");
        assert_eq!(hit, Some(("song_text".to_owned(), "mtvare_x".to_owned())));
        assert_eq!(akordebi_pick(&found, "Bedina", "Mtvare"), None);
        let page = r#"<script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"song":{"body":[
            {"type":"coupletChords","value":""},{"type":"rightHand","value":"x"},{"type":"text","value":" One "},
            {"type":"text","value":"Two"},{"type":"coupletChords","value":""},{"type":"text","value":"Three"}]}}}}</script>"#;
        assert_eq!(akordebi_words(page).as_deref(), Some("One\nTwo\n\nThree"));
    }

    #[test]
    fn an_akordebi_song_holding_the_title_in_a_longer_word_is_another_song() {
        // akordebi.ge's search for "Nana", as it answered: Mgzavrebi have no "Nana" there, only "Iavnana" and others.
        let found = serde_json::json!({ "data": [
            { "name": "იავნანა", "url": "iavnana-mgzavrebi", "notation_format": "song_text", "authors": ["მგზავრები"] },
            { "name": "ანანკე", "url": "ananke-mgzavrebi", "notation_format": "song_text", "authors": ["მგზავრები"] }] });
        assert_eq!(akordebi_pick(&found, "Mgzavrebi", "Nana"), None);
        assert_eq!(akordebi_pick(&found, "Mgzavrebi", "ნანა"), None);
        assert_eq!(
            akordebi_pick(&found, "Mgzavrebi", "Iavnana"),
            Some(("song_text".into(), "iavnana-mgzavrebi".into()))
        );
    }

    #[test]
    fn reads_a_jlyric_search_and_a_blog_post() {
        let html = "<div class=\"bdy\"><p class=\"mid\"><a href=\"/artist/a061652/l050f8a.html\" title=\"x\">夜に駆ける</a></p><p class=\"sml\">歌：YOASOBI</p></div>";
        assert_eq!(jlyric_rows(html), [("a061652/l050f8a.html", "夜に駆ける".to_string())]);
        assert!(japanese("夜に駆ける") && japanese("アイドル") && !japanese("Idol") && !greek("Idol") && greek("ΛΕΞ"));
        let feed = serde_json::json!({"feed": {"entry": [
            {"title": {"$t": "Other - Ένα Αστέρι"}, "content": {"$t": "no"}},
            {"title": {"$t": "Eversor x ΛΕΞ - Ένα Αστέρι"}, "content": {"$t": "<div>\n<iframe src=\"x\"></iframe></div>\n<span>One,\nTwo\n\nThree\u{feff}</span>"}},
        ]}});
        assert_eq!(post(&feed, "ΛΕΞ", "ένα αστέρι").unwrap(), "One,\nTwo\n\nThree");
        assert_eq!(post(&feed, "Someone", "Ένα Αστέρι"), None);
    }

    #[test]
    #[ignore = "network"]
    fn live_lookups() {
        let ak = akordebi("Mgzavrebi", "Gazafkhulis Khandzari").unwrap().unwrap();
        assert!(ak.lines().count() > 8 && !ak.contains('<'), "{ak}");
        let jl = jlyric("YOASOBI", "夜に駆ける").unwrap().unwrap();
        assert!(jl.starts_with("沈むように") && jl.lines().count() > 30, "{jl}");
        let hh = hiphoplyrics("ΛΕΞ", "Ένα Αστέρι από Τσιμέντο").unwrap().unwrap();
        assert!(hh.starts_with("Με μάτια") && !hh.contains('<'), "{hh}");
        let lt = lyricstranslate("Frixos Gazepides", "Το τραγούδι του Χατζηαβάτη").unwrap().unwrap();
        assert!(lt.starts_with("Αμάν") && !lt.contains('<'), "{lt}");
        assert!(lyricstranslate("Stromae", "Papaoutai").unwrap().is_none());
        let sx = stixoi("Βασίλης Τσιτσάνης", "Συννεφιασμένη Κυριακή").unwrap().unwrap();
        assert!(sx.lines().count() > 6 && !sx.contains('<'), "{sx}");
        let az = azlyrics("Daft Punk", "One More Time").unwrap().unwrap();
        assert!(az.starts_with("One more time") && !az.contains('<'), "{az}");
        assert!(azlyrics("Daft Punk", "No Such Song Of Theirs").unwrap().is_none());
        let title = "Το ζεϊμπέκικο του Νότου";
        let gr = greeklyrics("Giorgos Dalaras", title).unwrap().unwrap();
        assert!(gr.lines().count() > 10 && !gr.contains('<'), "{gr}");
    }
}
