//! The NPU holds only so many compiled contexts at once: an S23 Ultra's took Beat This! and HTDemucs, but HTDemucs
//! failed to load (QNN 1002, then 1011) beside the restorer too. So models on it let go of their context once idle
//! for [`GRACE`], and idle ones are let go before a big one loads; each opens again from its cached context in <1 s.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Once;
use std::time::Duration;

/// How long a model's NPU context stays after its last run: past its job's turn, not across the next job's.
pub(crate) const GRACE: Duration = Duration::from_secs(10);

/// A model that may let its NPU context go: true if it held one, unused for at least the given time, and let it go.
type LetGo = fn(Duration) -> bool;

/// Every model that can hold an NPU context, and whether [`reap`] lets it go after [`GRACE`] (HTDemucs keeps its
/// own longer wait between stems jobs).
const HOLDERS: [(&str, LetGo, bool); 3] = [
    ("the restorer", crate::restore::net::let_go_npu, true),
    ("Beat This!", crate::beatthis::let_go_npu, true),
    ("HTDemucs", crate::separation::let_go_npu, false),
];

/// Whether DJ Sugar's own models (v2) are taken before the published ones where their parts are on hand.
static OWN: AtomicBool = AtomicBool::new(false);

/// Takes DJ Sugar's own models (v2) first from the next load on, or not.
pub fn set_own(on: bool) {
    OWN.store(on, Relaxed);
}

/// Whether DJ Sugar's own models are taken first.
pub fn own() -> bool {
    OWN.load(Relaxed)
}

/// The NPU parts in `dir` a model tries in turn: its own model's (`v2`) while [`own`] and on hand, then `v1`'s.
#[cfg(target_os = "android")]
pub(crate) fn parts(dir: &std::path::Path, v1: &'static str, v2: &'static str) -> Vec<&'static str> {
    let on_hand = |f: &str| dir.join(f).is_file();
    [v2, v1].into_iter().filter(|f| on_hand(f) && (*f == v1 || own())).collect()
}

/// Lets go of the contexts no job uses now, but `who`'s own, with a line naming them; their names.
pub(crate) fn make_room(who: &str) -> Vec<&'static str> {
    let gone: Vec<&str> =
        HOLDERS.iter().filter(|(name, go, _)| *name != who && go(Duration::ZERO)).map(|(name, ..)| *name).collect();
    if !gone.is_empty() {
        crate::note(&format!("npu: let go of {} to make room for {who}", gone.join(", ")));
    }
    gone
}

/// `open` for `who`, with the idle contexts let go and `open` tried once more where the NPU was full.
pub(crate) fn open<T>(who: &str, mut open: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    start_reaping();
    open().or_else(|e| {
        if !full(&e) {
            return Err(e);
        }
        crate::note(&format!("npu: {who} did not load beside the others ({e}), trying once more with room made"));
        make_room(who);
        open()
    })
}

/// Lets go of the contexts unused for [`GRACE`], every few seconds from the first NPU load on.
fn start_reaping() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        #[cfg(target_os = "android")]
        djsugar_infer::qnn::notes_to(|l| crate::note(&format!("npu: {l}")));
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(2));
            for (name, go, _) in HOLDERS.iter().filter(|h| h.2) {
                if go(GRACE) {
                    crate::note(&format!("npu: let go of {name} after {} s unused", GRACE.as_secs()));
                }
            }
        });
    });
}

/// The NPU loads' lines since last asked; none off a phone.
pub(crate) fn take_loads() -> Vec<String> {
    #[cfg(target_os = "android")]
    return djsugar_infer::qnn::take_loads();
    #[cfg(not(target_os = "android"))]
    Vec::new()
}

/// Why the NPU was given up for this run, if it was; never off a phone.
pub(crate) fn given_up() -> Option<String> {
    #[cfg(target_os = "android")]
    return djsugar_infer::qnn::given_up();
    #[cfg(not(target_os = "android"))]
    None
}

/// Whether a load's error says the NPU is full, not that it restarted (recovered from in `djsugar_infer::qnn`).
#[cfg(target_os = "android")]
pub(crate) fn full(e: &str) -> bool {
    djsugar_infer::qnn::full(e)
}

#[cfg(not(target_os = "android"))]
pub(crate) fn full(_e: &str) -> bool {
    true
}
