//! The desktop: each display a screen is sent to gets a window without a frame, full screen on that monitor,
//! drawn on by the GPU renderer from the app's event loop.

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;
use winit::window::{Fullscreen, Window, WindowId};

use super::display::{self, Found, Presenter};

struct Out {
    display: u32,
    window: Arc<Window>,
    show: Presenter<'static>,
    due: Instant,
}

/// The display windows open.
#[derive(Default)]
pub struct Outs {
    open: Vec<Out>,
    listed: Option<Instant>,
}

impl std::fmt::Debug for Outs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Outs").field("open", &self.open.len()).finish()
    }
}

impl Outs {
    /// Whether a window event is one of these windows': they take no input and keep their size.
    pub fn owns(&mut self, id: WindowId) -> bool {
        self.open.iter().any(|o| o.window.id() == id)
    }

    /// Opens a window for each display newly sent a screen and closes those no longer, draws each due, and says
    /// when the next is. `main` is the app's window, whose monitor is not offered.
    pub fn step(&mut self, el: &ActiveEventLoop, main: Option<&Window>) -> Option<Instant> {
        let here = main.and_then(Window::current_monitor);
        let others: Vec<_> = el.available_monitors().filter(|m| Some(m) != here.as_ref()).collect();
        if self.listed.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.listed = Some(Instant::now());
            let found = others.iter().map(|m| Found {
                name: m.name().unwrap_or_else(|| "Monitor".into()),
                size: (m.size().width, m.size().height),
            });
            display::set_found(found.collect());
        }
        let wanted = display::wanted();
        self.open.retain(|o| wanted.iter().any(|w| w.0 == o.display));
        for &(n, _) in &wanted {
            let Some(m) = others.get(n as usize) else { continue };
            if self.open.iter().any(|o| o.display == n) {
                continue;
            }
            let attrs = Window::default_attributes()
                .with_title("DJ Sugar screen")
                .with_decorations(false)
                .with_fullscreen(Some(Fullscreen::Borderless(Some(m.clone()))));
            let Ok(window) = el.create_window(attrs).map(Arc::new) else { continue };
            let size = window.inner_size();
            let backend = crate::settings::renderer();
            match sugar_ui::Renderer::new(
                window.clone(),
                size.width,
                size.height,
                None,
                None,
                backend,
                sugar_ui::Vsync::Auto,
            ) {
                Ok(r) => self.open.push(Out { display: n, window, show: Presenter::new(r), due: Instant::now() }),
                Err(e) => crate::log::note(&format!("display {} could not be drawn on: {e}", n + 1)),
            }
        }
        let now = Instant::now();
        for o in &mut self.open {
            if o.due <= now {
                let rate = wanted.iter().find(|w| w.0 == o.display).map_or(30, |w| w.1).clamp(1, 120);
                o.due = now + Duration::from_secs_f32(1.0 / rate as f32);
                let size = o.window.inner_size();
                o.show.resize(size.width, size.height);
                o.window.pre_present_notify();
                o.show.draw(o.display);
            }
        }
        let next = self.open.iter().map(|o| o.due).min();
        next.or_else(|| (!wanted.is_empty()).then(|| now + Duration::from_millis(250)))
    }
}
