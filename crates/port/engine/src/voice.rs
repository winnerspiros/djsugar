//! A sound source the app hands the engine whole, played into the main mix beside the decks: the Create
//! studio's engine. It arrives over a wait-free queue; one replaced goes back over another to be freed here.

/// Something that fills a stereo buffer on the audio thread, without allocating or locking.
pub trait Voice: Send {
    /// Adds nothing: writes this buffer's frames over `left` and `right`.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);

    /// Where its own transport is as the next buffer starts, while it plays: the MIDI clock follows it then.
    fn transport(&self) -> Option<Transport> {
        None
    }
}

/// A voice's song position: beats from its start, its tempo, and seconds from its start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    pub beat: f64,
    pub tempo: f64,
    pub seconds: f64,
}

type Boxed = Box<dyn Voice>;

/// The app's end, for [`crate::AudioEngine::set_voice`].
pub(crate) struct VoiceInput {
    incoming: rtrb::Producer<Option<Boxed>>,
    done: rtrb::Consumer<Boxed>,
}

impl VoiceInput {
    /// Puts `voice` in the main mix (or takes the one there out), freeing any the engine let go of.
    pub(crate) fn send(&mut self, voice: Option<Boxed>) {
        while self.done.pop().is_ok() {}
        let _ = self.incoming.push(voice);
    }
}

/// The engine's end: the voice playing and its buffers.
pub(crate) struct Voices {
    now: Option<Boxed>,
    incoming: rtrb::Consumer<Option<Boxed>>,
    done: rtrb::Producer<Boxed>,
    left: Vec<f32>,
    right: Vec<f32>,
    frames: usize,
}

impl Voices {
    pub(crate) fn new(block: usize) -> (Self, VoiceInput) {
        let (tx, incoming) = rtrb::RingBuffer::new(4);
        let (done, done_rx) = rtrb::RingBuffer::new(8);
        let v = Voices { now: None, incoming, done, left: vec![0.0; block], right: vec![0.0; block], frames: 0 };
        (v, VoiceInput { incoming: tx, done: done_rx })
    }

    /// Takes a new voice if one came and renders this buffer's `frames`.
    pub(crate) fn fill(&mut self, frames: usize) {
        while let Ok(v) = self.incoming.pop() {
            if let Some(old) = std::mem::replace(&mut self.now, v) {
                // A full queue means the app is not collecting: keeping it beats freeing it here.
                if let Err(rtrb::PushError::Full(old)) = self.done.push(old) {
                    std::mem::forget(old);
                }
            }
        }
        self.frames = frames.min(self.left.len());
        match &mut self.now {
            Some(v) => v.render(&mut self.left[..self.frames], &mut self.right[..self.frames]),
            None => self.frames = 0,
        }
    }

    /// The playing voice's transport, if it has one running.
    pub(crate) fn transport(&self) -> Option<Transport> {
        self.now.as_ref()?.transport()
    }

    /// Frame `f` of the buffer last filled; silence past it or with no voice.
    #[inline]
    pub(crate) fn at(&self, f: usize) -> [f32; 2] {
        if f < self.frames {
            [self.left[f], self.right[f]]
        } else {
            [0.0; 2]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dc(f32);

    impl Voice for Dc {
        fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
            left.fill(self.0);
            right.fill(-self.0);
        }
    }

    #[test]
    fn a_voice_sent_is_heard_and_a_replaced_one_comes_back() {
        let (mut v, mut input) = Voices::new(64);
        v.fill(32);
        assert_eq!(v.at(0), [0.0; 2], "silence before any voice");
        input.send(Some(Box::new(Dc(0.5))));
        v.fill(32);
        assert_eq!((v.at(31), v.at(32)), ([0.5, -0.5], [0.0; 2]));
        input.send(Some(Box::new(Dc(0.25))));
        v.fill(16);
        assert_eq!(v.at(3), [0.25, -0.25]);
        assert!(input.done.pop().is_ok(), "the first voice is back to be freed");
        input.send(None);
        v.fill(16);
        assert_eq!(v.at(0), [0.0; 2]);
    }
}
