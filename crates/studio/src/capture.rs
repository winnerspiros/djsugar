//! What a strip puts out while the song plays, kept to the frame: the audio thread writes it with the place in the
//! song each stretch belongs to, another thread takes it away. Neither waits for the other.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Frames kept until they are taken: over a second at any rate.
const RING: usize = 1 << 17;
/// Places noted until they are read; one is noted at every start, jump and time round the loop.
const MARKS: usize = 256;

/// One strip listened to. Its frames are counted from 0; a [`Mark`] says where in the song a run of them lies.
#[derive(Debug)]
pub struct Capture {
    strip: u16,
    ring: [Box<[AtomicU32]>; 2],
    written: AtomicU64,
    marks: Box<[(AtomicU64, AtomicU64)]>,
    marked: AtomicU64,
}

/// From frame `count` of a [`Capture`] on, the sound is the song's from its sample `at`, up to the next mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub count: u64,
    pub at: u64,
}

/// Where a reader has got to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Taken {
    frames: u64,
    marks: u64,
}

impl Capture {
    /// Listens to the strip the engine knows as `strip` (0 the master).
    pub fn new(strip: u16) -> Self {
        let ring = || (0..RING).map(|_| AtomicU32::new(0)).collect();
        Self {
            strip,
            ring: [ring(), ring()],
            written: AtomicU64::new(0),
            marks: (0..MARKS).map(|_| Default::default()).collect(),
            marked: AtomicU64::new(0),
        }
    }

    pub fn strip(&self) -> u16 {
        self.strip
    }

    /// The frames written in all.
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    /// Moves what came since `taken` to the end of `frames` and `marks`. A reader more than the ring behind finds
    /// silence for what it missed, so what follows still lies where it should.
    pub fn take(&self, taken: &mut Taken, frames: &mut Vec<[f32; 2]>, marks: &mut Vec<Mark>) {
        let marked = self.marked.load(Ordering::Acquire);
        for n in taken.marks.max(marked.saturating_sub(MARKS as u64))..marked {
            let (count, at) = &self.marks[n as usize % MARKS];
            marks.push(Mark { count: count.load(Ordering::Relaxed), at: at.load(Ordering::Relaxed) });
        }
        let written = self.written();
        // Half of the ring is left to the writer while this reads.
        let from = taken.frames.max(written.saturating_sub(RING as u64 / 2));
        frames.resize(frames.len() + (from - taken.frames) as usize, [0.0; 2]);
        frames.extend((from..written).map(|n| {
            let k = n as usize % RING;
            [0, 1].map(|side| f32::from_bits(self.ring[side][k].load(Ordering::Relaxed)))
        }));
        *taken = Taken { frames: written, marks: marked };
    }
}

/// The audio thread's end of a [`Capture`].
#[derive(Debug)]
pub(crate) struct Writer {
    pub(crate) to: std::sync::Arc<Capture>,
    /// The song's sample the next frame has if the song runs on; none before the first and after a stop.
    next: Option<u64>,
}

impl Writer {
    pub(crate) fn new(to: std::sync::Arc<Capture>) -> Self {
        Self { to, next: None }
    }

    /// Writes frames whose first is the song's sample `at`.
    pub(crate) fn put(&mut self, at: u64, left: &[f32], right: &[f32]) {
        let c = &*self.to;
        let count = c.written.load(Ordering::Relaxed);
        if self.next != Some(at) {
            let n = c.marked.load(Ordering::Relaxed);
            let (a, b) = &c.marks[n as usize % MARKS];
            a.store(count, Ordering::Relaxed);
            b.store(at, Ordering::Relaxed);
            c.marked.store(n + 1, Ordering::Release);
        }
        for (ring, x) in c.ring.iter().zip([left, right]) {
            for (i, v) in x.iter().enumerate() {
                ring[(count as usize + i) % RING].store(v.to_bits(), Ordering::Relaxed);
            }
        }
        self.next = Some(at + left.len() as u64);
        c.written.store(count + left.len() as u64, Ordering::Release);
    }

    /// The song stands still: what comes next begins anew.
    pub(crate) fn pause(&mut self) {
        self.next = None;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::fx::{EffectKind, EffectSpec};
    use crate::project::{Clip, TrackSource};
    use crate::rt_guard::assert_no_alloc;
    use crate::{Bank, Command, PPQ, Project, Sample, Setup, connect};

    #[test]
    fn each_run_of_the_song_is_marked_and_a_slow_reader_stays_in_step() {
        let c = Arc::new(Capture::new(3));
        let mut w = Writer::new(c.clone());
        let block = |from: usize| (0..100).map(|i| (from + i) as f32).collect::<Vec<_>>();
        w.put(500, &block(0), &block(0));
        w.put(600, &block(100), &block(100));
        w.put(50, &block(200), &block(200));
        let (mut taken, mut x, mut marks) = (Taken::default(), Vec::new(), Vec::new());
        c.take(&mut taken, &mut x, &mut marks);
        assert_eq!(marks, [Mark { count: 0, at: 500 }, Mark { count: 200, at: 50 }]);
        assert!(x.iter().enumerate().all(|(i, f)| *f == [i as f32; 2]) && x.len() == 300);
        for k in 3..3 + RING / 100 {
            w.put(150 + (k as u64 - 3) * 100, &block(k * 100), &block(k * 100));
        }
        c.take(&mut taken, &mut x, &mut marks);
        assert_eq!((x.len() as u64, marks.len()), (c.written(), 2));
        assert!(x[300] == [0.0; 2] && x.last() == Some(&[x.len() as f32 - 1.0; 2]), "missed, then in its place");
    }

    /// Counts how often it is asked, and gives a steady sound.
    #[derive(Debug)]
    struct Steady(Arc<AtomicU64>);

    impl crate::engine::Input for Steady {
        fn add(&mut self, left: &mut [f32], right: &mut [f32]) {
            self.0.fetch_add(1, Ordering::Relaxed);
            left.iter_mut().chain(right).for_each(|v| *v += 0.25);
        }
    }

    #[test]
    fn an_outside_sound_is_taken_once_a_buffer_and_goes_through_the_strip_unbroken() {
        let mut p = Project::new("S");
        let bus = p.add_bus("Mic");
        p.strip_mut(bus).unwrap().flip = true;
        // A loop so short that it cuts every buffer up.
        p.looped = Some((0, PPQ / 100));
        let (studio, mut engine) = connect(&p, &Bank::default(), Setup::new(48_000.0));
        let asked = Arc::new(AtomicU64::new(0));
        studio.play_in(Some((bus, Box::new(Steady(asked.clone())))));
        studio.send(Command::Looping(true));
        studio.play();
        let mut out = vec![0.0; 2048];
        engine.process(&mut out, 2);
        assert_no_alloc(|| (0..5).for_each(|_| engine.process(&mut out, 2)));
        assert_eq!(asked.load(Ordering::Relaxed), 6);
        assert!(out.iter().all(|v| (v + 0.25).abs() < 1e-6), "upside down, without a gap");
        studio.play_in(None);
        engine.process(&mut out, 2);
        engine.process(&mut out, 2);
        assert!(out.iter().all(|v| *v == 0.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn a_strip_is_kept_as_it_sounds_with_its_late_effects_counted_out() {
        let mut p = Project::new("S");
        let t = p.add_track("Ramp", TrackSource::Audio);
        let mut bank = Bank::default();
        bank.insert(1, Sample::mono(48_000.0, (0..96_000).map(|i| i as f32 * 1e-6).collect()));
        p.track_mut(t).unwrap().clips.push(Clip::audio(0, 4 * PPQ, 1));
        p.strip_mut(t).unwrap().inserts.push(EffectSpec::new(EffectKind::Limiter));
        p.strip_mut(t).unwrap().gain_db = 0.0;
        p.looped = Some((PPQ, 2 * PPQ));
        let (studio, mut engine) = connect(&p, &bank, Setup::new(48_000.0));
        let c = Arc::new(Capture::new(t));
        studio.capture(vec![c.clone()]);
        studio.send(Command::Looping(true));
        studio.play();
        let mut out = vec![0.0; 1024];
        // Orders allocate nothing on the way in; then a beat and a half, and round again.
        engine.process(&mut out, 2);
        assert_no_alloc(|| (0..120).for_each(|_| engine.process(&mut out, 2)));
        studio.stop();
        let (mut taken, mut x, mut marks) = (Taken::default(), Vec::new(), Vec::new());
        engine.process(&mut out, 2);
        c.take(&mut taken, &mut x, &mut marks);
        assert!(marks.len() >= 2 && marks[0].at == 0, "{marks:?}");
        for (k, m) in marks.iter().enumerate() {
            let end = marks.get(k + 1).map_or(c.written(), |n| n.count);
            // A place in the middle of the run, away from where the loop leads over.
            let (n, at) = ((m.count + end) / 2, m.at + (end - m.count) / 2);
            let want = at as f32 * 1e-6;
            assert!(end - m.count < 1000 || (x[n as usize][0] - want).abs() < 3e-6, "run {k}: {m:?}");
            if k > 0 {
                // However late the strip, each time round starts on the loop's first frame and the one before ends
                // on its last.
                assert_eq!((m.at, marks[k - 1].at + m.count - marks[k - 1].count), (24_000, 48_000), "run {k}");
            }
        }
        studio.capture(Vec::new());
        engine.process(&mut out, 2);
        studio.collect();
        assert_eq!(Arc::strong_count(&c), 1, "let go of on this side");
    }
}
