//! Settings of a tool's knobs to start from: ready-made ones for each tool, and the user's own kept beside
//! them in a file with the projects.

use std::path::PathBuf;

use serde_json::{Map, Value};

use super::{KNOBS, Tool};
use crate::create::projects_dir;

/// A ready-made setting: its name and every knob of its tool, in order.
pub type Preset = (&'static str, &'static [i32]);

const QUANTIZE: &[Preset] = &[
    ("Tight sixteenths", &[5, 100, 0, 0, 100]),
    ("Half way there", &[5, 50, 0, 0, 100]),
    ("Swung sixteenths", &[5, 100, 0, 35, 100]),
    ("Lengths too", &[5, 100, 100, 0, 100]),
    ("Eighth triplets", &[6, 100, 0, 0, 100]),
    ("Only the near ones", &[5, 100, 0, 0, 30]),
];
const CHOP: &[Preset] = &[
    ("Sixteenths", &[5, 0, 100, 0, 0]),
    ("Gallop", &[5, 1, 90, 0, 0]),
    ("Short eighths", &[7, 0, 50, 0, 0]),
    ("Stutter dying away", &[3, 0, 80, 60, 0]),
    ("Roll rising", &[3, 0, 100, -60, 0]),
    ("Off beats", &[7, 5, 60, 0, 1]),
];
const STRUM: &[Preset] = &[
    ("Guitar, down", &[6, 1, 0, -20, 1]),
    ("Guitar, down and up", &[6, 2, 0, -15, 1]),
    ("Harp", &[16, 0, 30, 10, 1]),
    ("Tight", &[2, 0, 0, 0, 1]),
    ("Slow spread", &[32, 0, -30, 0, 0]),
];
const ARP: &[Preset] = &[
    ("Up in sixteenths", &[5, 0, 1, 90, 1, 0]),
    ("Up and down, two octaves", &[5, 2, 2, 90, 1, 0]),
    ("Chord stabs", &[5, 6, 1, 50, 1, 40]),
    ("Random thirty-seconds", &[3, 5, 2, 80, 1, 20]),
    ("Rolling triplets", &[6, 0, 2, 100, 1, 30]),
    ("Each note twice", &[5, 0, 1, 90, 2, 0]),
    ("Outside in, slow", &[7, 4, 1, 120, 1, 0]),
];
const FLAM: &[Preset] =
    &[("Flam", &[4, 0, 1, 60]), ("Drag", &[3, 0, 2, 50]), ("Ruff", &[2, 0, 3, 45]), ("Echo after", &[8, 1, 2, 50])];
const RANDOM: &[Preset] = &[
    ("A human touch", &[12, 4, 0, 0, 0, 0, 0, 1]),
    ("Loose", &[25, 10, 10, 0, 0, 0, 0, 1]),
    ("Spread wide", &[15, 0, 0, 60, 0, 0, 0, 1]),
    ("Out of tune", &[10, 0, 0, 0, 25, 0, 0, 1]),
    ("Up and down octaves", &[10, 0, 0, 0, 0, 0, 1, 1]),
];
const LEVELS: &[Preset] = &[
    ("Fade in", &[20, 100, 0, 0]),
    ("Fade out", &[100, 20, 0, 0]),
    ("Louder", &[125, 125, 0, 0]),
    ("Softer", &[75, 75, 0, 0]),
    ("Late swell", &[40, 130, 0, -60]),
];
const LFO: &[Preset] = &[
    ("Slow wave", &[0, 11, 50, 50, 0, 100]),
    ("Tremolo in eighths", &[0, 7, 60, 40, 0, 100]),
    ("Saw each beat", &[3, 9, 50, 50, 0, 100]),
    ("Wobble that settles", &[0, 9, 50, 60, 0, 0]),
    ("On and off", &[4, 7, 50, 50, 0, 100]),
];
const RIFF: &[Preset] = &[
    ("Sparse, two bars", &[2, 35, 20, 5, 1, 1, 60, 1]),
    ("Busy lead", &[2, 85, 40, 5, 2, 1, 50, 1]),
    ("Bass line", &[2, 55, 20, 3, 1, 1, 70, 1]),
    ("Chords, four bars", &[4, 30, 20, 4, 1, 3, 60, 1]),
    ("High and leaping", &[2, 60, 80, 6, 2, 1, 40, 1]),
];
const ECHO: &[Preset] = &[
    ("Eighths", &[3, 7, 35, 0, 100, 0, 0]),
    ("Triplets, side to side", &[4, 6, 30, 0, 100, 100, 0]),
    ("Climbing octaves", &[3, 7, 25, 12, 100, 0, 0]),
    ("Falling fifths", &[3, 9, 30, -7, 100, 50, 0]),
    ("Round the loop", &[6, 9, 20, 0, 50, 0, 1]),
    ("Slapback", &[1, 3, 40, 0, 100, 0, 0]),
];
const EUCLID: &[Preset] = &[
    ("Three in eight (tresillo)", &[3, 8, 0, 5, 2, 50, 0]),
    ("Five in eight (cinquillo)", &[5, 8, 0, 5, 2, 50, 0]),
    ("Five in sixteen (bossa)", &[5, 16, 0, 5, 1, 50, 30]),
    ("Seven in sixteen", &[7, 16, 0, 5, 1, 50, 30]),
    ("Off beats", &[4, 8, 1, 5, 2, 50, 0]),
    ("Four on the floor", &[4, 16, 0, 5, 1, 50, 0]),
    ("Seven in twelve (bell)", &[7, 12, 0, 6, 2, 50, 20]),
];
const STRETCH: &[Preset] = &[
    ("Twice as fast", &[50, 100, 0]),
    ("Half as fast", &[200, 100, 0]),
    ("Short notes", &[100, 50, 0]),
    ("Into triplets", &[67, 100, 0]),
];
const HARMONY: &[Preset] = &[
    ("Thirds above", &[0, 0, 1, 80]),
    ("Triads", &[0, 0, 2, 80]),
    ("Sixths below", &[3, 1, 1, 80]),
    ("Octaves", &[4, 0, 1, 90]),
    ("Fifths", &[2, 0, 1, 90]),
    ("Sevenths", &[0, 0, 3, 70]),
];

impl Tool {
    /// Its ready-made settings; none for a tool that starts from the notes themselves.
    pub fn presets(self) -> &'static [Preset] {
        match self {
            Tool::Quantize => QUANTIZE,
            Tool::Chop => CHOP,
            Tool::Strum => STRUM,
            Tool::Arp => ARP,
            Tool::Flam => FLAM,
            Tool::Random => RANDOM,
            Tool::Levels => LEVELS,
            Tool::Lfo => LFO,
            Tool::Riff => RIFF,
            Tool::Echo => ECHO,
            Tool::Euclid => EUCLID,
            Tool::Stretch => STRETCH,
            Tool::Harmony => HARMONY,
            Tool::Claw | Tool::Joins | Tool::Limit | Tool::Flip | Tool::Props | Tool::Groove => &[],
            // What these suggest is made anew from the song each time.
            Tool::Chords | Tool::Melody | Tool::Bass | Tool::Voices => &[],
        }
    }

    /// Whether settings of it can be kept: not of the tools whose knobs are the notes' own places.
    pub fn keeps(self) -> bool {
        !matches!(self, Tool::Props | Tool::Limit)
    }

    /// A ready-made setting as the knobs it sets, each held to its knob's ends.
    pub fn preset(self, which: usize) -> Option<[i32; KNOBS]> {
        let (_, values) = self.presets().get(which)?;
        let mut out = self.start();
        for ((o, v), knob) in out.iter_mut().zip(*values).zip(self.knobs()) {
            *o = (*v).clamp(knob.lo, knob.hi);
        }
        Some(out)
    }
}

fn file() -> Option<PathBuf> {
    projects_dir().map(|d| d.join("tool presets.json"))
}

const UNREAD: &str = "The kept settings cannot be read";

/// What the file holds, nothing while there is none. One that cannot be read is an error, so that keeping a
/// setting does not write over all the others.
fn read() -> Result<Map<String, Value>, String> {
    let text = match file().map(std::fs::read) {
        Some(Ok(text)) => text,
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => return Err(UNREAD.into()),
        _ => return Ok(Map::new()),
    };
    if text.iter().all(u8::is_ascii_whitespace) {
        return Ok(Map::new());
    }
    match serde_json::from_slice(&text) {
        Ok(Value::Object(all)) => Ok(all),
        _ => Err(UNREAD.into()),
    }
}

fn write(all: &Map<String, Value>) -> Result<(), String> {
    let file = file().ok_or("There is nowhere to keep settings")?;
    let dir = file.parent().ok_or("There is nowhere to keep settings")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(file, Value::Object(all.clone()).to_string()).map_err(|e| e.to_string())
}

/// The name a tool's settings are filed under: its own in the code, which the words on the screen may leave.
fn key(tool: Tool) -> String {
    format!("{tool:?}")
}

/// The user's own settings of `tool`, by name, in the order they were kept.
pub fn kept(tool: Tool) -> Vec<(String, [i32; KNOBS])> {
    let all = read().unwrap_or_default();
    let Some(mine) = all.get(&key(tool)).and_then(Value::as_array) else { return Vec::new() };
    let one = |v: &Value| {
        let name = v.get("name")?.as_str()?.to_owned();
        let mut knobs = tool.start();
        for ((o, v), knob) in knobs.iter_mut().zip(v.get("knobs")?.as_array()?).zip(tool.knobs()) {
            *o = (v.as_i64()? as i32).clamp(knob.lo, knob.hi);
        }
        Some((name, knobs))
    };
    mine.iter().filter_map(one).collect()
}

/// Keeps `knobs` as a setting of `tool`, named after it and numbered past those there are; the name it got.
pub fn keep(tool: Tool, knobs: &[i32; KNOBS]) -> Result<String, String> {
    let mut all = read()?;
    let mine = all.entry(key(tool)).or_insert_with(|| Value::Array(Vec::new()));
    let list = mine.as_array_mut().ok_or(UNREAD)?;
    let taken = |name: &str| list.iter().any(|v| v.get("name").and_then(Value::as_str) == Some(name));
    let free = (1..).map(|k| format!("My {} {k}", tool.name().to_lowercase())).find(|n| !taken(n));
    let name = free.ok_or("There is no name left")?;
    let values: Vec<Value> = knobs[..tool.knobs().len()].iter().map(|&v| v.into()).collect();
    list.push(serde_json::json!({ "name": name, "knobs": values }));
    write(&all)?;
    Ok(name)
}

/// Takes the user's setting `name` of `tool` away.
pub fn forget(tool: Tool, name: &str) -> Result<(), String> {
    let mut all = read()?;
    if let Some(list) = all.get_mut(&key(tool)).and_then(Value::as_array_mut) {
        list.retain(|v| v.get("name").and_then(Value::as_str) != Some(name));
    }
    write(&all)
}

#[cfg(test)]
mod tests {
    use super::super::Ctx;
    use super::*;
    use crate::create::{Note, PPQ, STEP};

    #[test]
    fn every_ready_made_setting_fits_its_tool_and_does_something() {
        let c = Ctx { snap: STEP, bar: PPQ * 4, len: PPQ * 4, root: 0, scale: 1, lane: 0 };
        let notes: Vec<Note> =
            [(3, 60), (3, 64), (3, 67), (200, 62), (290, 65)].map(|(at, k)| Note::new(at, 70, k, 100)).to_vec();
        for tool in Tool::ALL {
            let mut names: Vec<&str> = tool.presets().iter().map(|p| p.0).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), tool.presets().len(), "{tool:?}: two of a name");
            for (i, (name, values)) in tool.presets().iter().enumerate() {
                assert_eq!(values.len(), tool.knobs().len(), "{tool:?} {name}: a value for every knob");
                for (v, knob) in values.iter().zip(tool.knobs()) {
                    assert!((knob.lo..=knob.hi).contains(v), "{tool:?} {name}: {} at {v}", knob.name);
                }
                let k = tool.preset(i).expect("it is there");
                let out = tool.run(&notes, &[], &k, &c).0;
                assert!(out != notes, "{tool:?} {name} leaves the notes as they were");
            }
            assert_eq!(tool.preset(tool.presets().len()), None);
        }
    }

    #[test]
    fn the_ready_made_fades_and_swells_go_the_way_their_names_say() {
        let c = Ctx { snap: STEP, bar: PPQ * 4, len: PPQ * 4, root: 0, scale: 1, lane: 0 };
        let by_name = |tool: Tool, name: &str, notes: &[Note]| {
            let i = tool.presets().iter().position(|p| p.0 == name).expect("it is there");
            let mut out = tool.run(notes, &[], &tool.preset(i).expect("it is there"), &c).0;
            out.sort_by_key(|n| n.at);
            out.iter().map(|n| i32::from(n.vel)).collect::<Vec<_>>()
        };
        let long = [Note::new(0, PPQ, 60, 100)];
        let dying = by_name(Tool::Chop, "Stutter dying away", &long);
        assert!(dying.first() > dying.last(), "{dying:?}");
        let rising = by_name(Tool::Chop, "Roll rising", &long);
        assert!(rising.first() < rising.last(), "{rising:?}");
        let line: Vec<Note> = (0..5).map(|k| Note::new(k * PPQ, STEP, 60, 80)).collect();
        let swell = by_name(Tool::Levels, "Late swell", &line);
        assert!(swell[4] > swell[0] && swell[2] * 2 < swell[0] + swell[4], "most of the rise is late: {swell:?}");
    }

    #[test]
    fn settings_are_kept_numbered_read_back_and_forgotten() {
        let here = std::env::temp_dir().join(format!("dj-tool-presets-{}", std::process::id()));
        crate::store::keep_in(Some(here.clone()));
        assert!(kept(Tool::Arp).is_empty());
        let mut k = Tool::Arp.start();
        (k[1], k[2]) = (3, 4);
        assert_eq!(keep(Tool::Arp, &k).as_deref(), Ok("My arpeggio 1"));
        k[2] = 2;
        assert_eq!(keep(Tool::Arp, &k).as_deref(), Ok("My arpeggio 2"));
        assert_eq!(keep(Tool::Echo, &Tool::Echo.start()).as_deref(), Ok("My echo 1"));
        let mine = kept(Tool::Arp);
        assert_eq!(mine.len(), 2);
        assert_eq!((mine[0].0.as_str(), mine[0].1[1], mine[0].1[2], mine[1].1[2]), ("My arpeggio 1", 3, 4, 2));
        assert_eq!(forget(Tool::Arp, "My arpeggio 1"), Ok(()));
        assert_eq!(kept(Tool::Arp).iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["My arpeggio 2"]);
        assert_eq!(keep(Tool::Arp, &k).as_deref(), Ok("My arpeggio 1"), "the freed number is given again");
        assert_eq!(kept(Tool::Echo).len(), 1, "another tool's are its own");
        // A file damaged by hand keeps what can be read, each knob within its ends.
        let file = here.join("create/tool presets.json");
        std::fs::write(&file, r#"{"Arp": [{"name": "Odd", "knobs": [99, -5]}, {"knobs": [1]}, 7], "Echo": 3}"#)
            .unwrap();
        let odd = kept(Tool::Arp);
        assert_eq!((odd.len(), odd[0].1[0], odd[0].1[1], odd[0].1[2]), (1, 11, 0, 1));
        assert!(kept(Tool::Echo).is_empty());
        // One that cannot be read at all is left as it is: keeping or forgetting does not write over it.
        std::fs::write(&file, r#"{"Arp": [{"name": "Mine", "knobs": [1]},]}"#).unwrap();
        assert!(kept(Tool::Arp).is_empty());
        assert!(keep(Tool::Arp, &k).is_err() && forget(Tool::Arp, "Mine").is_err());
        assert!(std::fs::read_to_string(&file).unwrap().contains("Mine"));
        std::fs::write(&file, " \n").unwrap();
        assert_eq!(keep(Tool::Arp, &k).as_deref(), Ok("My arpeggio 1"), "an empty file has none kept yet");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(here);
    }
}
