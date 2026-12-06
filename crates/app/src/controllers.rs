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
                file => MappingChoice::File(file.to_owned()),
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

impl Desk {
    /// The library's controls, with devices watched when the mappings are found.
    pub fn start(reg: &Arc<ControlRegistry>, decks: usize) -> Self {
        // Beside the samples when the app is told where its files are, or in its own folder, where a phone's package
        // unpacks them; else where the mappings are looked for.
        let told = std::env::var_os("DJSUGAR_RES").map(|d| std::path::PathBuf::from(d).join("controllers"));
        let own = || crate::store::dir().map(|d| d.join("controllers"));
        let dir = told.filter(|d| d.is_dir()).or_else(|| own().filter(|d| d.is_dir()));
        let dir = dir.or_else(djsugar_controllers::default_mappings_dir);
        djsugar_controllers::set_log(crate::log::note);
        let devices = dir.map(|dir| Controllers::start(reg.clone(), dir, read_choices(), Default::default()));
        Self { devices, ..Self::controls(reg, decks) }
    }

    /// The library's controls alone.
    fn controls(reg: &Arc<ControlRegistry>, decks: usize) -> Self {
        let knobs = KNOBS.iter().map(|(g, k)| reg.free(g, k)).collect();
        let buttons = BUTTONS.iter().map(|(g, k, by)| (reg.free(g, k), *by)).collect();
        let loads = (1..=decks).map(|d| reg.free(&format!("[Channel{d}]"), "LoadSelectedTrack")).collect();
        let pads = (1..=16).map(|n| reg.free(&format!("[Sampler{n}]"), "LoadSelectedTrack")).collect();
        let focus = reg.free("[Library]", "focused_widget");
        focus.set(FOCUS_TRACKS);
        Self {
            devices: None,
            knobs,
            buttons,
            loads,
            focus,
            focus_next: reg.free("[Library]", "MoveFocusForward"),
            pads,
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
        asks.extend(self.loads.iter().enumerate().filter(|(_, h)| take(h) > 0).map(|(d, _)| Ask::Load(d)));
        asks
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

    /// A stock mapping against the engine's own controls: its play button starts a deck, its browse knob and load
    /// button reach the library.
    #[test]
    fn a_stock_mapping_drives_the_engine_and_the_library() {
        let reg = ControlRegistry::new();
        let _engine = djsugar_engine::engine::Engine::new(&reg, 48_000.0);
        let desk = Desk::controls(&reg, 2);
        let dir = djsugar_controllers::default_mappings_dir().unwrap();
        let mapping = djsugar_controllers::Mapping::load(&dir.join("Pioneer-DDJ-FLX4.midi.xml")).unwrap();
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
