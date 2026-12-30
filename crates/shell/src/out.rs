//! A window without a frame filling one of the other monitors, for a venue screen's picture to be put on.

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt, CreateGCAux, CreateWindowAux, WindowClass};
use x11rb::rust_connection::RustConnection;

use crate::{Error, Frame};

/// A monitor besides the main one, where it lies on the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub name: String,
    pub at: (i16, i16),
    pub size: (u16, u16),
}

/// The monitors other than the main one, as the display server lays them.
pub fn monitors() -> Result<Vec<Monitor>, Error> {
    let (conn, screen) = RustConnection::connect(None).map_err(Error::from)?;
    let root = conn.setup().roots[screen].root;
    let all = conn.randr_get_monitors(root, true).map_err(Error::from)?.reply().map_err(Error::from)?;
    let mut out = Vec::new();
    for m in all.monitors.iter().filter(|m| !m.primary) {
        let name = conn.get_atom_name(m.name).map_err(Error::from)?.reply().map_err(Error::from)?;
        out.push(Monitor {
            name: String::from_utf8_lossy(&name.name).into_owned(),
            at: (m.x, m.y),
            size: (m.width, m.height),
        });
    }
    Ok(out)
}

/// The window on a monitor, kept above all and left alone by the window manager.
#[derive(Debug)]
pub struct Shown {
    conn: RustConnection,
    window: u32,
    gc: u32,
    depth: u8,
    max: usize,
    size: (u16, u16),
}

impl Shown {
    pub fn open(m: &Monitor) -> Result<Self, Error> {
        let (conn, screen) = RustConnection::connect(None).map_err(Error::from)?;
        let root = &conn.setup().roots[screen];
        let (parent, depth) = (root.root, root.root_depth);
        let window = conn.generate_id().map_err(Error::from)?;
        let aux = CreateWindowAux::new().background_pixel(0).override_redirect(1);
        let (w, h) = (m.size.0.max(1), m.size.1.max(1));
        conn.create_window(depth, window, parent, m.at.0, m.at.1, w, h, 0, WindowClass::INPUT_OUTPUT, 0, &aux)
            .map_err(Error::from)?;
        let gc = conn.generate_id().map_err(Error::from)?;
        conn.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0)).map_err(Error::from)?;
        conn.map_window(window).map_err(Error::from)?;
        conn.flush().map_err(Error::from)?;
        let max = conn.maximum_request_bytes();
        Ok(Self { conn, window, gc, depth, max, size: (w, h) })
    }

    pub fn size(&self) -> (u32, u32) {
        (u32::from(self.size.0), u32::from(self.size.1))
    }

    /// Puts a picture in the window's own pixel order (blue, green, red, unused) at its top left.
    pub fn show(&self, f: &Frame<'_>) -> Result<(), Error> {
        crate::x11::put(&self.conn, self.window, self.gc, self.depth, f, self.max)?;
        self.conn.flush().map_err(Error::from)
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        let _ = self.conn.destroy_window(self.window);
        let _ = self.conn.flush();
    }
}
