//! Create's views in windows of the system's own, for a second screen: which there should be, each painted by itself,
//! and a pointer in one aimed at what is drawn there. The main window and these share one state, so whatever is
//! touched in one shows in all.

use sugar_ui::{Fonts, Painter};

use crate::state::{State, View};
use crate::sugar::own;
use crate::{FONT, Ui, spare_font};

/// A window there should be.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub id: u32,
    pub title: String,
    /// The size to open it at, in pixels.
    pub size: (u32, u32),
    /// Put away while Create is not the page shown.
    pub shown: bool,
    /// Grows each time it is asked to the front, and is 0 once another is.
    pub front: u32,
}

/// A window drawn: its own painter, as glyphs are kept by each window's renderer.
pub(crate) struct Pane {
    id: u32,
    painter: Painter,
    pixels: (u32, u32),
    scale: f32,
}

impl std::fmt::Debug for Pane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pane").field("id", &self.id).field("pixels", &self.pixels).finish_non_exhaustive()
    }
}

impl Ui {
    /// The platform opens windows for views: their buttons show.
    pub fn owns_windows(&self) {
        own::allow();
    }

    /// The windows there should be now; those the platform has beside them are to be shut.
    pub fn windows(&self) -> Vec<Wanted> {
        let scale = self.own_scale(self.device);
        let px = |pt: f32| (pt * scale).round().clamp(200.0, 16_000.0) as u32;
        let shown = self.state.view == View::Create && !self.state.mini;
        own::wanted(&self.state)
            .map(|(id, title, (w, h), front)| Wanted {
                id: u32::from(id),
                title: format!("{title} - DJ Sugar"),
                size: (px(w), px(h)),
                shown,
                front,
            })
            .collect()
    }

    fn own_scale(&self, device: f32) -> f32 {
        (device * self.state.settings.ui_scale()).max(0.25)
    }

    /// What follows from a pointer is in window `id`, or in the main one.
    pub fn aim(&mut self, id: Option<u32>) {
        self.aim = id;
    }

    /// Where pixel `x`, `y` of the window aimed at is laid out.
    pub(crate) fn point(&self, x: f32, y: f32) -> (f32, f32) {
        match self.aim.and_then(|id| self.panes.iter().find(|p| p.id == id)) {
            Some(p) => (own::from(p.id as u8) + x / p.scale, y / p.scale),
            None => ((x - self.inset.0) / self.scale, (y - self.inset.1) / self.scale),
        }
    }

    pub fn window_resize(&mut self, id: u32, width: u32, height: u32, device: f32) {
        let scale = self.own_scale(device);
        match self.panes.iter_mut().find(|p| p.id == id) {
            Some(p) => (p.pixels, p.scale) = ((width, height), scale),
            None => {
                let painter = Painter::new(Fonts::new(FONT).with_spare(spare_font));
                self.panes.push(Pane { id, painter, pixels: (width, height), scale });
            }
        }
    }

    /// Paints window `id` as the state stands; the main window's own frame has moved everything along.
    pub fn window_render(&mut self, id: u32, renderer: &mut sugar_ui::Renderer<'_>) {
        let Some(p) = self.panes.iter_mut().find(|p| p.id == id && p.pixels.0 > 0 && p.pixels.1 > 0) else { return };
        paint(p, &mut self.state, &self.painter.inks);
        let ground = p.painter.ground();
        renderer.render(&mut p.painter, ground);
    }

    /// The window `id` was shut from its own frame: its view goes back among the others.
    pub fn window_closed(&mut self, id: u32) {
        self.panes.retain(|p| p.id != id);
        self.aim = None;
        own::closed(&mut self.state, id as u8);
    }

    /// Lets go of what was kept for windows no longer there.
    pub fn windows_gone(&mut self, there: impl Fn(u32) -> bool) {
        self.panes.retain(|p| there(p.id));
    }
}

fn paint(p: &mut Pane, state: &mut State, inks: &sugar_ui::Inks) {
    let (w, h) = (p.pixels.0 as f32 / p.scale, p.pixels.1 as f32 / p.scale);
    if p.painter.inks != *inks {
        p.painter.inks = inks.clone();
    }
    p.painter.frame(p.scale, |painter| own::paint(painter, state, p.id as u8, (w, h)));
    p.painter.shift(-own::from(p.id as u8) * p.scale, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_views_window_is_drawn_from_its_own_corner() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let mut main = Painter::new(Fonts::new(FONT));
        main.frame(1.0, |p| crate::sugar::paint(p, &mut s, 1920.0, 1080.0));
        own::open(&mut s, 3);
        main.frame(1.0, |p| crate::sugar::paint(p, &mut s, 1920.0, 1080.0));
        let mut pane = Pane { id: 3, painter: Painter::new(Fonts::new(FONT)), pixels: (1200, 800), scale: 1.5 };
        paint(&mut pane, &mut s, &main.inks);
        let at = own::from(3);
        let mine: Vec<_> = s.hits.iter().filter(|h| h.rect.x >= at).collect();
        assert!(mine.len() > 10 && mine.iter().all(|h| h.rect.x + h.rect.w <= at + 801.0), "{}", mine.len());
        // Written where CREATE_SHOTS names, to be looked at.
        if let Ok(dir) = std::env::var("CREATE_SHOTS") {
            let mut gpu = sugar_ui::Renderer::offscreen(1200, 800).expect("a software GPU");
            gpu.render(&mut pane.painter, 0);
            gpu.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    row[..px.width as usize * 4].chunks(4).for_each(|c| out.extend_from_slice(&[c[2], c[1], c[0]]));
                }
                std::fs::write(format!("{dir}/own-mixer.ppm"), out).unwrap();
            });
        }
    }
}
