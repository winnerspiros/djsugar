//! Links to a source's files got ahead of a tap, any source's: where the file goes, its address, its length and
//! until when it lasts. Its front is got with it, so the tap's download asks nothing of the source's site and
//! starts with the front in.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::http::{agent, front_file, net};
use crate::{Error, Result};

/// Bytes of a file's front got ahead of a tap.
pub const FRONT: u64 = 256 * 1024;
/// Links kept at most.
const KEPT: usize = 64;

#[derive(Clone, Debug)]
struct Kept {
    to: PathBuf,
    url: String,
    total: u64,
    until: Instant,
}

static LINKS: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

fn links() -> std::sync::MutexGuard<'static, Vec<Kept>> {
    LINKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps the link to the file of `total` bytes that goes to `to`, for `lasts`.
pub fn keep(to: &Path, url: &str, total: u64, lasts: Duration) {
    let mut kept = links();
    kept.retain(|k| k.to != to && k.until > Instant::now());
    if kept.len() >= KEPT {
        kept.remove(0);
    }
    kept.push(Kept { to: to.to_owned(), url: url.to_owned(), total, until: Instant::now() + lasts });
}

/// The link kept for a file of `dir` named `stem`, any extension, while it lasts: where it goes, its address
/// and its length. Taken once.
pub fn take(dir: &Path, stem: &str) -> Option<(PathBuf, String, u64)> {
    let mut kept = links();
    let i = kept.iter().position(|k| {
        k.until > Instant::now() && k.to.parent() == Some(dir) && k.to.file_stem().is_some_and(|s| s == stem)
    })?;
    let k = kept.remove(i);
    Some((k.to, k.url, k.total))
}

/// Whether a link lasting is kept for a file named `stem` in `dir`.
pub fn kept(dir: &Path, stem: &str) -> bool {
    links()
        .iter()
        .any(|k| k.until > Instant::now() && k.to.parent() == Some(dir) && k.to.file_stem().is_some_and(|s| s == stem))
}

/// Gets the front of the file at `url` that goes to `to`, its length told by the same answer, and keeps the
/// link for `lasts`: the bytes got. One ask, a quarter megabyte.
pub fn front(url: &str, headers: &[(&str, &str)], to: &Path, lasts: Duration) -> Result<u64> {
    let began = Instant::now();
    let mut req = agent().get(url).header("Range", &format!("bytes=0-{}", FRONT - 1));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let mut resp = req.config().timeout_global(Some(Duration::from_secs(20))).build().call().map_err(net)?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(Error::Status(status));
    }
    let told = |h: &str| resp.headers().get(h).and_then(|v| v.to_str().ok()).map(str::to_owned);
    // A server that ignores the range answers 200 with the whole file: its length is the body's.
    let total = match (status, told("content-range"), told("content-length")) {
        (206, Some(r), _) => r.rsplit('/').next().and_then(|t| t.parse().ok()),
        (_, _, Some(n)) => n.parse().ok(),
        _ => None,
    };
    let total: u64 = total.ok_or(Error::Parse("no length"))?;
    let mut got = Vec::new();
    resp.body_mut().with_config().limit(FRONT.min(total)).reader().read_to_end(&mut got).map_err(net)?;
    got.truncate(FRONT.min(total) as usize);
    let keep_at = front_file(to, total);
    let tmp = keep_at.with_extension("front.part");
    std::fs::write(&tmp, &got).map_err(net)?;
    std::fs::rename(&tmp, &keep_at).map_err(net)?;
    keep(to, url, total, lasts);
    crate::note(&format!(
        "{}: first bytes in {} ms, {} kB of {} kB got ahead",
        to.file_name().and_then(|n| n.to_str()).unwrap_or(""),
        began.elapsed().as_millis(),
        got.len() / 1000,
        total / 1000
    ));
    Ok(got.len() as u64)
}

/// Downloads a file whose link was got ahead, by its kept link, the front got with it in; `None` when no link
/// lasting is kept, `Some` of the download's end otherwise (a failed one is the caller's to ask afresh).
pub fn download_kept(
    dir: &Path,
    stem: &str,
    headers: &[(&str, &str)],
    progress: crate::Progress<'_>,
) -> Option<Result<PathBuf>> {
    let (to, url, total) = take(dir, stem)?;
    crate::note(&format!("{stem}: its link was got ahead, nothing asked of its site"));
    Some(crate::http::download(&url, headers, &to, Some(total), 4, progress).map(|_| to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_link_is_taken_once_by_its_name_while_it_lasts() {
        let dir = Path::new("ahead-test");
        keep(&dir.join("sc1.mp3"), "https://a/1", 10, Duration::from_secs(60));
        keep(&dir.join("sc2.mp3"), "https://a/2", 20, Duration::ZERO);
        assert!(kept(dir, "sc1"));
        assert!(!kept(dir, "sc2"), "run out");
        assert_eq!(take(dir, "sc1").map(|t| (t.1, t.2)), Some(("https://a/1".into(), 10)));
        assert!(take(dir, "sc1").is_none(), "taken once");
        assert!(take(Path::new("elsewhere"), "sc1").is_none());
    }
}
