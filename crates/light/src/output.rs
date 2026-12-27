//! Routes the patch's universes to the outputs that carry them.

use crate::Frame;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Anything that can put a universe on the wire.
pub trait Output: Send {
    fn send(&mut self, universe: u16, frame: &Frame) -> std::io::Result<()>;
}

impl Output for crate::artnet::Sender {
    fn send(&mut self, universe: u16, frame: &Frame) -> std::io::Result<()> {
        crate::artnet::Sender::send(self, universe & 0x7fff, frame)
    }
}

impl Output for crate::sacn::Sender {
    fn send(&mut self, universe: u16, frame: &Frame) -> std::io::Result<()> {
        crate::sacn::Sender::send(self, universe.saturating_add(1), frame)
    }
}

impl Output for crate::usb::Serial {
    fn send(&mut self, _: u16, frame: &Frame) -> std::io::Result<()> {
        crate::usb::Serial::send(self, frame)
    }
}

/// Unchanged universes are sent again after this, as receivers time out without data.
const KEEP_ALIVE: Duration = Duration::from_millis(800);

struct Route {
    universe: u16,
    output: Box<dyn Output>,
    last: Option<(Frame, Instant)>,
}

#[derive(Default)]
pub struct Router {
    routes: Vec<Route>,
}

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let u: Vec<u16> = self.routes.iter().map(|r| r.universe).collect();
        f.debug_struct("Router").field("universes", &u).finish()
    }
}

impl Router {
    pub fn route(&mut self, universe: u16, output: Box<dyn Output>) {
        self.routes.push(Route { universe, output, last: None });
    }

    /// Sends what changed (or is due again); returns the errors of failed outputs.
    pub fn send(&mut self, frames: &BTreeMap<u16, Frame>, now: Instant) -> Vec<std::io::Error> {
        let blank = [0; crate::SLOTS];
        let mut errors = Vec::new();
        for r in &mut self.routes {
            let frame = frames.get(&r.universe).unwrap_or(&blank);
            let due = r.last.as_ref().is_none_or(|(f, at)| f != frame || now.duration_since(*at) >= KEEP_ALIVE);
            if due {
                match r.output.send(r.universe, frame) {
                    Ok(()) => r.last = Some((*frame, now)),
                    Err(e) => errors.push(e),
                }
            }
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Count(Arc<Mutex<usize>>);

    impl Output for Count {
        fn send(&mut self, _: u16, _: &Frame) -> std::io::Result<()> {
            *self.0.lock().unwrap() += 1;
            Ok(())
        }
    }

    #[test]
    fn only_changes_and_keep_alives_are_sent() {
        let n = Arc::new(Mutex::new(0));
        let mut r = Router::default();
        r.route(0, Box::new(Count(n.clone())));
        let mut frames = BTreeMap::new();
        frames.insert(0, [0; crate::SLOTS]);
        let t = Instant::now();
        r.send(&frames, t);
        r.send(&frames, t + Duration::from_millis(20));
        assert_eq!(*n.lock().unwrap(), 1);
        frames.get_mut(&0).unwrap()[0] = 1;
        r.send(&frames, t + Duration::from_millis(40));
        r.send(&frames, t + Duration::from_secs(2));
        assert_eq!(*n.lock().unwrap(), 3);
    }
}
