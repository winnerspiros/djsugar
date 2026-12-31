#[cfg(target_os = "linux")]
pub mod out;
#[cfg(target_os = "linux")]
mod x11;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Resize {
        width: u32,
        height: u32,
        scale: f32,
    },
    Redraw,
    Pointer {
        x: f32,
        y: f32,
    },
    Button {
        button: u8,
        pressed: bool,
    },
    /// A key; `mods` is the X modifier mask: 1 Shift, 4 Control, 8 Alt. `code` is where the key sits, whatever
    /// the layout; `repeat` marks a press the system made of a key held down.
    Key {
        sym: u32,
        code: u8,
        pressed: bool,
        repeat: bool,
        mods: u16,
    },
    /// The window lost the keyboard; keys held go up unseen.
    Unfocused,
    Close,
}

#[derive(Debug)]
pub struct Frame<'a> {
    pub bytes: &'a [u8],
    pub stride: usize,
    pub width: u32,
    pub height: u32,
}

/// A window beside the main one.
#[derive(Clone, Debug, PartialEq)]
pub struct Beside {
    pub id: u32,
    pub title: String,
    /// The size it opens at.
    pub size: (u32, u32),
    /// Off the screen for now when not.
    pub shown: bool,
    /// Grows each time it is asked to the front, and may fall back to 0 once another is.
    pub front: u32,
}

pub trait App {
    fn event(&mut self, event: Event) -> bool;
    /// Which window the events after this are in, by its id; the main one when none.
    fn aim(&mut self, _window: Option<u32>) {}
    /// The windows there should be beside the main one, asked after each batch of events. A [`Event::Close`] in
    /// one asks the app to want it no longer.
    fn beside(&mut self) -> Vec<Beside> {
        Vec::new()
    }
    /// Draws window `id`, after the main one.
    fn draw_beside(&mut self, _id: u32, _present: &mut dyn FnMut(Frame<'_>)) {}
    /// Files dragged from a file manager and let go on the window; true when it is to be drawn again.
    fn dropped(&mut self, files: Vec<std::path::PathBuf>) -> bool;
    fn animating(&self) -> bool;
    /// The app asked to close.
    fn closing(&self) -> bool {
        false
    }
    /// A size the app wants its window to take, asked after each batch of events.
    fn wanted_size(&mut self) -> Option<(u32, u32)> {
        None
    }
    fn draw(&mut self, present: &mut dyn FnMut(Frame<'_>));
}

#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

#[cfg(target_os = "linux")]
impl Error {
    fn from(e: impl std::fmt::Display) -> Self {
        Self(e.to_string())
    }
}

#[cfg(target_os = "linux")]
pub fn run(title: &str, width: u32, height: u32, app: &mut impl App) -> Result<(), Error> {
    x11::run(title, width, height, app)
}

pub mod keysym {
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    pub const RETURN: u32 = 0xff0d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const END: u32 = 0xff57;
    pub const DELETE: u32 = 0xffff;
    /// F1; F2 to F12 follow it.
    pub const F1: u32 = 0xffbe;
    pub const AUDIO_PLAY: u32 = 0x1008_ff14;
    pub const AUDIO_PREV: u32 = 0x1008_ff16;
    pub const AUDIO_NEXT: u32 = 0x1008_ff17;

    pub fn char(sym: u32) -> Option<char> {
        match sym {
            0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
            0x0100_0000..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
            0x7c1..=0x7d9 => char::from_u32(sym - 0x7c1 + 0x391),
            0x7e1..=0x7f9 => char::from_u32(sym - 0x7e1 + 0x3b1),
            _ => None,
        }
    }
}
