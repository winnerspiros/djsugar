#[cfg(target_os = "linux")]
mod linux {
    use djsugar::{Key, Mods, Ui, fail, read_dir_sample};
    use sugar_shell::{App, Beside, Event, Frame, keysym};
    use sugar_ui::Renderer;

    const MOUSE: u64 = u64::MAX;

    struct Linux {
        ui: Ui,
        renderer: Renderer<'static>,
        cursor: (f32, f32),
        /// Create's views in windows of their own, each drawn by its own renderer, and the one events are in.
        beside: Vec<(u32, Renderer<'static>)>,
        aim: Option<u32>,
    }

    impl App for Linux {
        fn event(&mut self, event: Event) -> bool {
            match (self.aim, event) {
                (Some(id), Event::Resize { width, height, scale }) => {
                    match self.beside.iter_mut().find(|b| b.0 == id) {
                        Some(b) => b.1.resize(width, height),
                        None => match Renderer::offscreen(width, height) {
                            Ok(r) => self.beside.push((id, r)),
                            // Nothing to draw it with: the view goes back among the others.
                            Err(_) => return self.closed(id),
                        },
                    }
                    self.ui.window_resize(id, width, height, scale);
                    return true;
                }
                (Some(id), Event::Close) => return self.closed(id),
                _ => {}
            }
            match event {
                Event::Resize { width, height, scale } => {
                    self.renderer.resize(width, height);
                    self.ui.resize(width, height, scale);
                }
                Event::Pointer { x, y } => {
                    self.cursor = (x, y);
                    self.ui.pointer_move(MOUSE, x, y);
                }
                Event::Button { button: 4 | 5, pressed: true } => {
                    let dy = if matches!(event, Event::Button { button: 4, .. }) { 44.0 } else { -44.0 };
                    self.ui.wheel(self.cursor.0, self.cursor.1, dy);
                }
                Event::Button { button: 1, pressed } => {
                    let (x, y) = self.cursor;
                    if pressed {
                        self.ui.pointer_down(MOUSE, x, y);
                    } else {
                        self.ui.pointer_up(MOUSE, y);
                    }
                }
                Event::Unfocused => self.ui.release_all(),
                Event::Key { sym, code, pressed, repeat, mods } => {
                    let key = match sym {
                        keysym::BACKSPACE => Key::Backspace,
                        keysym::TAB => Key::Tab,
                        keysym::RETURN => Key::Enter,
                        keysym::ESCAPE => Key::Escape,
                        keysym::HOME => Key::Home,
                        keysym::LEFT => Key::Left,
                        keysym::UP => Key::Up,
                        keysym::RIGHT => Key::Right,
                        keysym::DOWN => Key::Down,
                        keysym::PAGE_UP => Key::PageUp,
                        keysym::PAGE_DOWN => Key::PageDown,
                        keysym::END => Key::End,
                        keysym::DELETE => Key::Delete,
                        keysym::AUDIO_PLAY => Key::PlayPause,
                        keysym::AUDIO_NEXT => Key::NextTrack,
                        keysym::AUDIO_PREV => Key::PrevTrack,
                        f if (keysym::F1..keysym::F1 + 12).contains(&f) => Key::F((f - keysym::F1) as u8 + 1),
                        _ => match keysym::char(sym) {
                            Some(' ') => Key::Space,
                            Some(c) => Key::Char(c),
                            None => return false,
                        },
                    };
                    let mods =
                        Mods { shift: mods & 1 != 0, ctrl: mods & 4 != 0, alt: mods & 8 != 0, meta: mods & 64 != 0 };
                    let placed =
                        |c: char, ctrl: bool| Key::Char(djsugar::keys::deck_char(c, djsugar::keys::x11(code), ctrl));
                    match key {
                        Key::Char(c) if !pressed => self.ui.key_up(placed(c, false)),
                        _ if !pressed => self.ui.key_up(key),
                        Key::Char(c) if self.ui.typing() && !mods.ctrl => self.ui.text(c.encode_utf8(&mut [0; 4])),
                        // Held keys repeat only where repeating means something.
                        Key::F(_) | Key::Char(_) if repeat => {}
                        Key::Char(c) => self.ui.key(placed(c, mods.ctrl), mods),
                        key => self.ui.key(key, mods),
                    }
                }
                Event::Button { button: 3, pressed: true } => self.ui.context(self.cursor.0, self.cursor.1),
                Event::Button { button: 3, pressed: false } => self.ui.context_end(),
                Event::Button { button: 2, pressed } => self.ui.middle(pressed, self.cursor.0, self.cursor.1),
                Event::Button { button: 8, pressed: true } => {
                    self.ui.back();
                }
                _ => return false,
            }
            true
        }

        fn aim(&mut self, window: Option<u32>) {
            self.aim = window;
            self.ui.aim(window);
        }

        fn beside(&mut self) -> Vec<Beside> {
            let wanted = self.ui.windows();
            self.beside.retain(|b| wanted.iter().any(|w| w.id == b.0));
            self.ui.windows_gone(|id| wanted.iter().any(|w| w.id == id));
            let of = |w: djsugar::own::Wanted| Beside {
                id: w.id,
                title: w.title,
                size: w.size,
                shown: w.shown,
                front: w.front,
            };
            wanted.into_iter().map(of).collect()
        }

        fn draw_beside(&mut self, id: u32, present: &mut dyn FnMut(Frame<'_>)) {
            let Some((_, renderer)) = self.beside.iter_mut().find(|b| b.0 == id) else { return };
            self.ui.window_render(id, renderer);
            renderer.read(|p| present(Frame { bytes: p.bytes, stride: p.stride, width: p.width, height: p.height }));
        }

        fn dropped(&mut self, files: Vec<std::path::PathBuf>) -> bool {
            self.ui.dropped(&files);
            true
        }

        fn animating(&self) -> bool {
            self.ui.animating()
        }

        fn closing(&self) -> bool {
            self.ui.quit()
        }

        fn wanted_size(&mut self) -> Option<(u32, u32)> {
            self.ui.wanted_size()
        }

        fn draw(&mut self, present: &mut dyn FnMut(Frame<'_>)) {
            self.ui.render(&mut self.renderer);
            self.renderer
                .read(|p| present(Frame { bytes: p.bytes, stride: p.stride, width: p.width, height: p.height }));
        }
    }

    impl Linux {
        fn closed(&mut self, id: u32) -> bool {
            self.beside.retain(|b| b.0 != id);
            self.ui.window_closed(id);
            true
        }
    }

    pub fn main() {
        djsugar::video_codecs();
        let (width, height) = (1280, 800);
        let renderer = Renderer::offscreen(width, height).unwrap_or_else(|e| fail(&e));
        let ui = Ui::new(read_dir_sample);
        ui.owns_windows();
        let mut app = Linux { ui, renderer, cursor: (0.0, 0.0), beside: Vec::new(), aim: None };
        if let Err(e) = sugar_shell::run("DJ Sugar", width, height, &mut app) {
            fail(&e);
        }
    }
}

fn main() {
    if djsugar::autoopen::watched() {
        return;
    }
    djsugar::autoopen::hold();
    #[cfg(target_os = "linux")]
    linux::main();
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    djsugar::native::run(
        winit::event_loop::EventLoop::new().unwrap_or_else(|e| djsugar::fail(&e)),
        djsugar::read_dir_sample,
    );
}
