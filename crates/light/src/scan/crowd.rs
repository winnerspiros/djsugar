//! How much the crowd moves and how bright the room is, from small grey frames: the share of the picture that
//! changed beyond the sensor's noise, the whole frame's change taken out first so the show's own flashes and
//! the camera re-exposing count as light, not movement.

use super::blob::Grey;

/// The room as last seen, and the readings it gave, each 0 to 1 and smoothed over about a second.
#[derive(Clone, Debug, Default)]
pub struct Crowd {
    last: Vec<u8>,
    pub motion: f32,
    pub bright: f32,
}

impl Crowd {
    /// Takes a frame; `sensitivity` 0 to 1 sets how little movement already reads as a full room.
    pub fn feed(&mut self, f: Grey, sensitivity: f32) {
        let px = &f.px[..(f.w * f.h).min(f.px.len())];
        let n = px.len().max(1) as f32;
        let level = px.iter().map(|&p| f32::from(p)).sum::<f32>() / n;
        self.bright = self.bright * 0.9 + 0.1 * level / 255.0;
        if self.last.len() != px.len() {
            self.last = px.to_vec();
            return;
        }
        let shift = level - self.last.iter().map(|&p| f32::from(p)).sum::<f32>() / n;
        let moved =
            px.iter().zip(&self.last).filter(|&(&a, &b)| (f32::from(a) - f32::from(b) - shift).abs() > 12.0).count();
        let full = 0.3 - 0.27 * sensitivity.clamp(0.0, 1.0);
        self.motion = self.motion * 0.9 + 0.1 * (moved as f32 / n / full).min(1.0);
        self.last.copy_from_slice(px);
    }

    /// The room's energy for the show, 0 to 1: mostly movement, a little for a lit room.
    pub fn energy(&self) -> f32 {
        (self.motion * 0.85 + self.bright * 0.15).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dancing_reads_as_energy_and_a_flash_does_not() {
        let (w, h) = (64, 48);
        let frame = |t: usize, lift: u8| -> Vec<u8> {
            (0..w * h).map(|i| if (i % w + t * 5) % 16 < 8 { 150 + lift } else { 60 + lift }).collect()
        };
        let (mut still, mut dance) = (Crowd::default(), Crowd::default());
        for t in 0..60 {
            let lift = if t % 7 == 0 { 40 } else { 0 };
            still.feed(Grey { w, h, px: &frame(0, lift) }, 0.5);
            dance.feed(Grey { w, h, px: &frame(t, 0) }, 0.5);
        }
        assert!(still.motion < 0.05, "{}", still.motion);
        assert!(dance.energy() > 0.7, "{}", dance.energy());
    }
}
