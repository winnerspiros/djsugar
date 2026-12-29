//! Lyrics people have written under a YouTube video: in its description or its most liked comments. Asked last, and
//! only a long run of lines that read as verses is taken. Lines that start with a time become timed lines.

use std::time::Duration;

use serde_json::{Value, json};

use crate::http::{agent, read};
use crate::{Error, Result};

const ORIGIN: &str = "https://www.youtube.com";
const VERSION: &str = "2.20260708.00.00";
const AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const TIMEOUT: Duration = Duration::from_secs(12);
/// The fewest lines in a row that count as a song's words.
const VERSES: usize = 12;
/// A line longer than this is prose, not a verse.
const LONGEST: usize = 90;
/// The fewest lines that must start with a time for the times to be kept.
const TIMED: usize = 8;
/// How many pages of comments are read, most liked first.
const PAGES: usize = 4;

/// The page asked as the desktop site, else as the mobile one (MWEB), which answers phones the others turn away
/// as bots: both give the description and comments alike.
fn post(body: &Value) -> Result<Value> {
    post_as(body, "WEB", VERSION, AGENT).or_else(|_| post_as(body, "MWEB", MOBILE_VERSION, MOBILE_AGENT))
}

const MOBILE_VERSION: &str = "2.20260708.01.00";
const MOBILE_AGENT: &str =
    "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";

fn post_as(body: &Value, client: &str, version: &str, ua: &str) -> Result<Value> {
    let mut body = body.clone();
    body["context"] = json!({ "client": { "clientName": client, "clientVersion": version, "hl": "en" } });
    let req = agent()
        .post(format!("{ORIGIN}/youtubei/v1/next?prettyPrint=false"))
        .config()
        .timeout_global(Some(TIMEOUT))
        .build()
        .header("Content-Type", "application/json")
        .header("User-Agent", ua)
        .header("Origin", ORIGIN);
    match read(req.send(body.to_string()))? {
        (200..=299, text) => serde_json::from_str(&text).map_err(|_| Error::Parse("not JSON")),
        (s, _) => Err(Error::Status(s)),
    }
}

fn walk(v: &Value, visit: &mut dyn FnMut(&serde_json::Map<String, Value>)) {
    match v {
        Value::Object(m) => {
            visit(m);
            m.values().for_each(|x| walk(x, visit));
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, visit)),
        _ => {}
    }
}

/// The video's description and where its comments continue.
fn page(next: &Value) -> (String, Option<String>) {
    let (mut told, mut more) = (String::new(), None);
    walk(next, &mut |m| {
        if let Some(t) = m.get("attributedDescription").and_then(|d| d["content"].as_str()) {
            told = t.to_owned();
        }
        if m.get("sectionIdentifier").and_then(Value::as_str) == Some("comment-item-section") {
            let token =
                &m["contents"][0]["continuationItemRenderer"]["continuationEndpoint"]["continuationCommand"]["token"];
            more = token.as_str().map(str::to_owned).or(more.take());
        }
    });
    // Where the page names no section of its own (as the apps answer), the sort menu's top comments are asked.
    (told, more.or_else(|| crate::youtube::comments_token(next)))
}

/// What each comment of a page says, and where the comments go on.
fn comments(page: &Value) -> (Vec<String>, Option<String>) {
    let (mut out, mut more) = (Vec::new(), None);
    walk(page, &mut |m| {
        if let Some(t) = m.get("commentEntityPayload").and_then(|c| c["properties"]["content"]["content"].as_str()) {
            out.push(t.to_owned());
        }
        // The page ends with its own continuation; each comment's replies have one inside the comment.
        if let Some(items) = m.get("continuationItems").and_then(Value::as_array) {
            let token = &items.last().unwrap_or(&Value::Null)["continuationItemRenderer"]["continuationEndpoint"]["continuationCommand"]
                ["token"];
            more = token.as_str().map(str::to_owned).or(more.take());
        }
    });
    (out, more)
}

/// A line of a list: "3. Name", "3) Name" or a tab after the number.
fn listed(line: &str) -> bool {
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.len() < line.len() && rest.starts_with(['.', ')', '\t'])
}

/// "1:05 words" as its seconds and words.
fn stamped(line: &str) -> Option<(u32, &str)> {
    let line = line.trim_start_matches(['[', '(']);
    let (clock, rest) = line.split_once([' ', ']', ')'])?;
    let (m, s) = clock.split_once(':')?;
    let (m, s): (u32, u32) = (m.parse().ok()?, s.parse().ok().filter(|_| s.len() == 2)?);
    Some((m * 60 + s, rest.trim_start_matches([' ', '-', ']', ')']).trim()))
}

/// Words that name a film or record crew's job: a line holding one is a credit, not a verse.
const ROLES: [&str; 24] = [
    "producer",
    "director",
    "dop",
    "camera",
    "puller",
    "gaffer",
    "editor",
    "editing",
    "colorist",
    "grading",
    "cinematographer",
    "cinematography",
    "assistant",
    "a.d.",
    "production",
    "make-up",
    "makeup",
    "stylist",
    "choreographer",
    "vfx",
    "mastered",
    "mastering",
    "written by",
    "lyrics by",
];

/// Whether a line names a job then who did it, in any script: "Line Producer - Vazha Chikhradze", "ლაინ-პროდიუსერი -
/// ვაჟა ჩიხრაძე", "Actors - Mariam Eradze; Nukri Archvadze". A few words before the dash, and after it only names: words
/// starting with a capital where the job starts with one, as no role list knows every language.
fn labelled(line: &str) -> bool {
    let line = line.trim().trim_start_matches(|c: char| c.is_ascii_digit()).trim_start();
    let Some((job, who)) = line.split_once(" - ").or_else(|| line.split_once(" \u{2013} ")) else { return false };
    let named =
        who.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).filter(|w| !w.is_empty());
    // Georgian is written all in small letters, job and names alike: there capitals tell nothing.
    let cased = job.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_uppercase);
    (1..=4).contains(&job.split_whitespace().count())
        && who.split_whitespace().next().is_some()
        && named.clone().count() > 0
        && (!cased || named.into_iter().all(|w| w.chars().next().is_some_and(|c| !c.is_lowercase())))
}

/// Whether `text` (plain or LRC) is mostly credits rather than a song: most of its lines name a job, or a job and
/// who did it. Words kept from before are held to this, so credits once taken for a song are dropped.
pub fn credits(text: &str) -> bool {
    let lines: Vec<&str> = text
        .lines()
        .map(|l| {
            let mut l = l.trim();
            while l.starts_with('[')
                && let Some(end) = l.find(']')
            {
                l = l[end + 1..].trim_start();
            }
            l
        })
        .filter(|l| !l.is_empty())
        .collect();
    let credit = lines.iter().filter(|l| labelled(l) || !sung(l) && l.chars().count() <= LONGEST).count();
    lines.len() >= 3 && credit * 2 > lines.len()
}

/// Whether a line could be sung: short, and nothing of a link, a tag or a credit about it.
fn sung(line: &str) -> bool {
    let low = line.to_lowercase();
    let role = ROLES.iter().any(|r| {
        low.match_indices(r).any(|(at, _)| {
            let before = low[..at].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
            let after = low[at + r.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric());
            before && after
        })
    });
    let credit = role || line.split_once(": ").is_some_and(|(_, said)| !said.is_empty());
    let marks = ["http", "www.", "@", "#", "\u{a9}", "\u{2117}", "\u{2022}"];
    line.chars().count() <= LONGEST && !credit && !marks.iter().any(|m| line.contains(m))
}

/// The song's words in `text`, when it holds a long enough run of verses: LRC lines when most carry a time,
/// plain lines otherwise.
pub fn verses(text: &str) -> Option<String> {
    let mut best: Vec<&str> = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim).chain([LINK]) {
        let body = stamped(line).map_or(line, |(_, words)| words);
        if sung(body) {
            run.push(line);
            continue;
        }
        if run.iter().filter(|l| !l.is_empty()).count() > best.iter().filter(|l| !l.is_empty()).count() {
            best = std::mem::take(&mut run);
        }
        run.clear();
    }
    let mut lines: Vec<&str> = best.into_iter().filter(|l| !l.is_empty()).collect();
    // A heading such as "Lyrics:" is not sung.
    if lines.first().is_some_and(|l| l.ends_with(':')) {
        lines.remove(0);
    }
    // A list of tracks or of moments is short lines too, but numbered ones.
    if lines.len() < VERSES || lines.iter().filter(|l| listed(l)).count() * 2 > lines.len() {
        return None;
    }
    // A list of a crew in a script the roles above don't know: most lines a job, a dash and names.
    if lines.iter().filter(|l| labelled(stamped(l).map_or(l, |(_, w)| w))).count() * 2 > lines.len() {
        return None;
    }
    let times: Vec<(u32, &str)> = lines.iter().filter_map(|l| stamped(l)).filter(|(_, w)| !w.is_empty()).collect();
    if times.len() >= TIMED && times.len() * 2 >= lines.len() {
        let lrc = times.iter().map(|(at, words)| format!("[{:02}:{:02}.00]{words}", at / 60, at % 60));
        return Some(lrc.collect::<Vec<_>>().join("\n"));
    }
    Some(lines.iter().map(|l| l.replace(['[', ']'], "")).collect::<Vec<_>>().join("\n"))
}

/// A line no verse holds, to close the last run.
const LINK: &str = "http";

/// How much `words` read as a song rather than other short lines: each line counts, a line sung again (a chorus)
/// counts more, and a line that names someone after a job or a dash ("Focus Puller - Giorgi") counts against.
pub fn likeness(words: &str) -> i32 {
    let lines: Vec<&str> = words.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut score = lines.len() as i32;
    for (n, l) in lines.iter().enumerate() {
        if lines[..n].iter().any(|o| o.eq_ignore_ascii_case(l)) {
            score += 3;
        }
    }
    let named = |l: &&&str| {
        l.starts_with("- ")
            || labelled(l)
            || l.rsplit_once(" - ").is_some_and(|(_, who)| {
                let names: Vec<&str> = who.split_whitespace().collect();
                (1..=3).contains(&names.len()) && names.iter().all(|w| w.starts_with(char::is_uppercase))
            })
    };
    score - 4 * lines.iter().filter(named).count() as i32
}

/// A song's words read under a video score at least this: as many as the fewest verses, crew lists falling short.
pub const LIKE_A_SONG: i32 = VERSES as i32;

/// The words written under `video`: of its description and its most liked comments, timed words first, else the
/// text that reads most like a song. A description with a chorus is taken without reading the comments.
pub fn find(video: &str) -> Result<Option<String>> {
    let (told, more) = page(&post(&json!({ "videoId": video }))?);
    let mut best: Option<(i32, String)> = None;
    let mut weigh = |words: String| {
        let score = likeness(&words);
        if score >= LIKE_A_SONG && best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, words));
        }
    };
    if let Some(words) = verses(&told) {
        if words.starts_with('[') {
            return Ok(Some(words));
        }
        let lines = words.lines().count() as i32;
        let chorus = likeness(&words) > lines;
        weigh(words.clone());
        if chorus {
            return Ok(Some(words));
        }
    }
    let mut next = more;
    for _ in 0..PAGES {
        let Some(token) = next.take() else { break };
        let Ok(page) = post(&json!({ "continuation": token })) else { break };
        let (said, more) = comments(&page);
        for words in said.iter().filter_map(|c| verses(c)) {
            if words.starts_with('[') {
                return Ok(Some(words));
            }
            weigh(words);
        }
        next = more;
    }
    Ok(best.map(|b| b.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_and_links_are_not_verses() {
        let told = "Official video\nhttps://example.com/buy\nDirector: Someone\nFollow @someone\n#pop";
        assert_eq!(verses(told), None);
        assert_eq!(verses("Producer: how many?\nSinger: yes"), None);
    }

    #[test]
    fn a_film_crew_is_not_verses() {
        let told = "Production Company - Filmorium Pictures\n\nDirector/DoP/Producer\n\n- Zio Kol (Zviad Tsikolia)\n\n\
                    1 A.D. - Luka Kobidze\n\nLine Producer - Vazha Chikhradze\n\n1 Camera Assistant - Giorgi Phsitidze\n\n\
                    2 Camera Assistant - Davit Khonelidze\n\nFocus Puller - Giorgi\n\nPataridze\nGaffer - Someone\n\
                    Editor - Someone\nColorist - Someone\nMake-up - Someone\nStylist - Someone\nVFX - Someone";
        assert_eq!(verses(told), None);
        assert!(sung("Producing my dreams tonight"), "sung words stay sung");
    }

    #[test]
    fn a_crew_listed_in_georgian_is_not_verses() {
        // Under "MGZAVREBI - Nana" (j4JBXFaRDas): the crew in English, then again in Georgian, which no role names.
        let told = "Production Company - Filmorium Pictures\nDirector/DoP/Producer - Zio Kol (Zviad Tsikolia)\n\
                    1 A.D. - Luka Kobidze\nLine Producer - Vazha Chikhradze\n1 Camera Assistant - Giorgi Phsitidze\n\
                    Focus Puller - Giorgi Pataridze\nCostumer - Irina Frau Laitadze\nGaffer - Giorgi Chophliani\n\n\
                    Actors - Mariam Eradze; Nukri Archvadze; Manana Nanitashvili\n\n\
                    კომპანია - Filmorium Pictures\nრეჟისორი/ოპერატორი/პროდიუსერი - ზვიად ციკოლია\n\
                    რეჟისორის ასისტენტი - ლუკა კობიძე\nლაინ-პროდიუსერი - ვაჟა ჩიხრაძე\n\
                    პირველი კამერა ასისტენტი - გიორგი ფსიტიძე\nმეორე კამერა ასისტენტი - დავით ხონელიძე\n\
                    ფოკუს-პულერი - გიორგი პატარიძე\nმხატვარი - მარია სიჩანინი\nკოსტუმერი - ირინა ფრაუ ლაითაძე\n\
                    გრიმი - ქრისტინა პეტროსიანი\nგამნათებელი - გიორგი ჩოფლიანი\n\n\
                    მსახიობები - მარიამ ერაძე; ნუკრი არჩვაძე; მანანა ნანიტაშვილი\n\n\n\
                    Follow us:\nhttps://www.facebook.com/BandMgzavrebi\nhttp://mgzavrebi.com";
        assert_eq!(verses(told), None);
        assert!(credits(told));
        let timed = "[00:05.00]კომპანია - Filmorium Pictures\n[00:09.00]ლაინ-პროდიუსერი - ვაჟა ჩიხრაძე\n\
                     [00:13.00]გრიმი - ქრისტინა პეტროსიანი\n[00:17.00]მსახიობები - მარიამ ერაძე; ნუკრი არჩვაძე";
        assert!(credits(timed), "credits once timed by ear are credits still");
        let song = "[00:05.00]ნანა, ნანა\n[00:09.00]სად წახვედი - ნანა\n[00:13.00]ღამე გრძელია\n[00:17.00]ნანა, ნანა";
        assert!(!credits(song));
        assert!(!credits("Nana nana my love\nwhere did you go\nthe night is long\nand so am I"));
    }

    #[test]
    fn a_song_reads_more_like_one_than_a_list_of_names() {
        let crew = (0..14).map(|i| format!("Job {i} - Some Name")).collect::<Vec<_>>().join("\n");
        let chorus =
            "Nana nana my love\nwhere did you go\n".repeat(4) + "the night is long\nand so am I\nnana nana my love";
        assert!(likeness(&crew) < LIKE_A_SONG, "{}", likeness(&crew));
        assert!(likeness(&chorus) > LIKE_A_SONG, "{}", likeness(&chorus));
    }

    #[test]
    fn a_long_run_of_lines_is_taken_whole() {
        let words: Vec<String> = (0..14).map(|i| format!("Line number {i} of the song")).collect();
        let told = format!("Listen: https://example.com\n\n{}\n\nSubscribe: https://example.com", words.join("\n"));
        assert_eq!(verses(&told), Some(words.join("\n")));
    }

    #[test]
    fn a_list_of_tracks_is_not_a_song_and_a_heading_is_not_sung() {
        let list: Vec<String> = (1..=15).map(|i| format!("{i}.\t\"Track {i}\"")).collect();
        assert_eq!(verses(&list.join("\n")), None);
        let words: Vec<String> = (0..13).map(|i| format!("Line number {i} of the song")).collect();
        assert_eq!(verses(&format!("letra:\n{}", words.join("\n"))), Some(words.join("\n")));
    }

    #[test]
    fn lines_with_times_become_timed() {
        let words: Vec<String> = (0..12).map(|i| format!("{}:{:02} Sing line {i}", i / 6, i * 10 % 60)).collect();
        let got = verses(&words.join("\n")).unwrap();
        assert!(got.starts_with("[00:00.00]Sing line 0\n[00:10.00]Sing line 1"), "{got}");
        assert!(got.ends_with("[01:50.00]Sing line 11"), "{got}");
    }

    #[test]
    fn replies_give_the_description_and_the_comments() {
        let next = json!({ "a": { "attributedDescription": { "content": "Told" } }, "b": [{
            "sectionIdentifier": "comment-item-section",
            "contents": [{ "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "T" } } } }] }] });
        assert_eq!(page(&next), ("Told".to_owned(), Some("T".to_owned())));
        let more = json!({ "m": [{ "payload": { "commentEntityPayload": { "properties": { "content": { "content": "Hi" } } } } }] });
        assert_eq!(comments(&more), (vec!["Hi".to_owned()], None));
        let more = json!({ "continuationItems": [
            { "replies": { "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "R" } } } } },
            { "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "N" } } } }] });
        assert_eq!(comments(&more).1.as_deref(), Some("N"));
    }

    #[test]
    #[ignore = "network"]
    fn asks_a_real_video() {
        let words = find("fJ9rUzIMcZQ").unwrap().unwrap();
        assert!(words.to_lowercase().contains("is this the real life"), "{words}");
    }
}
