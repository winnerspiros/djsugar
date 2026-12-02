//! How the player moves: springs that can be sent somewhere else mid-flight, and lists that keep going when flung
//! and give at their ends.

use std::time::Instant;

/// How a spring feels: how hard it pulls, and how much of its swing it keeps (1 settles without passing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feel(pub f32, pub f32);

/// A control answering a finger.
pub const SNAP: Feel = Feel(520.0, 0.9);
/// A sheet or a page arriving.
pub const GLIDE: Feel = Feel(210.0, 1.0);
/// Something that lands with a little bounce.
pub const BOUNCE: Feel = Feel(330.0, 0.55);

#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    pub at: f32,
    vel: f32,
}

impl Spring {
    /// Moves toward `to` for `dt` seconds; within `near` of it and slow, it is there.
    pub fn step(&mut self, to: f32, dt: f32, feel: Feel, near: f32) -> bool {
        let steps = (dt / 0.004).ceil().clamp(1.0, 32.0);
        let h = dt / steps;
        let drag = 2.0 * feel.1 * feel.0.sqrt();
        for _ in 0..steps as usize {
            self.vel += (feel.0 * (to - self.at) - drag * self.vel) * h;
            self.at += self.vel * h;
        }
        let there = (self.at - to).abs() < near && self.vel.abs() < near * 20.0;
        if there {
            *self = Self { at: to, vel: 0.0 };
        }
        !there
    }
}

#[derive(Debug)]
struct Kept {
    key: u64,
    spring: Spring,
    seen: u64,
    live: bool,
}

/// The springs of everything on screen, each kept by a key of its owner's choosing.
#[derive(Debug)]
pub struct Springs {
    kept: Vec<Kept>,
    frame: u64,
    last: Instant,
    /// Seconds since the frame before, never long enough to throw a spring.
    pub dt: f32,
    /// Seconds since the player was first drawn, for what moves on its own.
    pub clock: f32,
}

impl Default for Springs {
    fn default() -> Self {
        Self { kept: Vec::new(), frame: 0, last: Instant::now(), dt: 0.0, clock: 0.0 }
    }
}

/// A key for a spring: what it moves, and which one of those.
pub const fn key(kind: u32, n: u32) -> u64 {
    (kind as u64) << 32 | n as u64
}

impl Springs {
    /// Starts a frame: measures the time passed and lets go of springs nothing asked after for a while.
    pub fn begin(&mut self) {
        let now = Instant::now();
        self.dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        self.clock += self.dt;
        self.frame += 1;
        let frame = self.frame;
        self.kept.retain(|k| frame - k.seen < 90);
    }

    /// The spring `key` a frame nearer `to`, starting from `from` when it was not drawn of late. `near` is the distance that
    /// counts as arrived: a thousandth for a share of one, a third for pixels.
    pub fn from(&mut self, key: u64, from: f32, to: f32, feel: Feel, near: f32) -> f32 {
        let (dt, frame) = (self.dt, self.frame);
        let at = self.kept.iter().position(|k| k.key == key).unwrap_or_else(|| {
            self.kept.push(Kept { key, spring: Spring { at: from, vel: 0.0 }, seen: frame, live: false });
            self.kept.len() - 1
        });
        let k = &mut self.kept[at];
        // One not drawn for a while starts over.
        if frame - k.seen > 2 {
            k.spring = Spring { at: from, vel: 0.0 };
        }
        k.seen = frame;
        k.live = k.spring.step(to, dt, feel, near);
        k.spring.at
    }

    /// A share of one, on its way to `to`.
    pub fn unit(&mut self, key: u64, to: f32, feel: Feel) -> f32 {
        self.from(key, to, to, feel, 0.001)
    }

    /// A place in pixels, on its way to `to`.
    pub fn px(&mut self, key: u64, to: f32, feel: Feel) -> f32 {
        self.from(key, to, to, feel, 0.3)
    }

    /// Whether anything drawn this frame is still on its way.
    pub fn moving(&self) -> bool {
        self.kept.iter().any(|k| k.live && k.seen == self.frame)
    }
}

/// A list's place: dragged, flung, and sprung back from past its ends.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scroll {
    pub at: f32,
    vel: f32,
    /// The farthest it goes, set by whoever draws the list.
    pub max: f32,
    held: bool,
    moved: Option<Instant>,
}

impl Scroll {
    /// Moves with a finger that went `d` along the list. Past an end it follows at a third.
    pub fn drag(&mut self, d: f32) {
        let now = Instant::now();
        let past = self.at < 0.0 || self.at > self.max;
        let step = if past { d / 3.0 } else { d };
        self.at -= step;
        if let Some(t) = self.moved {
            let dt = now.duration_since(t).as_secs_f32().clamp(0.002, 0.1);
            self.vel += (-step / dt - self.vel) * 0.5;
        }
        self.moved = Some(now);
        self.held = true;
    }

    /// The finger lifts: the list keeps the speed it had, unless it had come to rest under the finger.
    pub fn release(&mut self) {
        if !self.held {
            return;
        }
        self.held = false;
        if self.moved.is_none_or(|t| t.elapsed().as_millis() > 90) {
            self.vel = 0.0;
        }
        self.vel = self.vel.clamp(-6000.0, 6000.0);
        self.moved = None;
    }

    /// A wheel or a key: straight there, kept within the ends.
    pub fn nudge(&mut self, d: f32) {
        self.at = (self.at + d).clamp(0.0, self.max.max(0.0));
        self.vel = 0.0;
    }

    /// A frame of going on: slowing, and pulled back from past an end.
    pub fn step(&mut self, dt: f32) {
        if self.held {
            return;
        }
        let max = self.max.max(0.0);
        let home = self.at.clamp(0.0, max);
        if home != self.at {
            self.vel = 0.0;
            self.at += (home - self.at) * (1.0 - (-dt * 14.0).exp());
            if (self.at - home).abs() < 0.5 {
                self.at = home;
            }
        } else if self.vel != 0.0 {
            self.at += self.vel * dt;
            self.vel *= (-dt * 3.2).exp();
            if self.vel.abs() < 8.0 {
                self.vel = 0.0;
            }
        }
    }

    pub fn moving(&self) -> bool {
        !self.held && (self.vel != 0.0 || self.at < 0.0 || self.at > self.max.max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_arrives_and_stays() {
        let mut s = Spring::default();
        let mut live = true;
        for _ in 0..200 {
            live = s.step(1.0, 0.016, BOUNCE, 0.001);
        }
        assert!(!live && s.at == 1.0);
    }

    #[test]
    fn a_spring_turned_mid_flight_goes_the_new_way() {
        let mut s = Spring::default();
        for _ in 0..5 {
            s.step(1.0, 0.016, GLIDE, 0.001);
        }
        let half = s.at;
        assert!(half > 0.0 && half < 1.0);
        for _ in 0..200 {
            s.step(0.0, 0.016, GLIDE, 0.001);
        }
        assert_eq!(s.at, 0.0);
    }

    #[test]
    fn a_list_pulled_past_its_end_comes_back() {
        let mut l = Scroll { max: 100.0, ..Scroll::default() };
        l.drag(60.0);
        assert!(l.at < 0.0);
        l.release();
        for _ in 0..200 {
            l.step(0.016);
        }
        assert!(l.at == 0.0 && !l.moving());
    }
}
