//! The app's own screen as a light: a show writes the look here and the drawing code reads it each frame.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use super::Brand;
use super::{Lamp, Look, Rgb};

/// The look as one word: red, green, blue and the level in 8 bits each.
#[derive(Clone, Debug, Default)]
pub struct Flash(Arc<AtomicU32>);

impl Flash {
    /// What the screen should show now.
    pub fn look(&self) -> Look {
        let [r, g, b, level] = self.0.load(Ordering::Relaxed).to_be_bytes();
        Look::new(Rgb::new(r, g, b), f32::from(level) / 255.0)
    }

    /// An output writing to this flash.
    pub fn output(&self) -> Screen {
        Screen(self.clone())
    }
}

#[derive(Debug)]
pub struct Screen(Flash);

impl Lamp for Screen {
    fn name(&self) -> &str {
        "Screen"
    }
    fn latency(&self) -> Duration {
        Brand::Screen.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Screen.min_gap()
    }
    fn waits(&self) -> bool {
        false
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let l = looks.first().copied().unwrap_or(Look::OFF);
        let level = (l.level.clamp(0.0, 1.0) * 255.0).round() as u8;
        (self.0).0.store(u32::from_be_bytes([l.color.r, l.color.g, l.color.b, level]), Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screen_reads_what_the_show_wrote() {
        let flash = Flash::default();
        flash.output().send(&[Look::new(Rgb::new(10, 20, 30), 1.0)]).unwrap();
        assert_eq!(flash.look(), Look::new(Rgb::new(10, 20, 30), 1.0));
    }
}
