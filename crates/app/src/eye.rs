//! What the camera does for the lights: the crowd's energy for the auto show and Flow, the live picture, and
//! the room scan whose lamps are confirmed and nudged one by one before the room is kept for the venue.

use djsugar_light::scan::V3;
use djsugar_light::scan::crowd::Crowd;
use djsugar_light::scan::run::{Room, Scan};

use crate::camera::Camera;

/// The venue a scan is kept under: the room the 3D stage shows.
pub const VENUE: &str = "Stage";
/// How far one nudge moves a lamp, in metres.
pub const NUDGE: f32 = 0.1;

pub struct Eye {
    pub camera: Camera,
    /// The crowd read from the camera, and how little movement reads as a full room (0 to 1).
    pub crowd_on: bool,
    pub sensitivity: f32,
    crowd: Crowd,
    /// The audience was last told of a crowd watched.
    told: bool,
    /// The picture shown over the 3D stage.
    pub view: bool,
    pub scan: Option<Scan>,
    /// After a scan, the lamp being confirmed, and the room as scanned until it is kept.
    pub confirm: Option<usize>,
    pub room: Option<Room>,
    /// Whether the kept room was looked for on disk: once, as with none kept every frame read the disk.
    pub looked: bool,
}

impl Default for Eye {
    fn default() -> Self {
        Self {
            camera: Camera::default(),
            crowd_on: false,
            sensitivity: 0.5,
            crowd: Crowd::default(),
            told: false,
            view: false,
            scan: None,
            confirm: None,
            room: None,
            looked: false,
        }
    }
}

impl Eye {
    /// One frame of the app: the crowd runs while it is on, the view and the scan while `shown` (the Lighting
    /// screen is up). The lamp the scan asks lit or let dark, if any.
    pub fn tick(&mut self, shown: bool) -> Option<(usize, bool)> {
        let wanted = self.crowd_on || (shown && (self.view || self.scan.is_some()));
        let mut asked = None;
        if let Some(f) = self.camera.tick(wanted) {
            if self.crowd_on {
                self.crowd.feed(f.grey(), self.sensitivity);
            }
            if let Some(s) = &mut self.scan {
                s.feed(&f, &mut |i, on| asked = Some((i, on)));
            }
        }
        let live = self.crowd_on && self.camera.running();
        let was = std::mem::replace(&mut self.told, live);
        if live || was {
            crate::flow::audience::seen(live.then(|| self.crowd.energy()));
        }
        asked
    }

    /// The crowd's energy as the show reads it, 0 when the crowd is not watched.
    pub fn energy(&self) -> f32 {
        if self.crowd_on && self.camera.running() { self.crowd.energy() } else { 0.0 }
    }

    /// Starts a scan over `lamps` lamps.
    pub fn start_scan(&mut self, lamps: usize) {
        (self.scan, self.confirm, self.room) = (Some(Scan::new(lamps)), None, None);
    }

    /// Ends the scan and goes on to confirm its lamps.
    pub fn end_scan(&mut self) {
        if let Some(s) = self.scan.take() {
            self.confirm = Some(0);
            self.room = Some(s.finish());
        }
    }

    /// Moves the lamp being confirmed by `step` nudges along each axis.
    pub fn nudge(&mut self, step: [i8; 3]) {
        let (Some(i), Some(room)) = (self.confirm, &mut self.room) else { return };
        if let Some(Some(at)) = room.lamps.get_mut(i) {
            *at = [0, 1, 2].map(|k| at[k] + f32::from(step[k]) * NUDGE);
        }
    }

    /// The lamp being confirmed is right: on to the next, and after the last the room is kept in `dir`.
    /// Returns the places to give the lamps once all are confirmed.
    pub fn keep(&mut self, dir: Option<&std::path::Path>) -> Option<Vec<Option<V3>>> {
        let (i, room) = (self.confirm?, self.room.as_ref()?);
        if i + 1 < room.lamps.len() {
            self.confirm = Some(i + 1);
            return None;
        }
        self.confirm = None;
        if let Some(dir) = dir
            && let Err(e) = room.save(dir, VENUE)
        {
            crate::diag(&format!("the room scan was not kept: {e}"));
        }
        Some(room.lamps.clone())
    }

    /// The venue's room kept from an earlier scan, read once when nothing newer is held.
    pub fn load(&mut self, dir: Option<&std::path::Path>) {
        if self.room.is_none() && !std::mem::replace(&mut self.looked, true) {
            self.room = dir.and_then(|d| Room::load(d, VENUE));
        }
    }
}

/// Where a venue's scans are kept.
pub fn dir() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("lights").join("venues"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crowd_energy_reaches_the_audience_only_while_watched() {
        let mut eye = Eye { camera: crate::camera::tests::camera(), ..Eye::default() };
        eye.tick(true);
        assert_eq!(crate::flow::audience::sensed_crowd(), None);
        eye.crowd_on = true;
        for _ in 0..60 {
            eye.tick(false);
        }
        let seen = crate::flow::audience::sensed_crowd().expect("the crowd is watched");
        assert!(seen > 0.3 && (seen - eye.energy()).abs() < 1e-6, "{seen}");
        assert!(crate::flow::audience::sensed() >= seen);
        eye.crowd_on = false;
        eye.tick(true);
        assert!(!eye.camera.running());
        assert_eq!(crate::flow::audience::sensed_crowd(), None);
    }

    #[test]
    fn a_scan_is_confirmed_nudged_and_kept() {
        let mut eye = Eye { camera: crate::camera::tests::camera(), ..Eye::default() };
        eye.start_scan(2);
        let mut asked = Vec::new();
        for _ in 0..50 {
            asked.extend(eye.tick(true));
        }
        assert!(asked.contains(&(0, true)) && asked.contains(&(1, false)), "{asked:?}");
        eye.end_scan();
        assert!(eye.scan.is_none() && eye.tick(false).is_none());
        assert!(!eye.camera.running(), "the scan screen closed, so the camera did");
        eye.room.as_mut().unwrap().lamps = vec![Some([0.0, 2.0, 0.0]), None];
        eye.nudge([1, 0, -1]);
        let dir = std::env::temp_dir().join(format!("djsugar-eye-{}", std::process::id()));
        assert_eq!(eye.keep(Some(&dir)), None);
        let placed = eye.keep(Some(&dir)).unwrap();
        let at = placed[0].unwrap();
        assert!((at[0] - NUDGE).abs() < 1e-6 && (at[2] + NUDGE).abs() < 1e-6, "{at:?}");
        let mut again = Eye::default();
        again.load(Some(&dir));
        assert_eq!(again.room.map(|r| r.lamps), Some(placed));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
