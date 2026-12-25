//! LRCLIB: free synced lyrics, no key. An exact lookup by artist, title and
//! length first, then a search whose closest timed match is taken.

use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, read};
use crate::{Error, Result};

const API: &str = "https://lrclib.net/api";
const AGENT: &str = "djsugar (https://github.com/winnerspiros/djsugar)";
const TIMEOUT: Duration = Duration::from_secs(12);
/// Seconds a search hit's length may differ from the track's and still count.
const SLACK: f64 = 4.0;

/// Lyrics for a track as LRC text: synced when LRCLIB has them, else plain.
/// None when LRCLIB has nothing for it.
pub fn find(artist: &str, title: &str, seconds: f64) -> Result<Option<String>> {
    let (a, t) = (crate::soundcloud::encode(artist.trim()), crate::soundcloud::encode(title.trim()));
    if title.trim().is_empty() {
        return Ok(None);
    }
    let exact = format!("{API}/get?artist_name={a}&track_name={t}&duration={}", seconds.round() as u64);
    // The exact lookup takes lengths of a second to an hour only, and refuses the rest.
    if !artist.trim().is_empty() && (1.0..=3600.0).contains(&seconds.round()) {
        match get(&exact) {
            Ok(v) => {
                if let Some(text) = text(&v) {
                    return Ok(Some(text));
                }
            }
            Err(Error::Status(400 | 404)) => {}
            Err(e) => return Err(e),
        }
    }
    let q = if artist.trim().is_empty() { format!("q={t}") } else { format!("track_name={t}&artist_name={a}") };
    let v = get(&format!("{API}/search?{q}"))?;
    if let Some(found) = best(&v, seconds) {
        return Ok(Some(found));
    }
    if artist.trim().is_empty() {
        return Ok(None);
    }
    // Names that are not quite the record's own still turn up in a search of everything.
    let v = get(&format!("{API}/search?q={a}+{t}"))?;
    Ok(best(&v, seconds))
}

/// Lookups that may be out at once: LRCLIB answers a burst of them with 429 to all.
const AT_ONCE: usize = 2;
/// How long LRCLIB is left alone after it says too many or is down, when it gives no `Retry-After`.
const REST: Duration = Duration::from_secs(60);
/// The longest `Retry-After` heeded: a longer one is taken as this.
const REST_MOST: Duration = Duration::from_secs(600);

static OUT: (std::sync::Mutex<usize>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());
/// Since when and how long LRCLIB is left alone.
static RESTING: std::sync::Mutex<Option<(std::time::Instant, Duration)>> = std::sync::Mutex::new(None);
/// The least time between two asks begun: lrclib counts asks a second, and a burst of a song's spellings ran into
/// its limit and a minute's rest for every song after.
const GAP: Duration = Duration::from_millis(300);
static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Answers lately had, by address: a song's lyrics are looked for in rounds, and the last asks the same searches
/// again with no length to go by. Kept, they are not asked twice; the oldest go past [`REMEMBERED`].
const REMEMBERED: usize = 64;
static ANSWERS: std::sync::Mutex<Vec<(String, std::result::Result<Value, u16>)>> = std::sync::Mutex::new(Vec::new());

fn get(url: &str) -> Result<Value> {
    let remembered = ANSWERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, answer)) = remembered.iter().find(|(u, _)| u == url) {
        return answer.clone().map_err(Error::Status);
    }
    drop(remembered);
    let got = ask(url);
    let kept = match &got {
        Ok(v) => Some(Ok(v.clone())),
        Err(Error::Status(s @ (400 | 404))) => Some(Err(*s)),
        _ => None,
    };
    if let Some(answer) = kept {
        let mut remembered = ANSWERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if remembered.len() >= REMEMBERED {
            remembered.drain(..1);
        }
        remembered.push((url.to_owned(), answer));
    }
    got
}

fn ask(url: &str) -> Result<Value> {
    let resting = |at: &Option<(std::time::Instant, Duration)>| at.is_some_and(|(t, d)| t.elapsed() < d);
    if resting(&RESTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
        return Err(Error::Status(429));
    }
    let (count, freed) = &OUT;
    {
        let mut n = count.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while *n >= AT_ONCE {
            n = freed.wait(n).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        // A rest may have begun while this ask waited its turn.
        if resting(&RESTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
            drop(n);
            freed.notify_one();
            return Err(Error::Status(429));
        }
        *n += 1;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(wait) = last.map(|t| GAP.saturating_sub(t.elapsed())) {
            std::thread::sleep(wait);
        }
        *last = Some(std::time::Instant::now());
    }
    let resp = agent()
        .get(url)
        .header("User-Agent", AGENT)
        .config()
        .timeout_connect(Some(crate::REACH_LYRICS))
        .timeout_global(Some(TIMEOUT))
        .build()
        .call();
    let after = resp.as_ref().ok().and_then(|r| r.headers().get("retry-after")?.to_str().ok().map(str::to_owned));
    let got = read(resp);
    *count.lock().unwrap_or_else(std::sync::PoisonError::into_inner) -= 1;
    freed.notify_one();
    match got? {
        (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
        (s @ (429 | 503), _) => {
            let rest = after.as_deref().and_then(|v| retry_after(v, std::time::SystemTime::now())).unwrap_or(REST);
            let mut at = RESTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !resting(&at) {
                crate::note(&format!("lrclib: answered {s}; resting {} s", rest.as_secs()));
            }
            *at = Some((std::time::Instant::now(), rest));
            Err(Error::Status(s))
        }
        (s, _) => Err(Error::Status(s)),
    }
}

/// How long a `Retry-After` value asks to wait from `now`: whole seconds or an HTTP date, at most [`REST_MOST`]
/// and at least a second.
fn retry_after(value: &str, now: std::time::SystemTime) -> Option<Duration> {
    let v = value.trim();
    let secs = match v.parse::<u64>() {
        Ok(n) => n,
        Err(_) => {
            let unix = now.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            http_date(v)?.saturating_sub(unix)
        }
    };
    Some(Duration::from_secs(secs.clamp(1, REST_MOST.as_secs())))
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Seconds since 1970 of an IMF-fixdate such as `Sun, 06 Nov 1994 08:49:37 GMT`.
fn http_date(v: &str) -> Option<u64> {
    let mut it = v.split_whitespace().skip(1);
    let day: u64 = it.next()?.parse().ok()?;
    let name = it.next()?;
    let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(name))? as u64 + 1;
    let year: u64 = it.next()?.parse().ok()?;
    let mut hms = it.next()?.split(':').map(|n| n.parse::<u64>().ok());
    let (h, m, s) = (hms.next()??, hms.next()??, hms.next()??);
    if !(1..=31).contains(&day) || year < 1970 || h > 23 || m > 59 || s > 60 {
        return None;
    }
    // Days since 1970 by the civil calendar (Howard Hinnant's days_from_civil).
    let (y, mo) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * mo + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;
    Some(days * 86_400 + h * 3600 + m * 60 + s)
}

/// A record's lyrics: the synced ones, else the plain.
fn text(v: &Value) -> Option<String> {
    let pick = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    pick("syncedLyrics").or_else(|| pick("plainLyrics"))
}

/// The search hit nearest the track's length, synced ones first.
fn best(v: &Value, seconds: f64) -> Option<String> {
    let hits = v.as_array()?;
    let near = |h: &&Value| h["duration"].as_f64().is_none_or(|d| seconds <= 0.0 || (d - seconds).abs() <= SLACK);
    let synced = |h: &&Value| h["syncedLyrics"].as_str().is_some_and(|s| !s.trim().is_empty());
    hits.iter().filter(near).find(synced).or_else(|| hits.iter().find(near)).and_then(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_takes_seconds_or_a_date_and_is_capped() {
        let now = std::time::UNIX_EPOCH + Duration::from_secs(784_111_777);
        assert_eq!(http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777));
        assert_eq!(retry_after("120", now), Some(Duration::from_secs(120)));
        assert_eq!(retry_after("Sun, 06 Nov 1994 08:50:07 GMT", now), Some(Duration::from_secs(30)));
        assert_eq!(retry_after("Sun, 06 Nov 1994 08:00:00 GMT", now), Some(Duration::from_secs(1)), "a date gone by");
        assert_eq!(retry_after("86400", now), Some(REST_MOST));
        assert_eq!(retry_after("soon", now), None);
    }

    #[test]
    fn picks_synced_near_length() {
        let v: Value = serde_json::from_str(
            r#"[{"duration":300,"syncedLyrics":"[00:01.00]far"},
                {"duration":181,"plainLyrics":"plain"},
                {"duration":182,"syncedLyrics":"[00:01.00]near","plainLyrics":"p"}]"#,
        )
        .unwrap();
        assert_eq!(best(&v, 180.0).as_deref(), Some("[00:01.00]near"));
        let v: Value = serde_json::from_str(r#"[{"duration":181,"plainLyrics":"plain"}]"#).unwrap();
        assert_eq!(best(&v, 180.0).as_deref(), Some("plain"));
        assert_eq!(best(&v, 500.0), None);
    }

    #[test]
    #[ignore = "network"]
    fn live_lookup() {
        let l = find("Daft Punk", "One More Time", 320.0).unwrap().unwrap();
        assert!(l.contains('['), "{l}");
    }
}
