//! The camera in Lighting: the crowd toggle and its sensitivity, the live picture over the 3D stage, the guided
//! room scan with its progress and coverage, and each lamp confirmed or nudged after it.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::{ACCENT, AMBER, GREEN, LABEL, Lx, SOFT, TITLE, TOUCH, chip, chips, fader, panel};
use crate::state::State;

/// The camera's controls, by number in `Lx::Eye`.
pub const CROWD: u8 = 0;
pub const VIEW: u8 = 1;
pub const SCAN: u8 = 2;
pub const DONE: u8 = 3;
pub const CANCEL: u8 = 4;
pub const KEEP: u8 = 5;
pub const AGAIN: u8 = 6;
pub const SENSITIVITY: u8 = 7;
/// Nudges: +x, -x, +y, -y, +z, -z from here on.
pub const NUDGE: u8 = 10;

/// The video layer the picture is shown in, when no video holds it.
const LAYER: usize = 1;

/// The fixtures, then the lamps, as one list the scan flashes in turn: whether a lamp, and which.
fn target(s: &State, i: usize) -> (bool, usize) {
    let n = s.lights.patch.fixtures.len();
    if i < n { (false, i) } else { (true, i - n) }
}

fn targets(s: &State) -> usize {
    s.lights.patch.fixtures.len() + s.lights.rig.lights.len()
}

/// The controls along the foot of the stage, and the picture in a corner of it while the view is on.
pub(super) fn over_stage(p: &mut Painter, s: &mut State, r: Rect) {
    let eye = &mut s.lights.eye;
    if !eye.view && std::mem::take(&mut eye.camera.shown) {
        p.videos[LAYER] = None;
    }
    let items = [
        ("CROWD", eye.crowd_on, GREEN, Lx::Eye(CROWD)),
        ("CAMERA", eye.view, ACCENT, Lx::Eye(VIEW)),
        ("SCAN ROOM", false, ACCENT, Lx::Eye(SCAN)),
    ];
    // A row over the view presets along the foot.
    let y = r.y + r.h - 2.0 * TOUCH - 14.0;
    let (x, _) = chips(p, s, r.x + 8.0, y, r.x + r.w - 8.0, &items);
    if s.lights.eye.crowd_on && x + 160.0 < r.x + r.w - 8.0 {
        let w = (r.x + r.w - 8.0 - x).min(240.0);
        let v = s.lights.eye.sensitivity;
        fader(p, s, Rect::new(x, y, w, TOUCH), "SENSITIVITY", v, true, Lx::Eye(SENSITIVITY));
    }
    if s.lights.eye.view {
        let w = (r.w * 0.34).max(160.0).min(r.w - 16.0);
        let pip = Rect::new(r.x + r.w - w - 8.0, r.y + TOUCH + 16.0, w, w * 9.0 / 16.0);
        picture(p, s, pip);
    }
}

/// The camera's picture in `r`, read by the GPU where the camera left it; a note where there is none yet.
fn picture(p: &mut Painter, s: &mut State, r: Rect) {
    p.outlined(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0, 10.0, 0, 1.0, super::EDGE);
    let cam = &mut s.lights.eye.camera;
    if let Some(pic) = cam.picture.clone().filter(|_| p.videos[LAYER].is_none() || cam.shown) {
        let (w, h) = (pic.size.0.saturating_sub(pic.origin.0), pic.size.1.saturating_sub(pic.origin.1));
        let fresh = std::mem::take(&mut cam.fresh);
        p.videos[LAYER] =
            Some(sugar_ui::VideoFrame { width: w, height: h, fresh, hardware: Some(pic), ..Default::default() });
        cam.shown = true;
        if p.video(LAYER, r.x, r.y, r.w, r.h, 10.0, sugar_ui::rgb(0xffffff)) {
            return;
        }
    }
    let note = if cam.running() { "Waiting for the camera" } else { "The camera is off" };
    p.text_in(r.x + 12.0, r.y + r.h * 0.5 + 5.0, r.w - 24.0, SOFT, note);
}

/// The scan and the confirming after it, over the whole page; false when neither is under way.
pub(super) fn screen(p: &mut Painter, s: &mut State, r: Rect) -> bool {
    if s.lights.eye.scan.is_none() && s.lights.eye.confirm.is_none() {
        return false;
    }
    panel(p, r, "");
    let (left, right) = (r.x + 16.0, r.x + r.w - 16.0);
    let mut y = r.y + 16.0;
    if let Some(scan) = &s.lights.eye.scan {
        let (done, cover, turn) = (scan.progress(), scan.coverage(), scan.turn());
        p.text(left, y + 16.0, TITLE, "Scanning the room");
        y += 30.0;
        let hint = "Walk slowly round the room with the phone held up; each light flashes in turn.";
        p.text_in(left, y + 12.0, right - left, SOFT, hint);
        y += 26.0;
        bar(p, Rect::new(left, y, right - left, 14.0), done, ACCENT);
        y += 22.0;
        let (lamp, n) = target(s, turn);
        let what = if lamp { "lamp" } else { "fixture" };
        let line =
            format!("{:.0}% done, {:.0}% of the room faced, flashing {what} {}", done * 100.0, cover * 100.0, n + 1);
        p.text_in(left, y + 12.0, right - left, LABEL, &line);
        y += 24.0;
        let w = (r.w * 0.5).min(480.0);
        picture(p, s, Rect::new(left, y, w, (w * 9.0 / 16.0).min(r.y + r.h - y - TOUCH - 24.0)));
        let items = [("DONE", false, GREEN, Lx::Eye(DONE)), ("CANCEL", false, AMBER, Lx::Eye(CANCEL))];
        chips(p, s, left, r.y + r.h - TOUCH - 12.0, right, &items);
        return true;
    }
    let Some(i) = s.lights.eye.confirm else { return true };
    let at = s.lights.eye.room.as_ref().and_then(|room| room.lamps.get(i).copied().flatten());
    let (lamp, n) = target(s, i);
    let title = format!("Check {} {} of {}", if lamp { "lamp" } else { "fixture" }, n + 1, targets(s));
    p.text(left, y + 16.0, TITLE, &title);
    y += 32.0;
    let place = match at {
        Some(a) => format!("Found at {:.1} m across, {:.1} m up, {:.1} m deep", a[0], a[1], a[2]),
        None => "Not found: it keeps the place it had".to_string(),
    };
    p.text_in(left, y + 12.0, right - left, SOFT, &place);
    y += 28.0;
    if at.is_some() {
        let items = [
            ("LEFT", false, ACCENT, Lx::Eye(NUDGE + 1)),
            ("RIGHT", false, ACCENT, Lx::Eye(NUDGE)),
            ("DOWN", false, ACCENT, Lx::Eye(NUDGE + 3)),
            ("UP", false, ACCENT, Lx::Eye(NUDGE + 2)),
            ("BACK", false, ACCENT, Lx::Eye(NUDGE + 5)),
            ("FORWARD", false, ACCENT, Lx::Eye(NUDGE + 4)),
        ];
        let (_, last) = chips(p, s, left, y, right, &items);
        y = last + TOUCH + 10.0;
    }
    let items = [("FLASH IT", false, AMBER, Lx::Eye(AGAIN)), ("RIGHT, NEXT", true, GREEN, Lx::Eye(KEEP))];
    chips(p, s, left, y, right, &items);
    chip(
        p,
        s,
        Rect::new(right - 110.0, r.y + r.h - TOUCH - 12.0, 110.0, TOUCH),
        "CANCEL",
        false,
        AMBER,
        Lx::Eye(CANCEL),
    );
    true
}

fn bar(p: &mut Painter, r: Rect, v: f32, c: u32) {
    p.rect(r.x, r.y, r.w, r.h, r.h * 0.5, super::fade(sugar_ui::rgb(0xffffff), 0x14));
    p.rect(r.x, r.y, r.w * v.clamp(0.0, 1.0), r.h, r.h * 0.5, c);
}

impl State {
    /// The camera's part of each frame: the scan's flashes sent, and the crowd handed to the show.
    pub(super) fn eye_tick(&mut self, shown: bool) {
        if shown && self.lights.eye.room.is_none() && self.lights.eye.confirm.is_none() {
            self.lights.eye.load(crate::eye::dir().as_deref());
        }
        match self.lights.eye.tick(shown) {
            Some((i, true)) => {
                let (lamp, n) = target(self, i);
                self.lights.test_flash(lamp, n);
            }
            Some((_, false)) => self.lights.test = None,
            None => {}
        }
    }

    pub(super) fn eye_press(&mut self, code: u8) {
        let n = targets(self);
        let eye = &mut self.lights.eye;
        match code {
            CROWD => eye.crowd_on = !eye.crowd_on,
            VIEW => eye.view = !eye.view,
            SCAN => eye.start_scan(n),
            DONE => eye.end_scan(),
            CANCEL => (eye.scan, eye.confirm) = (None, None),
            AGAIN => {
                if let Some(i) = eye.confirm {
                    let (lamp, n) = target(self, i);
                    self.lights.test_flash(lamp, n);
                }
            }
            KEEP => {
                let Some(placed) = eye.keep(crate::eye::dir().as_deref()) else { return };
                let fixtures = &mut self.lights.patch.fixtures;
                for (f, at) in fixtures.iter_mut().zip(placed) {
                    f.position = at.unwrap_or(f.position);
                }
            }
            c if c >= NUDGE => {
                let k = usize::from((c - NUDGE) / 2).min(2);
                let mut step = [0i8; 3];
                step[k] = if (c - NUDGE) % 2 == 0 { 1 } else { -1 };
                eye.nudge(step);
            }
            _ => {}
        }
    }
}
