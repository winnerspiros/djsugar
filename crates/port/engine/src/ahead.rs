//! Keeps what each deck plays next in memory: a phone short of memory pages out a song decoded a minute ago, and
//! the audio thread reading it back waits on the system for as long as that takes. A helper reads the next seconds
//! of each deck a page at a time instead, so the audio thread finds them there.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::track::Audio;
use crate::NUM_DECKS;

/// Seconds behind and ahead of the play position kept in memory: more than a buffer at the fastest tempo, and
/// more than the helper can be held up on a busy phone.
const BEHIND: f64 = 1.0;
const AHEAD: f64 = 8.0;
/// How often the helper reads the window again.
const EVERY: Duration = Duration::from_millis(100);
/// How often while no deck moves: the window stays in memory with a tenth of the wake-ups.
const STILL: Duration = Duration::from_secs(1);
/// Frames between reads: one in each 4 kB page of stems (16 bytes a frame), two in each of the audio's.
const STEP: usize = 256;

/// The audio thread's side: what each deck plays and where.
pub(crate) struct Feed {
    tx: rtrb::Producer<(usize, Option<Arc<Audio>>)>,
    at: Arc<[AtomicU64; NUM_DECKS]>,
    /// The audio last handed over for each deck, by address.
    sent: [usize; NUM_DECKS],
}

/// The helper's side; see [`start`].
pub(crate) struct Reader {
    rx: rtrb::Consumer<(usize, Option<Arc<Audio>>)>,
    at: Arc<[AtomicU64; NUM_DECKS]>,
}

pub(crate) fn pair() -> (Feed, Reader) {
    let (tx, rx) = rtrb::RingBuffer::new(NUM_DECKS * 4);
    let at = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
    (Feed { tx, at: at.clone(), sent: [0; NUM_DECKS] }, Reader { rx, at })
}

impl Feed {
    /// After a buffer: `audio` is on `deck`, playing at frame `pos`. True when it is new to the helper. A full
    /// queue (no helper) leaves it for the next buffer; the clone given back is not the last, the deck holds one.
    pub(crate) fn deck(&mut self, deck: usize, audio: Option<&Arc<Audio>>, pos: f64) -> bool {
        self.at[deck].store(pos.max(0.0).to_bits(), Ordering::Relaxed);
        let ptr = audio.map_or(0, |a| Arc::as_ptr(a) as usize);
        if ptr == self.sent[deck] {
            return false;
        }
        if self.tx.push((deck, audio.cloned())).is_ok() {
            self.sent[deck] = ptr;
        }
        true
    }
}

/// Starts the helper; it ends once the engine is gone.
pub(crate) fn start(reader: Reader) {
    let spawned = std::thread::Builder::new().name("audio-ahead".into()).spawn(move || run(reader));
    if let Err(e) = spawned {
        crate::note(&format!("audio: the helper that keeps what plays next in memory did not start: {e}"));
    }
}

fn run(mut reader: Reader) {
    let mut decks: [Option<Arc<Audio>>; NUM_DECKS] = Default::default();
    let mut last = [u64::MAX; NUM_DECKS];
    loop {
        let Some(moved) = pass(&mut reader, &mut decks, &mut last) else { return };
        std::thread::sleep(if moved { EVERY } else { STILL });
    }
}

/// Takes in what the decks hand over and reads their windows once: whether anything changed since the last pass
/// (new audio, a deck moved), or None once the engine is gone.
fn pass(reader: &mut Reader, decks: &mut [Option<Arc<Audio>>; NUM_DECKS], last: &mut [u64; NUM_DECKS]) -> Option<bool> {
    let mut moved = false;
    // Audio a deck lets go of is dropped here, so a song's memory is given back on this thread.
    while let Ok((deck, audio)) = reader.rx.pop() {
        decks[deck] = audio;
        moved = true;
    }
    if reader.rx.is_abandoned() {
        return None;
    }
    for (deck, audio) in decks.iter().enumerate() {
        let at = reader.at[deck].load(Ordering::Relaxed);
        if let Some(a) = audio {
            moved |= at != last[deck];
            std::hint::black_box(touch(a, f64::from_bits(at)));
        }
        last[deck] = at;
    }
    Some(moved)
}

/// Reads one frame a page of `audio` (and of its stems) around frame `pos`, so they are in memory; their sum,
/// so the reads are not left out.
pub(crate) fn touch(audio: &Audio, pos: f64) -> f32 {
    let rate = f64::from(audio.sample_rate);
    let from = (pos - BEHIND * rate).max(0.0) as usize;
    let to = ((pos + AHEAD * rate) as usize).min(audio.decoded());
    let mut sum = 0.0;
    let stems = audio.stems().map(|s| &**s);
    let upgrade = stems.and_then(crate::stems::Stems::ready_upgrade);
    let gains = [1.0; crate::stems::MAX_STEMS];
    for i in (from..to).step_by(STEP) {
        sum += audio.frame(i)[0];
        for s in stems.into_iter().chain(upgrade) {
            sum += s.mix(i, &gains, || [0.0; 2])[0];
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(seconds: f64) -> Arc<Audio> {
        Arc::new(Audio::from_frames(1000, vec![[1.0; 2]; (seconds * 1000.0) as usize]))
    }

    #[test]
    fn reads_a_page_at_a_time_around_the_play_position() {
        let a = audio(100.0);
        // From a second behind to eight ahead of 50 s at 1000 Hz: 9000 frames, one read in each 256.
        assert_eq!(touch(&a, 50_000.0), 9000f32.div_euclid(256.0) + 1.0);
        // Past the end, nothing.
        assert_eq!(touch(&a, 200_000.0), 0.0);
    }

    #[test]
    fn rests_longer_while_no_deck_moves() {
        let (mut feed, mut reader) = pair();
        let (mut decks, mut last) = (Default::default(), [u64::MAX; NUM_DECKS]);
        assert_eq!(pass(&mut reader, &mut decks, &mut last), Some(false), "nothing loaded");
        let a = audio(10.0);
        feed.deck(0, Some(&a), 100.0);
        assert_eq!(pass(&mut reader, &mut decks, &mut last), Some(true), "a song came");
        feed.deck(0, Some(&a), 100.0);
        assert_eq!(pass(&mut reader, &mut decks, &mut last), Some(false), "paused");
        feed.deck(0, Some(&a), 164.0);
        assert_eq!(pass(&mut reader, &mut decks, &mut last), Some(true), "playing");
        drop(feed);
        assert_eq!(pass(&mut reader, &mut decks, &mut last), None);
    }

    #[test]
    fn hands_each_decks_audio_over_once_and_ends_with_the_engine() {
        let (mut feed, mut reader) = pair();
        let a = audio(1.0);
        assert!(feed.deck(0, Some(&a), 0.0));
        assert!(!feed.deck(0, Some(&a), 10.0), "the same audio is not sent again");
        assert!(feed.deck(0, None, 0.0), "an empty deck is sent");
        assert_eq!(reader.rx.pop().map(|(d, a)| (d, a.is_some())).ok(), Some((0, true)));
        assert_eq!(reader.rx.pop().map(|(d, a)| (d, a.is_some())).ok(), Some((0, false)));
        assert_eq!(Arc::strong_count(&a), 1, "the helper's copy is let go of on its side");
        drop(feed);
        assert!(reader.rx.is_abandoned());
    }
}
