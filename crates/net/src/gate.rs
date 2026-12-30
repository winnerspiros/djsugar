//! The one door every ask of the shared agent goes through: a hidden service's hosts are refused here, so no
//! search, stream, lyrics, tags, picture or token refresh of it reaches the network, whichever code asks.

use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The most services the gate tells apart.
pub const MOST: usize = 32;

/// A service as the gate knows it: its key and the host names its asks go to (a name also covers its subdomains).
#[derive(Clone, Debug)]
pub struct Hosts {
    pub key: String,
    pub hosts: Vec<String>,
}

struct Door {
    known: Vec<Hosts>,
    /// Hidden services by their place in `known`.
    hidden: u32,
}

static DOOR: RwLock<Door> = RwLock::new(Door { known: Vec::new(), hidden: 0 });
/// Whether hosts of no known service are refused too, so a test that drives the app reaches no network at all.
static SEALED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static ASKED: [AtomicU64; MOST] = [const { AtomicU64::new(0) }; MOST];
static REFUSED: [AtomicU64; MOST] = [const { AtomicU64::new(0) }; MOST];

fn door() -> std::sync::RwLockReadGuard<'static, Door> {
    DOOR.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tells the gate which hosts belong to which service; the app does it once, before its first ask.
pub fn know(services: &[Hosts]) {
    let mut d = DOOR.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    d.known = services.iter().take(MOST).cloned().collect();
}

/// Tells the gate of one more service, a mod's, or of new hosts for one it knows; false when it is full.
pub fn add(service: Hosts) -> bool {
    let mut d = DOOR.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(had) = d.known.iter_mut().find(|h| h.key == service.key) {
        *had = service;
        return true;
    }
    if d.known.len() >= MOST {
        return false;
    }
    d.known.push(service);
    true
}

/// Hides or shows a service.
pub fn set(key: &str, hidden: bool) {
    let mut d = DOOR.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(n) = d.known.iter().position(|h| h.key == key) else { return };
    let bit = 1u32 << n;
    d.hidden = if hidden { d.hidden | bit } else { d.hidden & !bit };
}

/// Whether `host` is one of `owner`'s: the same name or a subdomain of it.
pub fn owns(owner: &str, host: &str) -> bool {
    host == owner || host.strip_suffix(owner).is_some_and(|rest| rest.ends_with('.'))
}

/// The service a host belongs to, by its place.
fn whose(d: &Door, host: &str) -> Option<usize> {
    d.known.iter().position(|s| s.hosts.iter().any(|h| owns(h, host)))
}

/// Whether an ask to `host` may go out now, counted for the service it belongs to.
pub fn lets(host: &str) -> bool {
    let d = door();
    let Some(n) = whose(&d, host) else { return !SEALED.load(Ordering::Relaxed) };
    let open = d.hidden & (1u32 << n) == 0;
    let count = if open { &ASKED[n] } else { &REFUSED[n] };
    count.fetch_add(1, Ordering::Relaxed);
    open
}

/// Refuses every host no service claims as well, for a test that must make no ask of the network.
pub fn seal(on: bool) {
    SEALED.store(on, Ordering::Relaxed);
}

/// How many asks went out to a service, and how many the gate refused, since the app started.
pub fn counted(key: &str) -> (u64, u64) {
    let d = door();
    d.known
        .iter()
        .position(|h| h.key == key)
        .map_or((0, 0), |n| (ASKED[n].load(Ordering::Relaxed), REFUSED[n].load(Ordering::Relaxed)))
}

/// Why an ask was not made.
#[derive(Debug)]
pub struct Hidden(pub String);

impl std::fmt::Display for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} belongs to a hidden service", self.0)
    }
}

impl std::error::Error for Hidden {}

/// The gate as the shared agent runs it before each ask.
#[derive(Debug, Default)]
pub(crate) struct Gate;

impl ureq::middleware::Middleware for Gate {
    fn handle(
        &self,
        request: ureq::http::Request<ureq::SendBody>,
        next: ureq::middleware::MiddlewareNext,
    ) -> std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error> {
        let host = request.uri().host().unwrap_or_default().to_ascii_lowercase();
        if lets(&host) { next.handle(request) } else { Err(ureq::Error::Other(Box::new(Hidden(host)))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_service_is_never_asked_and_a_shown_one_is() {
        know(&[Hosts { key: "tube".into(), hosts: vec!["tube.test".into()] }]);
        set("tube", true);
        assert!(!lets("www.tube.test"));
        assert!(lets("other.test"));
        set("tube", false);
        assert!(lets("tube.test"));
        assert_eq!(counted("tube"), (1, 1));
    }

    #[test]
    fn a_subdomain_belongs_to_its_service_but_a_lookalike_does_not() {
        assert!(owns("youtube.com", "music.youtube.com"));
        assert!(owns("youtube.com", "youtube.com"));
        assert!(!owns("youtube.com", "notyoutube.com"));
    }
}
