//! Hardware controllers. Each MIDI or HID device with a mapping drives the engine's controls; what a mapping asks of the
//! library (move the selection, load the selected track) is handed to the app here.

use std::collections::HashMap;
use std::sync::Arc;

use djsugar_control::{ControlHandle, ControlRegistry};
use djsugar_controllers::{Controllers, MappingChoice};

/// The mapping picked for each device, by its key: `auto` is never written, `off`, `keys` or a mapping file name.
const CHOICES: &str = "controllers.tsv";

fn read_choices() -> HashMap<String, MappingChoice> {
    let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(CHOICES)).ok()).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(key, what)| {
            let choice = match what {
                "off" => MappingChoice::Off,
                "keys" => MappingChoice::Instrument,
                file => MappingChoice::File(djsugar_controllers::current_file(file).to_owned()),
            };
            (key.to_owned(), choice)
        })
        .collect()
}

fn write_choices(choices: &HashMap<String, MappingChoice>) {
    let mut lines: Vec<String> = choices
        .iter()
        .filter_map(|(key, c)| {
            let what = match c {
                MappingChoice::Off => "off",
                MappingChoice::Instrument => "keys",
                MappingChoice::File(f) => f,
                MappingChoice::Auto | MappingChoice::Own(_) => return None,
            };
            Some(format!("{key}\t{what}"))
        })
        .collect();
    lines.sort();
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::write(d.join(CHOICES), lines.join("\n"));
    }
}

/// What a controller asked of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Move the selection this many rows down.
    Move(isize),
    /// Load the selected track on this deck.
    Load(usize),
    /// Move to the shelf this many down the library's side list.
    Shelf(isize),
    /// Play sampler pad `.1` of deck `.0`, as its pad on screen does.
    Pad(usize, usize),
    /// Load the track after (1) or before (-1) the deck's own in the list shown.
    Step(usize, isize),
    /// Give the deck's track this many stars more (or fewer).
    Stars(usize, isize),
    /// Load deck `.1`'s track on deck `.0`.
    Clone(usize, usize),
    /// Colour the deck's track as near this 0xRRGGBB as the palette has; none when negative.
    Colour(usize, i64),
    /// Automix: mix into the waiting track now.
    MixNow,
    /// Automix: load the track after the waiting one in its place.
    MixSkip,
}

/// Per deck: track steps, star steps and clones asked for, and its track's colour.
struct DeckAsks {
    next: ControlHandle,
    prev: ControlHandle,
    up: ControlHandle,
    down: ControlHandle,
    clone: ControlHandle,
    colour: ControlHandle,
    /// The colour last shown, so a mapping's write is told from it.
    shown: std::cell::Cell<f64>,
}

/// The library side list's and track list's numbers for `[Library],focused_widget`.
const FOCUS_SHELVES: f64 = 2.0;
const FOCUS_TRACKS: f64 = 3.0;

/// Knobs that send steps, and which way each turns the selection.
const KNOBS: [(&str, &str); 4] = [
    ("[Library]", "MoveVertical"),
    ("[Library]", "ScrollVertical"),
    ("[Playlist]", "SelectTrackKnob"),
    ("[Library]", "SelectTrackKnob"),
];
/// Buttons that move the selection one row.
const BUTTONS: [(&str, &str, isize); 6] = [
    ("[Library]", "MoveDown", 1),
    ("[Library]", "MoveUp", -1),
    ("[Playlist]", "SelectNextTrack", 1),
    ("[Playlist]", "SelectPrevTrack", -1),
    ("[Library]", "SelectNextTrack", 1),
    ("[Library]", "SelectPrevTrack", -1),
];

pub struct Desk {
    devices: Option<Controllers>,
    knobs: Vec<ControlHandle>,
    buttons: Vec<(ControlHandle, isize)>,
    loads: Vec<ControlHandle>,
    /// Where the library knob points: the side list or the tracks.
    focus: ControlHandle,
    focus_next: ControlHandle,
    /// Sampler pads, which ask for their pad's sound.
    pads: Vec<ControlHandle>,
    decks: Vec<DeckAsks>,
    /// `[AutoDJ]` fade_now and skip_next.
    automix: [ControlHandle; 2],
    /// Where the mappings DJ Sugar ships are.
    bundled: Option<std::path::PathBuf>,
}

impl std::fmt::Debug for Desk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desk").field("watching", &self.devices.is_some()).finish()
    }
}

/// What `h` has counted since it was last taken.
fn take(h: &ControlHandle) -> isize {
    let n = h.get();
    if n != 0.0 {
        h.set(h.get() - n);
    }
    n as isize
}

/// Where the bundled mappings are: beside the samples when the app is told where its files are, or in its own
/// folder, where a phone's package unpacks them; else where the mappings are looked for.
pub(crate) fn mappings_dir() -> Option<std::path::PathBuf> {
    let told = std::env::var_os("DJSUGAR_RES").map(|d| std::path::PathBuf::from(d).join("controllers"));
    let own = || crate::store::dir().map(|d| d.join("controllers"));
    let dir = told.filter(|d| d.is_dir()).or_else(|| own().filter(|d| d.is_dir()));
    dir.or_else(djsugar_controllers::default_mappings_dir)
}

impl Desk {
    /// The library's controls, with devices watched when the mappings are found.
    pub fn start(reg: &Arc<ControlRegistry>, decks: usize) -> Self {
        let dir = mappings_dir();
        djsugar_controllers::set_log(crate::log::note);
        if let Some(own) = Self::own_dir() {
            djsugar_controllers::set_own_dir(own);
        }
        let devices = dir.clone().map(|dir| Controllers::start(reg.clone(), dir, read_choices(), Default::default()));
        Self { devices, bundled: dir, ..Self::controls(reg, decks) }
    }

    /// The library's controls alone.
    fn controls(reg: &Arc<ControlRegistry>, decks: usize) -> Self {
        let knobs = KNOBS.iter().map(|(g, k)| reg.free(g, k)).collect();
        let buttons = BUTTONS.iter().map(|(g, k, by)| (reg.free(g, k), *by)).collect();
        let loads = (1..=decks).map(|d| reg.free(&format!("[Channel{d}]"), "LoadSelectedTrack")).collect();
        let pads = (1..=16).map(|n| reg.free(&format!("[Sampler{n}]"), "LoadSelectedTrack")).collect();
        let focus = reg.free("[Library]", "focused_widget");
        focus.set(FOCUS_TRACKS);
        let decks = (1..=decks)
            .map(|d| {
                let g = format!("[Channel{d}]");
                let colour = reg.free(&g, "track_color");
                colour.set(-1.0);
                DeckAsks {
                    next: reg.free(&g, "NextTrack"),
                    prev: reg.free(&g, "PrevTrack"),
                    up: reg.free(&g, "stars_up"),
                    down: reg.free(&g, "stars_down"),
                    clone: reg.free(&g, "CloneFromDeck"),
                    colour,
                    shown: std::cell::Cell::new(-1.0),
                }
            })
            .collect();
        Self {
            devices: None,
            knobs,
            buttons,
            loads,
            focus,
            focus_next: reg.free("[Library]", "MoveFocusForward"),
            pads,
            decks,
            automix: ["fade_now", "skip_next"].map(|k| reg.free("[AutoDJ]", k)),
            bundled: None,
        }
    }

    /// What the controllers asked for since the last call.
    pub fn poll(&self) -> Vec<Ask> {
        let turned: isize = self.knobs.iter().map(take).sum();
        let pressed: isize = self.buttons.iter().map(|(h, by)| take(h) * by).sum();
        if take(&self.focus_next) > 0 {
            self.focus.set(if self.focus.get() == FOCUS_SHELVES { FOCUS_TRACKS } else { FOCUS_SHELVES });
        }
        let mut asks = Vec::new();
        if self.focus.get() == FOCUS_SHELVES {
            if turned != 0 {
                asks.push(Ask::Shelf(turned));
            }
            if pressed != 0 {
                asks.push(Ask::Move(pressed));
            }
        } else if turned + pressed != 0 {
            asks.push(Ask::Move(turned + pressed));
        }
        // Samplers 1-4 and 9-12 are deck 1's pads 1-8, 5-8 and 13-16 deck 2's.
        for (n, h) in self.pads.iter().enumerate() {
            if take(h) > 0 {
                asks.push(Ask::Pad((n / 4) % 2, (n % 4) + 4 * (n / 8)));
            }
        }
        // A load also takes the focus back to the tracks.
        if self.loads.iter().any(|h| h.get() > 0.0) {
            self.focus.set(FOCUS_TRACKS);
        }
        let [now, skip] = &self.automix;
        if take(now) > 0 {
            asks.push(Ask::MixNow);
        }
        if take(skip) > 0 {
            asks.push(Ask::MixSkip);
        }
        asks.extend(self.loads.iter().enumerate().filter(|(_, h)| take(h) > 0).map(|(d, _)| Ask::Load(d)));
        for (d, a) in self.decks.iter().enumerate() {
            let step = (take(&a.next) > 0) as isize - (take(&a.prev) > 0) as isize;
            if step != 0 {
                asks.push(Ask::Step(d, step));
            }
            let stars = (take(&a.up) > 0) as isize - (take(&a.down) > 0) as isize;
            if stars != 0 {
                asks.push(Ask::Stars(d, stars));
            }
            // CloneFromDeck is set to the deck to copy, counted from 1.
            let from = a.clone.get();
            if from != 0.0 {
                a.clone.set(0.0);
                if from >= 1.0 && from as usize <= self.decks.len() && from as usize != d + 1 {
                    asks.push(Ask::Clone(d, from as usize - 1));
                }
            }
            let c = a.colour.get();
            if c != a.shown.get() {
                a.shown.set(c);
                asks.push(Ask::Colour(d, c as i64));
            }
        }
        asks
    }

    /// Shows deck `deck`'s track colour (0xRRGGBB, or -1 for none) to the mappings.
    pub fn show_colour(&self, deck: usize, rgb: i64) {
        if let Some(a) = self.decks.get(deck)
            && a.shown.get() != rgb as f64
        {
            a.shown.set(rgb as f64);
            a.colour.set(rgb as f64);
        }
    }

    /// Each device plugged in and what it runs, for the settings page.
    pub fn ports(&self) -> Vec<(String, String)> {
        let Some(devices) = &self.devices else { return Vec::new() };
        let ports = devices.ports().into_iter().filter(|p| !djsugar_controllers::is_system_port(&p.name));
        ports
            .map(|p| {
                let runs = match (p.problem, p.running, p.keys) {
                    (Some(why), ..) => why,
                    (None, Some(mapping), _) => mapping,
                    (None, None, true) => "Keyboard".into(),
                    (None, None, false) => "No mapping".into(),
                };
                (p.name, runs)
            })
            .collect()
    }

    /// Looks for devices again: those that failed to open, Bluetooth ones nearby, USB ones to be allowed.
    pub fn refresh(&self) {
        if let Some(d) = &self.devices {
            d.refresh();
        }
    }

    /// How looking for Bluetooth controllers stands, and those known.
    pub fn bluetooth(&self) -> (String, Vec<(String, String)>) {
        self.devices.as_ref().map(Controllers::bluetooth).unwrap_or_default()
    }

    pub fn set_bluetooth_auto(&self, on: bool) {
        if let Some(d) = &self.devices {
            d.set_bluetooth_auto(on);
        }
    }

    /// The nth device listed by [`Desk::ports`].
    pub fn port(&self, n: usize) -> Option<String> {
        let devices = self.devices.as_ref()?;
        devices.ports().into_iter().map(|p| p.name).filter(|name| !djsugar_controllers::is_system_port(name)).nth(n)
    }

    /// Every mapping, by name, with its file, in name order.
    pub fn mappings(&self) -> Vec<(String, String)> {
        let mut all = self.devices.as_ref().map(Controllers::mappings).unwrap_or_default();
        all.sort_by_key(|(name, _)| name.to_lowercase());
        all
    }

    /// The name of the mapping Automatic picks for `port`.
    pub fn auto_mapping(&self, port: &str) -> Option<String> {
        self.devices.as_ref()?.auto_mapping(port)
    }

    /// The mapping file `port` was given, if one was.
    pub fn picked(&self, port: &str) -> MappingChoice {
        self.devices.as_ref().map_or(MappingChoice::Auto, |d| d.choice(port))
    }

    /// Gives `port` another mapping, kept for the next start.
    pub fn pick(&self, port: &str, choice: MappingChoice) {
        if let Some(d) = &self.devices {
            d.set_choice(port, choice);
            write_choices(&d.choices());
        }
    }

    /// Listens for Bluetooth controllers nearby now.
    pub fn search_bluetooth(&self) {
        if let Some(d) = &self.devices {
            d.search_bluetooth();
        }
    }

    /// Where the DJ's own mappings are kept.
    pub fn own_dir() -> Option<std::path::PathBuf> {
        crate::store::dir().map(|d| d.join("controller-mappings"))
    }

    /// The DJ's own mappings, by name.
    pub fn own(&self) -> Vec<djsugar_controllers::own::OwnMapping> {
        Self::own_dir().map(|d| djsugar_controllers::own::all(&d)).unwrap_or_default()
    }

    /// The mapping `port` runs now, to edit: its own one, or a copy of the shipped one it runs, or an empty one.
    pub fn editable(&self, port: &str) -> djsugar_controllers::format::DjSugarMapping {
        use djsugar_controllers::format::DjSugarMapping;
        let shipped = |file: &str| {
            let path = self.bundled.as_ref()?.join(file);
            let m = djsugar_controllers::Mapping::load(&path).ok()?;
            let mut mine = DjSugarMapping::from_stock(&m);
            mine.imported = None;
            Some(mine)
        };
        let found = match self.picked(port) {
            MappingChoice::Own(p) => DjSugarMapping::read(&p).ok(),
            MappingChoice::File(f) => shipped(&f),
            MappingChoice::Auto => {
                let file = self.mappings().into_iter().find(|(n, _)| Some(n) == self.auto_mapping(port).as_ref());
                file.and_then(|(_, f)| shipped(&f))
            }
            MappingChoice::Off | MappingChoice::Instrument => None,
        };
        found.unwrap_or_else(|| {
            let mut m = DjSugarMapping::new(port);
            m.controller.ports = vec![port.to_owned()];
            m
        })
    }

    /// Keeps `mapping` as the own mapping `id` (a new one when None) and has `port` run it; its id.
    pub fn keep(
        &self,
        port: &str,
        id: Option<&str>,
        mapping: djsugar_controllers::format::DjSugarMapping,
    ) -> Result<String, String> {
        use djsugar_controllers::own;
        let dir = Self::own_dir().ok_or("Nowhere to keep it")?;
        let based_on = mapping.based_on.clone().unwrap_or_default();
        let name = mapping.name.clone();
        let id = match id {
            Some(id) => {
                let m = own::OwnMapping { id: id.to_owned(), name, based_on, mapping };
                own::save(&dir, &m).map_err(|e| e.to_string())?;
                m.id
            }
            None => own::save_new(&dir, &name, &based_on, mapping).map_err(|e| e.to_string())?.id,
        };
        self.pick(port, MappingChoice::Own(own::path(&dir, &id)));
        if let Some(d) = &self.devices {
            d.refresh();
        }
        Ok(id)
    }

    /// Takes in a mapping file as one of the DJ's own; its name.
    pub fn import(&self, file: &std::path::Path) -> Result<String, String> {
        use djsugar_controllers::djscon;
        let (dir, bundled) = (Self::own_dir().ok_or("Nowhere to keep it")?, self.bundled.clone().unwrap_or_default());
        let name = file.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if djscon::is_package(file) || file.is_dir() || name.ends_with(".zip") || djscon::is_xml_mapping(&name) {
            let taken = djscon::take_in(file, &dir, &bundled);
            if let Some(d) = &self.devices {
                d.refresh();
            }
            let (ok, bad): (Vec<_>, Vec<_>) = taken.into_iter().partition(|(_, r)| r.is_ok());
            let names: Vec<String> = ok.iter().filter_map(|(_, r)| djscon::read_name(r.as_ref().ok()?)).collect();
            let why: Vec<String> = bad.into_iter().filter_map(|(n, r)| Some(format!("{n}: {}", r.err()?))).collect();
            return match (names.is_empty(), why.is_empty()) {
                (_, true) => Ok(names.join(", ")),
                (true, false) => Err(why.join("; ")),
                (false, false) => Ok(format!("{} (not {})", names.join(", "), why.join("; "))),
            };
        }
        djsugar_controllers::share::import(file, &bundled, &dir).map(|m| m.name)
    }

    /// The own mapping `id` written as one file to hand on, in the scratch folder; its path and a name for it.
    pub fn export(&self, id: &str) -> Result<(std::path::PathBuf, String), String> {
        use djsugar_controllers::{own, share};
        let dir = Self::own_dir().ok_or("Nowhere to read it")?;
        let m = own::OwnMapping::read(&own::path(&dir, id)).ok_or("It is gone")?;
        let out = dir.join(".export");
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let file = out.join(format!("{id}.json"));
        let bundled = self.bundled.clone().unwrap_or_default();
        share::export(&m.mapping, &bundled, &dir).write(&file).map_err(|e| e.to_string())?;
        Ok((file, format!("{}.json", m.name)))
    }

    /// The mapping `port` runs, written to the scratch folder as a `.djscon` package or, `xml`, as a zip of an XML
    /// mapping (.midi.xml / .hid.xml) and its scripts; its path and a name for it.
    pub fn export_as(&self, port: &str, xml: bool) -> Result<(std::path::PathBuf, String), String> {
        use djsugar_controllers::djscon;
        let file = match self.picked(port) {
            MappingChoice::File(f) => Some(f),
            MappingChoice::Auto => {
                let auto = self.auto_mapping(port);
                self.mappings().into_iter().find(|(n, _)| Some(n) == auto.as_ref()).map(|(_, f)| f)
            }
            MappingChoice::Own(_) => return Err("It is one of yours: hand it on from the list of your mappings".into()),
            MappingChoice::Off | MappingChoice::Instrument => None,
        };
        let path = self.bundled.clone().unwrap_or_default().join(file.ok_or("It runs no mapping")?);
        let m = djsugar_controllers::Mapping::load(&path)?;
        let stem = djscon::file_stem(&path.to_string_lossy());
        let (bytes, name) = if xml {
            (djscon::export_xml(&m, &stem), format!("{stem}.zip"))
        } else {
            (djscon::export_djscon(&m), format!("{stem}.{}", djscon::EXTENSION))
        };
        let out = Self::own_dir().ok_or("Nowhere to write it")?.join(".export");
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let file = out.join(&name);
        std::fs::write(&file, bytes.map_err(|w| w.0)?).map_err(|e| e.to_string())?;
        Ok((file, name))
    }

    /// Deletes the own mapping `id`; controllers running it go back to Automatic.
    pub fn delete(&self, id: &str) -> Result<(), String> {
        let dir = Self::own_dir().ok_or("Nowhere to read it")?;
        let path = djsugar_controllers::own::path(&dir, id);
        if let Some(d) = &self.devices {
            for (port, choice) in d.choices() {
                if choice == MappingChoice::Own(path.clone()) {
                    d.set_choice(&port, MappingChoice::Auto);
                }
            }
            write_choices(&d.choices());
        }
        djsugar_controllers::own::delete(&dir, id).map_err(|e| e.to_string())
    }

    /// Keeps what the controllers send for the editor to see, while on.
    pub fn watch(&self, on: bool) {
        if let Some(d) = &self.devices {
            d.set_monitor(on);
        }
    }

    /// Where MIDI keyboards' notes go, or nowhere.
    pub fn set_note_sink(&self, sink: Option<djsugar_controllers::NoteSink>) {
        if let Some(d) = &self.devices {
            d.set_note_sink(sink);
        }
    }

    /// Where control surfaces' messages go, or nowhere.
    pub fn set_surface_sink(&self, sink: Option<djsugar_controllers::SurfaceSink>) {
        if let Some(d) = &self.devices {
            d.set_surface_sink(sink);
        }
    }

    /// Where the transport buttons of keyboards and surfaces go, or nowhere.
    pub fn set_transport_sink(&self, sink: Option<djsugar_controllers::TransportSink>) {
        if let Some(d) = &self.devices {
            d.set_transport_sink(sink);
        }
    }

    /// Sends `bytes` back to a keyboard or surface.
    pub fn send(&self, port: &str, bytes: &[u8]) {
        if let Some(d) = &self.devices {
            d.send(port, bytes);
        }
    }

    /// The keyboards and surfaces open for sending, with the surface each is.
    pub fn outputs(&self) -> Vec<(String, Option<djsugar_controllers::surface::Profile>)> {
        self.devices.as_ref().map(Controllers::outputs).unwrap_or_default()
    }

    /// While on, the controllers are only heard, not played: the editor is learning a control.
    pub fn set_learning(&self, on: bool) {
        if let Some(d) = &self.devices {
            d.set_learning(on);
        }
    }

    /// What the controllers sent since the last call, while learning: port and message.
    pub fn heard(&self) -> Vec<(String, Vec<u8>)> {
        self.devices.as_ref().map(Controllers::take_monitored).unwrap_or_default()
    }

    /// How many mappings the app knows.
    pub fn known(&self) -> usize {
        self.devices.as_ref().map_or(0, |d| d.mappings().len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_presses_become_asks_once() {
        let reg = ControlRegistry::new();
        let desk = Desk::controls(&reg, 2);
        reg.get("[Library]", "MoveVertical").unwrap().set(3.0);
        reg.get("[Playlist]", "SelectPrevTrack").unwrap().set(1.0);
        reg.get("[Channel2]", "LoadSelectedTrack").unwrap().set(1.0);
        assert_eq!(desk.poll(), vec![Ask::Move(2), Ask::Load(1)]);
        assert_eq!(desk.poll(), vec![]);
    }

    #[test]
    fn automix_buttons_become_asks_once() {
        let reg = ControlRegistry::new();
        let desk = Desk::controls(&reg, 2);
        reg.get("[AutoDJ]", "fade_now").unwrap().set(1.0);
        reg.get("[AutoDJ]", "skip_next").unwrap().set(1.0);
        assert_eq!(desk.poll(), vec![Ask::MixNow, Ask::MixSkip]);
        assert_eq!(desk.poll(), vec![]);
    }

    #[test]
    fn deck_track_steps_stars_clones_and_colours_become_asks() {
        let reg = ControlRegistry::new();
        let desk = Desk::controls(&reg, 2);
        let set = |k: &str, v: f64| reg.get("[Channel1]", k).unwrap().set(v);
        set("NextTrack", 1.0);
        set("stars_down", 1.0);
        set("CloneFromDeck", 2.0);
        set("track_color", f64::from(0xff0000));
        assert_eq!(desk.poll(), vec![Ask::Step(0, 1), Ask::Stars(0, -1), Ask::Clone(0, 1), Ask::Colour(0, 0xff0000)]);
        // A colour shown is no ask; cloning itself is none.
        desk.show_colour(0, 0x30d158);
        set("CloneFromDeck", 1.0);
        assert_eq!(desk.poll(), vec![]);
        assert_eq!(reg.get("[Channel1]", "track_color").unwrap().get(), f64::from(0x30d158));
    }

    /// A stock mapping against the engine's own controls: its play button starts a deck, its browse knob and load
    /// button reach the library.
    #[test]
    fn a_stock_mapping_drives_the_engine_and_the_library() {
        let reg = ControlRegistry::new();
        let _engine = djsugar_engine::engine::Engine::new(&reg, 48_000.0);
        let desk = Desk::controls(&reg, 2);
        let dir = djsugar_controllers::default_mappings_dir().unwrap();
        let mapping = djsugar_controllers::Mapping::load(&dir.join("flx4.midi.xml")).unwrap();
        let mut c = djsugar_controllers::Controller::new("DDJ-FLX4", mapping, reg.clone()).unwrap();
        assert!(c.errors().is_empty(), "{:?}", c.errors());

        let play = reg.get("[Channel2]", "play").unwrap();
        c.receive(&[0x91, 0x0B, 0x7F]);
        c.receive(&[0x91, 0x0B, 0x00]);
        assert!(play.get_bool());

        // The browse knob one step clockwise, then LOAD on deck 1.
        c.receive(&[0xB6, 0x40, 0x01]);
        c.receive(&[0x96, 0x46, 0x7F]);
        c.receive(&[0x96, 0x46, 0x00]);
        assert_eq!(desk.poll(), vec![Ask::Move(1), Ask::Load(0)]);
    }
}
