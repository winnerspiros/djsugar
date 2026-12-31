use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureWindowAux, ConnectionExt, CreateGCAux,
    CreateWindowAux, EventMask, ImageFormat, PropMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::{App, Beside, Error, Event, Frame};

pub fn run(title: &str, width: u32, height: u32, app: &mut impl App) -> Result<(), Error> {
    let (conn, screen) = RustConnection::connect(None).map_err(Error::from)?;
    let root = &conn.setup().roots[screen];
    let (root_window, depth) = (root.root, root.root_depth);
    let mm = root.height_in_millimeters;
    let mut scale = dpi_scale(root.height_in_pixels, mm);
    let atom = |name: &[u8]| -> Result<u32, Error> {
        Ok(conn.intern_atom(false, name).map_err(Error::from)?.reply().map_err(Error::from)?.atom)
    };
    let (protocols, delete, net_name, utf8) =
        (atom(b"WM_PROTOCOLS")?, atom(b"WM_DELETE_WINDOW")?, atom(b"_NET_WM_NAME")?, atom(b"UTF8_STRING")?);
    let names = Names { protocols, delete, net_name, utf8, active: atom(b"_NET_ACTIVE_WINDOW")? };
    let (window, gc) = open(&conn, (root_window, depth), &names, title, (width, height))?;
    let dnd = Dnd {
        enter: atom(b"XdndEnter")?,
        position: atom(b"XdndPosition")?,
        status: atom(b"XdndStatus")?,
        drop: atom(b"XdndDrop")?,
        finished: atom(b"XdndFinished")?,
        selection: atom(b"XdndSelection")?,
        copy: atom(b"XdndActionCopy")?,
        uris: atom(b"text/uri-list")?,
        into: atom(b"DJSUGAR_DROPPED")?,
    };
    // Version 5 of the drag and drop protocol file managers speak.
    let aware = atom(b"XdndAware")?;
    conn.change_property32(PropMode::REPLACE, window, aware, AtomEnum::ATOM, &[5]).map_err(Error::from)?;
    let mut dragged_from = 0;
    // The screen's own changes of size come too, so a new resolution brings its scale while running.
    let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
    conn.change_window_attributes(root_window, &watch).map_err(Error::from)?;
    conn.flush().map_err(Error::from)?;

    let setup = conn.setup();
    let (min_code, max_code) = (setup.min_keycode, setup.max_keycode);
    let map = conn
        .get_keyboard_mapping(min_code, max_code - min_code + 1)
        .map_err(Error::from)?
        .reply()
        .map_err(Error::from)?;
    let per = usize::from(map.keysyms_per_keycode);
    let keysym = |code: u8, shift: bool| -> u32 {
        let base = usize::from(code.saturating_sub(min_code)) * per;
        let syms = map.keysyms.get(base..base + per).unwrap_or(&[]);
        let lower = syms.first().copied().unwrap_or(0);
        match syms.get(1).copied() {
            Some(upper) if shift && upper != 0 => upper,
            _ if shift && (0x61..=0x7a).contains(&lower) => lower - 0x20,
            _ => lower,
        }
    };

    let max_request = conn.maximum_request_bytes();
    let mut size = (width, height);
    let mut beside: Vec<Side> = Vec::new();
    app.event(Event::Resize { width, height, scale });
    let mut dirty = true;
    loop {
        let mut event = if dirty || app.animating() {
            conn.poll_for_event().map_err(Error::from)?
        } else {
            Some(conn.wait_for_event().map_err(Error::from)?)
        };
        let mut pending = None;
        while let Some(e) = event {
            let aimed = where_of(&e).and_then(|w| beside.iter().position(|b| b.window == w));
            app.aim(aimed.map(|i| beside[i].want.id));
            let mapped = match e {
                XEvent::Expose(e) if e.count == 0 => Some(Event::Redraw),
                XEvent::ConfigureNotify(e) => {
                    let size = aimed.map_or(&mut size, |i| &mut beside[i].size);
                    let took = configured(e.window == root_window, (e.width, e.height), mm, size, &mut scale);
                    // A new resolution of the screen brings its scale to every window.
                    if e.window == root_window && took.is_some() {
                        for b in &beside {
                            app.aim(Some(b.want.id));
                            app.event(Event::Resize { width: b.size.0, height: b.size.1, scale });
                        }
                        app.aim(None);
                    }
                    took
                }
                XEvent::MotionNotify(e) => Some(Event::Pointer { x: f32::from(e.event_x), y: f32::from(e.event_y) }),
                XEvent::ButtonPress(e) => Some(Event::Button { button: e.detail, pressed: true }),
                XEvent::ButtonRelease(e) => Some(Event::Button { button: e.detail, pressed: false }),
                XEvent::KeyPress(e) => {
                    let (state, code) = (u16::from(e.state), e.detail);
                    let sym = keysym(code, state & 1 != 0);
                    Some(Event::Key { sym, code, pressed: true, repeat: false, mods: state })
                }
                XEvent::KeyRelease(e) => {
                    // A key held down comes as a release and a press at the same moment: one held press, not two.
                    let next = conn.poll_for_event().map_err(Error::from)?;
                    match next {
                        Some(XEvent::KeyPress(n)) if n.detail == e.detail && n.time == e.time => {
                            let (state, code) = (u16::from(n.state), n.detail);
                            let sym = keysym(code, state & 1 != 0);
                            Some(Event::Key { sym, code, pressed: true, repeat: true, mods: state })
                        }
                        next => {
                            pending = next;
                            let (sym, code) = (keysym(e.detail, false), e.detail);
                            Some(Event::Key { sym, code, pressed: false, repeat: false, mods: u16::from(e.state) })
                        }
                    }
                }
                XEvent::FocusOut(_) => Some(Event::Unfocused),
                XEvent::ClientMessage(e) if [dnd.enter, dnd.position, dnd.drop].contains(&e.type_) => {
                    let d = e.data.as_data32();
                    dragged_from = d[0];
                    if e.type_ == dnd.position {
                        tell(&conn, d[0], dnd.status, [window, 1, 0, 0, dnd.copy])?;
                    } else if e.type_ == dnd.drop {
                        conn.convert_selection(window, dnd.selection, dnd.uris, dnd.into, d[2]).map_err(Error::from)?;
                    }
                    None
                }
                XEvent::SelectionNotify(e) if e.property == dnd.into => {
                    let got =
                        conn.get_property(true, window, dnd.into, AtomEnum::ANY, 0, 1 << 20).map_err(Error::from)?;
                    let files = got.reply().map(|r| files(&r.value)).unwrap_or_default();
                    tell(&conn, dragged_from, dnd.finished, [window, u32::from(!files.is_empty()), dnd.copy, 0, 0])?;
                    dirty |= !files.is_empty() && app.dropped(files);
                    None
                }
                XEvent::ClientMessage(e) if e.data.as_data32()[0] == delete => Some(Event::Close),
                _ => None,
            };
            match mapped {
                Some(Event::Close) if aimed.is_some() => dirty |= app.event(Event::Close),
                Some(Event::Close) => {
                    app.event(Event::Close);
                    return Ok(());
                }
                Some(Event::Redraw) => dirty = true,
                Some(ev) => dirty |= app.event(ev),
                None => {}
            }
            if app.closing() {
                return Ok(());
            }
            event = match pending.take() {
                Some(e) => Some(e),
                None => conn.poll_for_event().map_err(Error::from)?,
            };
        }
        if let Some((w, h)) = app.wanted_size() {
            conn.configure_window(window, &ConfigureWindowAux::new().width(w).height(h)).map_err(Error::from)?;
            dirty = true;
        }
        dirty |= step(&conn, (root_window, depth), &names, scale, app, &mut beside)?;
        let animating = app.animating();
        if dirty || animating {
            dirty = false;
            if animating {
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            let mut result = Ok(());
            app.draw(&mut |f: Frame<'_>| result = put(&conn, window, gc, depth, &f, max_request));
            result?;
            for b in beside.iter().filter(|b| b.want.shown) {
                let mut result = Ok(());
                app.draw_beside(b.want.id, &mut |f: Frame<'_>| {
                    result = put(&conn, b.window, b.gc, depth, &f, max_request);
                });
                result?;
            }
            conn.flush().map_err(Error::from)?;
        }
    }
}

/// The atoms every window is named and closed by.
struct Names {
    protocols: u32,
    delete: u32,
    net_name: u32,
    utf8: u32,
    active: u32,
}

/// A window beside the main one, as it was last wanted.
struct Side {
    want: Beside,
    window: u32,
    gc: u32,
    size: (u32, u32),
}

/// Makes a window called `title` and shows it: the window and what it is drawn with.
fn open(
    conn: &RustConnection,
    (root, depth): (u32, u8),
    n: &Names,
    title: &str,
    (width, height): (u32, u32),
) -> Result<(u32, u32), Error> {
    let window = conn.generate_id().map_err(Error::from)?;
    let mask = EventMask::EXPOSURE
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::KEY_PRESS
        | EventMask::KEY_RELEASE
        | EventMask::FOCUS_CHANGE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION;
    conn.create_window(
        depth,
        window,
        root,
        0,
        0,
        width as u16,
        height as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().background_pixel(0).event_mask(mask),
    )
    .map_err(Error::from)?;
    conn.change_property32(PropMode::REPLACE, window, n.protocols, AtomEnum::ATOM, &[n.delete]).map_err(Error::from)?;
    conn.change_property8(PropMode::REPLACE, window, n.net_name, n.utf8, title.as_bytes()).map_err(Error::from)?;
    conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())
        .map_err(Error::from)?;
    let gc = conn.generate_id().map_err(Error::from)?;
    conn.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0)).map_err(Error::from)?;
    conn.map_window(window).map_err(Error::from)?;
    Ok((window, gc))
}

/// Opens the windows newly wanted beside the main one, shuts those no longer, hides, shows and raises the rest;
/// whether any was opened or shown, and so is to be drawn.
fn step(
    conn: &RustConnection,
    screen: (u32, u8),
    names: &Names,
    scale: f32,
    app: &mut impl App,
    beside: &mut Vec<Side>,
) -> Result<bool, Error> {
    let wanted = app.beside();
    let mut drawn = false;
    for b in beside.extract_if(.., |b| !wanted.iter().any(|w| w.id == b.want.id)) {
        conn.free_gc(b.gc).map_err(Error::from)?;
        conn.destroy_window(b.window).map_err(Error::from)?;
        drawn = true;
    }
    for w in wanted {
        let Some(b) = beside.iter_mut().find(|b| b.want.id == w.id) else {
            if w.shown {
                let (window, gc) = open(conn, screen, names, &w.title, w.size)?;
                app.aim(Some(w.id));
                app.event(Event::Resize { width: w.size.0, height: w.size.1, scale });
                beside.push(Side { size: w.size, want: w, window, gc });
                drawn = true;
            }
            continue;
        };
        if b.want.shown != w.shown {
            match w.shown {
                true => conn.map_window(b.window).map_err(Error::from)?,
                false => conn.unmap_window(b.window).map_err(Error::from)?,
            };
            drawn = true;
        }
        if w.front > b.want.front {
            conn.map_window(b.window).map_err(Error::from)?;
            // 1: asked by an application, as the pager's own asking is 2.
            let ask = ClientMessageEvent::new(32, b.window, names.active, [1, 0, 0, 0, 0]);
            let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
            conn.send_event(false, screen.0, to, ask).map_err(Error::from)?;
        }
        b.want = w;
    }
    if drawn {
        conn.flush().map_err(Error::from)?;
    }
    Ok(drawn)
}

/// The window an event came to.
fn where_of(e: &XEvent) -> Option<u32> {
    Some(match e {
        XEvent::Expose(e) => e.window,
        XEvent::ConfigureNotify(e) => e.window,
        XEvent::MotionNotify(e) => e.event,
        XEvent::ButtonPress(e) | XEvent::ButtonRelease(e) => e.event,
        XEvent::KeyPress(e) | XEvent::KeyRelease(e) => e.event,
        XEvent::FocusOut(e) => e.event,
        XEvent::ClientMessage(e) => e.window,
        _ => return None,
    })
}

/// The atoms of the drag and drop protocol.
struct Dnd {
    enter: u32,
    position: u32,
    status: u32,
    drop: u32,
    finished: u32,
    selection: u32,
    copy: u32,
    uris: u32,
    into: u32,
}

/// Sends the window `to` one of the drag and drop protocol's messages.
fn tell(conn: &RustConnection, to: u32, kind: u32, data: [u32; 5]) -> Result<(), Error> {
    let message = ClientMessageEvent::new(32, to, kind, data);
    conn.send_event(false, to, EventMask::NO_EVENT, message).map_err(Error::from)?;
    conn.flush().map_err(Error::from)
}

/// The local files in a `text/uri-list`, their `%xx` escapes undone.
fn files(list: &[u8]) -> Vec<std::path::PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let text = String::from_utf8_lossy(list);
    let path = |line: &str| {
        let rest = line.strip_prefix("file://")?;
        let rest = &rest[rest.find('/')?..];
        let (mut out, bytes) = (Vec::new(), rest.as_bytes());
        let mut i = 0;
        while i < bytes.len() {
            let hex = bytes.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
            match (bytes[i], hex) {
                (b'%', Some(b)) => (out.push(b), i += 3),
                (b, _) => (out.push(b), i += 1),
            };
        }
        Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&out)))
    };
    text.lines().map(str::trim).filter(|l| !l.starts_with('#')).filter_map(path).collect()
}

pub(crate) fn put(
    conn: &RustConnection,
    window: u32,
    gc: u32,
    depth: u8,
    f: &Frame<'_>,
    max: usize,
) -> Result<(), Error> {
    let width = (f.stride / 4) as u16;
    let rows = ((max - 64) / f.stride).max(1);
    let mut y = 0;
    while y < f.height as usize {
        let n = rows.min(f.height as usize - y);
        let data = &f.bytes[y * f.stride..(y + n) * f.stride];
        conn.put_image(ImageFormat::Z_PIXMAP, window, gc, width, n as u16, 0, y as i16, 0, depth, data)
            .map_err(Error::from)?;
        y += n;
    }
    Ok(())
}

/// A window or the screen took a size: the window's own resize, or the screen's new resolution with the scale it
/// brings; nothing when neither the size nor the scale changed. The screen's height in millimetres is the one read
/// at start, as the core protocol tells no other.
fn configured(screen: bool, (w, h): (u16, u16), mm: u16, size: &mut (u32, u32), scale: &mut f32) -> Option<Event> {
    if screen {
        let now = dpi_scale(h, mm);
        if now == *scale {
            return None;
        }
        *scale = now;
    } else {
        let s = (u32::from(w), u32::from(h));
        if s == *size {
            return None;
        }
        *size = s;
    }
    Some(Event::Resize { width: size.0, height: size.1, scale: *scale })
}

fn dpi_scale(px: u16, mm: u16) -> f32 {
    if mm == 0 {
        return 1.0;
    }
    let dpi = f32::from(px) * 25.4 / f32::from(mm);
    ((dpi / 96.0 * 4.0).round() / 4.0).clamp(1.0, 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_snaps_to_quarters() {
        assert_eq!(dpi_scale(1080, 286), 1.0);
        assert_eq!(dpi_scale(2160, 286), 2.0);
        assert_eq!(dpi_scale(1080, 0), 1.0);
    }

    #[test]
    fn a_new_screen_resolution_brings_its_scale() {
        let (mut size, mut scale) = ((800, 600), dpi_scale(1080, 286));
        let resized = |e: Option<Event>| match e {
            Some(Event::Resize { width, height, scale }) => Some((width, height, scale)),
            _ => None,
        };
        assert_eq!(resized(configured(true, (1920, 1080), 286, &mut size, &mut scale)), None, "nothing changed");
        let doubled = configured(true, (3840, 2160), 286, &mut size, &mut scale);
        assert_eq!(resized(doubled), Some((800, 600, 2.0)), "the window keeps its size and takes the new scale");
        let moved = configured(false, (1000, 700), 286, &mut size, &mut scale);
        assert_eq!(resized(moved), Some((1000, 700, 2.0)), "and its resizes carry it on");
        assert_eq!(resized(configured(false, (1000, 700), 286, &mut size, &mut scale)), None);
    }
}

#[cfg(test)]
mod drop_tests {
    #[test]
    fn dropped_uris_become_local_paths() {
        let list =
            b"# from the file manager\r\nfile:///home/me/My%20Skin.djsskin\r\nfile://host/tmp/a.lrc\r\nhttps://x/y\r\n";
        let got = super::files(list);
        assert_eq!(got, [std::path::PathBuf::from("/home/me/My Skin.djsskin"), "/tmp/a.lrc".into()]);
    }
}

#[cfg(test)]
mod beside_tests {
    use super::*;

    /// What happened, and to which window.
    type Heard = (Option<u32>, Event);

    /// An app with a window beside its main one, telling a watcher all that happens to it.
    struct Two {
        beside: Vec<Beside>,
        aim: Option<u32>,
        heard: std::sync::mpsc::Sender<Heard>,
        over: bool,
    }

    impl App for Two {
        fn event(&mut self, event: Event) -> bool {
            match (self.aim, event) {
                (Some(id), Event::Close) => self.beside.retain(|b| b.id != id),
                // The middle button ends it, the right one puts the other window away or back.
                (_, Event::Button { button: 2, .. }) => self.over = true,
                (_, Event::Button { button: 3, pressed: true }) => {
                    self.beside.iter_mut().for_each(|b| b.shown = !b.shown)
                }
                _ => {}
            }
            self.heard.send((self.aim, event)).is_ok()
        }
        fn aim(&mut self, window: Option<u32>) {
            self.aim = window;
        }
        fn beside(&mut self) -> Vec<Beside> {
            self.beside.clone()
        }
        fn dropped(&mut self, _: Vec<std::path::PathBuf>) -> bool {
            false
        }
        fn animating(&self) -> bool {
            false
        }
        fn closing(&self) -> bool {
            self.over
        }
        fn draw(&mut self, present: &mut dyn FnMut(Frame<'_>)) {
            present(Frame { bytes: &[10; 64 * 48 * 4], stride: 64 * 4, width: 64, height: 48 });
        }
        fn draw_beside(&mut self, _: u32, present: &mut dyn FnMut(Frame<'_>)) {
            present(Frame { bytes: &[200; 32 * 24 * 4], stride: 32 * 4, width: 32, height: 24 });
        }
    }

    #[test]
    #[ignore = "opens windows on the X server DISPLAY names"]
    fn a_window_beside_the_main_one_is_drawn_heard_and_shut_by_itself() {
        use std::time::Duration;
        use x11rb::protocol::xproto::{ButtonPressEvent, KeyButMask, MapState};
        let (heard, hear) = std::sync::mpsc::channel();
        let app = std::thread::spawn(move || {
            let want = Beside { id: 3, title: "Mixer".into(), size: (32, 24), shown: true, front: 0 };
            let mut app = Two { beside: vec![want], aim: None, heard, over: false };
            run("Main", 64, 48, &mut app)
        });
        let wait = |want: &dyn Fn(&Heard) -> bool| loop {
            let got = hear.recv_timeout(Duration::from_secs(10)).expect("it is told of");
            if want(&got) {
                break;
            }
        };
        wait(&|e| matches!(e, (Some(3), Event::Resize { width: 32, height: 24, .. })));
        let (conn, screen) = RustConnection::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let named = |name: &str| {
            let all = conn.query_tree(root).unwrap().reply().unwrap().children;
            all.into_iter().find(|&w| {
                let p = conn.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 64).unwrap();
                p.reply().is_ok_and(|p| p.value == name.as_bytes())
            })
        };
        let soon = |what: &str, f: &dyn Fn() -> bool| {
            let done = (0..100).any(|_| f() || (std::thread::sleep(Duration::from_millis(50)), false).1);
            assert!(done, "{what}");
        };
        let pixel = |w: u32| {
            let i = conn.get_image(ImageFormat::Z_PIXMAP, w, 5, 5, 1, 1, u32::MAX).unwrap().reply();
            i.map(|i| i.data[0]).unwrap_or(0)
        };
        let (main, mixer) = (named("Main").expect("the main window"), named("Mixer").expect("the one beside it"));
        // No window manager is counted on to put them apart, and what is under another is not drawn.
        conn.configure_window(mixer, &ConfigureWindowAux::new().x(200)).unwrap();
        soon("both are drawn, each with its own", &|| (pixel(main), pixel(mixer)) == (10, 200));
        let press = |w: u32, button: u8| {
            let e = ButtonPressEvent {
                response_type: x11rb::protocol::xproto::BUTTON_PRESS_EVENT,
                detail: button,
                sequence: 0,
                time: 0,
                root,
                event: w,
                child: 0,
                root_x: 0,
                root_y: 0,
                event_x: 7,
                event_y: 8,
                state: KeyButMask::default(),
                same_screen: true,
            };
            conn.send_event(false, w, EventMask::BUTTON_PRESS, e).unwrap();
            conn.flush().unwrap();
        };
        press(mixer, 1);
        wait(&|e| *e == (Some(3), Event::Button { button: 1, pressed: true }));
        press(main, 1);
        wait(&|e| *e == (None, Event::Button { button: 1, pressed: true }));
        let up = |w: u32| {
            let a = conn.get_window_attributes(w).unwrap().reply();
            a.is_ok_and(|a| a.map_state == MapState::VIEWABLE)
        };
        press(main, 3);
        soon("it is put away", &|| !up(mixer));
        press(main, 3);
        soon("and is back, drawn again", &|| up(mixer) && pixel(mixer) == 200);
        // Shut from its frame, it alone goes.
        let atom = |n: &[u8]| conn.intern_atom(false, n).unwrap().reply().unwrap().atom;
        tell(&conn, mixer, atom(b"WM_PROTOCOLS"), [atom(b"WM_DELETE_WINDOW"), 0, 0, 0, 0]).unwrap();
        wait(&|e| *e == (Some(3), Event::Close));
        soon("it is gone", &|| named("Mixer").is_none());
        assert!(up(main));
        press(main, 2);
        app.join().unwrap().unwrap();
    }
}
