//! Open Fixture Library import: its fixture JSON files, one per fixture under
//! `fixtures/<manufacturer>/<fixture>.json`, read into [`Definition`]s.

use crate::fixture::{Channel, Definition, Function, Kind, Mode, Range, hex_color, named_color};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

fn kind(categories: &[&str]) -> Kind {
    let has = |c: &str| categories.contains(&c);
    if has("Moving Head") {
        Kind::MovingHead
    } else if has("Scanner") {
        Kind::Scanner
    } else if has("Laser") {
        Kind::Laser
    } else if has("Smoke") || has("Hazer") {
        Kind::Smoke
    } else if has("Strobe") || has("Blinder") {
        Kind::Strobe
    } else if has("Pixel Bar") || has("Matrix") {
        Kind::Bar
    } else if has("Dimmer") {
        Kind::Dimmer
    } else if has("Color Changer") {
        Kind::Par
    } else if has("Effect") || has("Flower") {
        Kind::Effect
    } else {
        Kind::Other
    }
}

fn color_function(color: &str) -> Function {
    match color {
        "Red" => Function::Red,
        "Green" => Function::Green,
        "Blue" => Function::Blue,
        "White" | "Warm White" | "Cold White" => Function::White,
        "Amber" => Function::Amber,
        "UV" => Function::Uv,
        "Cyan" => Function::Cyan,
        "Magenta" => Function::Magenta,
        "Yellow" | "Lime" | "Indigo" => Function::Yellow,
        _ => Function::Other,
    }
}

fn function(cap: &Value, channel: &str) -> Function {
    let s = |k: &str| cap.get(k).and_then(Value::as_str).unwrap_or("");
    match s("type") {
        "Intensity" => Function::Dimmer,
        "ColorIntensity" => color_function(s("color")),
        "ColorPreset" | "ColorWheelIndex" => Function::ColorWheel,
        "ColorTemperature" => Function::ColorTemperature,
        "WheelSlot" | "WheelShake" | "WheelSlotRotation" | "WheelRotation" => {
            let w = cap.get("wheel").and_then(Value::as_str).unwrap_or(channel).to_ascii_lowercase();
            if w.contains("color") || w.contains("colour") {
                Function::ColorWheel
            } else if w.contains("prism") {
                Function::Prism
            } else if s("type") == "WheelSlot" || s("type") == "WheelShake" {
                Function::Gobo
            } else {
                Function::GoboRotation
            }
        }
        "Pan" | "PanContinuous" => Function::Pan,
        "Tilt" | "TiltContinuous" => Function::Tilt,
        "PanTiltSpeed" => Function::PanTiltSpeed,
        "ShutterStrobe" => match s("shutterEffect") {
            "Open" | "Closed" => Function::Shutter,
            _ => Function::Strobe,
        },
        "StrobeSpeed" | "StrobeDuration" => Function::Strobe,
        "Prism" | "PrismRotation" => Function::Prism,
        "Zoom" => Function::Zoom,
        "Focus" => Function::Focus,
        "Iris" | "IrisEffect" => Function::Iris,
        "Frost" | "FrostEffect" => Function::Frost,
        "Effect" | "BeamAngle" | "BeamPosition" | "EffectParameter" => Function::Effect,
        "EffectSpeed" | "EffectDuration" => Function::EffectSpeed,
        "Speed" | "Rotation" => Function::Speed,
        "Fog" | "FogOutput" | "FogType" => Function::Fog,
        "Maintenance" | "Generic" => Function::Control,
        "NoFunction" => Function::Other,
        _ => Function::Other,
    }
}

fn label(cap: &Value) -> String {
    let s = |k: &str| cap.get(k).and_then(Value::as_str);
    s("comment")
        .or_else(|| s("color"))
        .or_else(|| s("shutterEffect"))
        .or_else(|| s("effectName"))
        .or_else(|| s("type"))
        .unwrap_or("")
        .to_owned()
}

fn wheel_color(cap: &Value, wheels: &Value, channel: &str) -> Option<[f32; 3]> {
    if let Some(c) = cap.get("colors").and_then(Value::as_array)
        && let Some(hex) = c.first().and_then(Value::as_str)
    {
        return hex_color(hex);
    }
    let wheel = cap.get("wheel").and_then(Value::as_str).unwrap_or(channel);
    let n = cap.get("slotNumber").and_then(Value::as_f64)?;
    let slot = wheels.get(wheel)?.get("slots")?.get((n as usize).checked_sub(1)?)?;
    if let Some(hex) = slot.get("colors").and_then(|c| c.get(0)).and_then(Value::as_str) {
        return hex_color(hex);
    }
    slot.get("name").and_then(Value::as_str).and_then(named_color)
}

fn read_channel(name: &str, ch: &Value, wheels: &Value) -> Channel {
    let caps: Vec<&Value> = match ch.get("capabilities").and_then(Value::as_array) {
        Some(list) => list.iter().collect(),
        None => ch.get("capability").into_iter().collect(),
    };
    let ranges: Vec<Range> = caps
        .iter()
        .map(|cap| {
            let r = cap.get("dmxRange").and_then(Value::as_array);
            let at = |i: usize, d: u8| r.and_then(|r| r.get(i)).and_then(Value::as_u64).map_or(d, |v| v.min(255) as u8);
            Range {
                from: at(0, 0),
                to: at(1, 255),
                function: function(cap, name),
                label: label(cap),
                color: wheel_color(cap, wheels, name),
            }
        })
        .collect();
    let main = ranges
        .iter()
        .map(|r| r.function)
        .find(|f| *f != Function::Other && *f != Function::Shutter)
        .or_else(|| ranges.first().map(|r| r.function))
        .unwrap_or(Function::Other);
    let default = ch.get("defaultValue").and_then(Value::as_u64).map_or(0, |v| v.min(255) as u8);
    Channel { name: name.to_owned(), function: main, fine_of: None, default, ranges }
}

/// Pixel keys of a matrix, from `pixelKeys` or a 1D/2D `pixelCount`.
fn pixel_keys(matrix: &Value) -> Vec<String> {
    if let Some(rows) = matrix.get("pixelKeys").and_then(Value::as_array) {
        let mut keys = Vec::new();
        for plane in rows {
            for row in plane.as_array().into_iter().flatten() {
                for k in row.as_array().into_iter().flatten() {
                    if let Some(k) = k.as_str() {
                        keys.push(k.to_owned());
                    }
                }
            }
        }
        return keys;
    }
    let count: Vec<u64> = matrix
        .get("pixelCount")
        .and_then(Value::as_array)
        .map(|c| c.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    let (x, y, z) =
        (count.first().copied().unwrap_or(1), count.get(1).copied().unwrap_or(1), count.get(2).copied().unwrap_or(1));
    let dims = [x, y, z].iter().filter(|&&d| d > 1).count();
    let mut keys = Vec::new();
    for k in 1..=z {
        for j in 1..=y {
            for i in 1..=x {
                keys.push(match dims {
                    0 | 1 => (i.max(j).max(k)).to_string(),
                    2 if z == 1 => format!("({i}, {j})"),
                    2 if y == 1 => format!("({i}, {k})"),
                    2 => format!("({j}, {k})"),
                    _ => format!("({i}, {j}, {k})"),
                });
            }
        }
    }
    keys
}

/// Reads one fixture file's JSON; `manufacturer` is its folder's display name.
pub fn parse(json: &str, manufacturer: &str) -> Result<Definition, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let name = v.get("name").and_then(Value::as_str).ok_or("no name")?.to_owned();
    let categories: Vec<&str> = v
        .get("categories")
        .and_then(Value::as_array)
        .map(|c| c.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let wheels = v.get("wheels").cloned().unwrap_or(Value::Null);
    let mut defs: HashMap<String, Channel> = HashMap::new();
    let mut fine: HashMap<String, String> = HashMap::new();
    let mut templates: Vec<(String, Channel, Vec<String>)> = Vec::new();
    for (key, template) in [("availableChannels", false), ("templateChannels", true)] {
        let Some(map) = v.get(key).and_then(Value::as_object) else { continue };
        for (cname, ch) in map {
            let c = read_channel(cname, ch, &wheels);
            let aliases: Vec<String> = ch
                .get("fineChannelAliases")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default();
            if template {
                templates.push((cname.clone(), c, aliases));
            } else {
                for a in &aliases {
                    fine.insert(a.clone(), cname.clone());
                }
                defs.insert(cname.clone(), c);
            }
        }
    }
    let keys = v.get("matrix").map(pixel_keys).unwrap_or_default();
    for (tname, c, aliases) in &templates {
        for k in &keys {
            let n = tname.replace("$pixelKey", k);
            let mut ch = c.clone();
            ch.name.clone_from(&n);
            for a in aliases {
                fine.insert(a.replace("$pixelKey", k), n.clone());
            }
            defs.insert(n, ch);
        }
    }
    let mut modes = Vec::new();
    for m in v.get("modes").and_then(Value::as_array).into_iter().flatten() {
        let mname = m.get("name").and_then(Value::as_str).unwrap_or("Mode").to_owned();
        let mut names: Vec<Option<String>> = Vec::new();
        for entry in m.get("channels").and_then(Value::as_array).into_iter().flatten() {
            match entry {
                Value::String(s) => names.push(Some(s.clone())),
                Value::Object(o) if o.get("insert").and_then(Value::as_str) == Some("matrixChannels") => {
                    let per = o.get("repeatFor");
                    let pixels: Vec<String> = match per {
                        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                        _ => keys.clone(),
                    };
                    let tmpl: Vec<Option<String>> = o
                        .get("templateChannels")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(|t| t.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default();
                    let per_pixel = o.get("channelOrder").and_then(Value::as_str) != Some("perChannel");
                    if per_pixel {
                        for p in &pixels {
                            for t in &tmpl {
                                names.push(t.as_ref().map(|t| t.replace("$pixelKey", p)));
                            }
                        }
                    } else {
                        for t in &tmpl {
                            for p in &pixels {
                                names.push(t.as_ref().map(|t| t.replace("$pixelKey", p)));
                            }
                        }
                    }
                }
                _ => names.push(None),
            }
        }
        let mut channels: Vec<Channel> = Vec::with_capacity(names.len());
        for n in &names {
            let ch = match n {
                Some(n) => match (defs.get(n), fine.get(n)) {
                    (Some(c), _) => c.clone(),
                    (None, Some(coarse)) => {
                        let at = names.iter().position(|o| o.as_deref() == Some(coarse.as_str()));
                        let f = defs.get(coarse).map_or(Function::Other, |c| c.function);
                        Channel { name: n.clone(), function: f, fine_of: at, default: 0, ranges: Vec::new() }
                    }
                    (None, None) => unnamed(n),
                },
                None => unnamed(""),
            };
            channels.push(ch);
        }
        modes.push(Mode { name: mname, channels });
    }
    if modes.is_empty() {
        return Err(format!("{name} has no modes"));
    }
    let lens = v.get("physical").and_then(|p| p.get("focus"));
    let deg = |k: &str| lens.and_then(|f| f.get(k)).and_then(Value::as_f64).map(|d| d as f32);
    Ok(Definition {
        manufacturer: manufacturer.to_owned(),
        name,
        kind: kind(&categories),
        pan_degrees: deg("panMax"),
        tilt_degrees: deg("tiltMax"),
        modes,
    })
}

fn unnamed(name: &str) -> Channel {
    Channel { name: name.to_owned(), function: Function::Other, fine_of: None, default: 0, ranges: Vec::new() }
}

/// Reads a whole library checkout (its `fixtures` folder), skipping files it cannot read.
pub fn load_dir(root: &Path) -> Vec<Definition> {
    let fixtures = if root.join("fixtures").is_dir() { root.join("fixtures") } else { root.to_path_buf() };
    let names: HashMap<String, String> = std::fs::read_to_string(fixtures.join("manufacturers.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            v.as_object()
                .map(|o| o.iter().filter_map(|(k, m)| Some((k.clone(), m.get("name")?.as_str()?.to_owned()))).collect())
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(&fixtures) else { return out };
    for dir in dirs.flatten().filter(|d| d.path().is_dir()) {
        let key = dir.file_name().to_string_lossy().into_owned();
        let maker = names.get(&key).cloned().unwrap_or_else(|| key.clone());
        for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|e| e == "json")
                && let Ok(s) = std::fs::read_to_string(&p)
                && let Ok(d) = parse(&s, &maker)
            {
                out.push(d);
            }
        }
    }
    out.sort_by(|a, b| (&a.manufacturer, &a.name).cmp(&(&b.manufacturer, &b.name)));
    out
}

/// The whole library as one archive, as its host packs it.
pub const ARCHIVE: &str = "https://github.com/OpenLightingProject/open-fixture-library/archive/refs/heads/master.zip";

/// Downloads the library archive and unpacks it under `to`, as [`unpack`] does.
pub fn fetch(to: &Path) -> std::io::Result<usize> {
    let ask = crate::home::wire::agent().get(ARCHIVE).config().timeout_global(Some(Duration::from_secs(900))).build();
    let mut got = ask.call().map_err(crate::home::io_err)?;
    if got.status() != 200 {
        return Err(crate::home::io_err(format!("the library's host answered {}", got.status())));
    }
    let bytes = got.body_mut().with_config().limit(1 << 28).read_to_vec().map_err(crate::home::io_err)?;
    unpack(&bytes, to)
}

/// Writes the fixture files of a library archive under `to/fixtures`, ready for [`load_dir`]; gives how many.
pub fn unpack(archive: &[u8], to: &Path) -> std::io::Result<usize> {
    let mut written = 0;
    let mut failed = None;
    fn inside(name: &str) -> Option<&str> {
        name.split_once('/').map(|(_, rest)| rest)
    }
    let wanted = |name: &str| inside(name).is_some_and(|r| r.starts_with("fixtures/") && r.ends_with(".json"));
    crate::zip::each(archive, wanted, |name, data| {
        let Some(rest) = inside(name) else { return };
        if rest.split('/').any(|part| part == ".." || part.is_empty()) {
            return;
        }
        let path = to.join(rest);
        let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, data));
        match made {
            Ok(()) => written += 1,
            Err(e) => failed = Some(e),
        }
    })
    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "not a library archive"))?;
    match failed {
        Some(e) if written == 0 => Err(e),
        _ => Ok(written),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAR: &str = r#"{
      "name": "Spot 7",
      "categories": ["Moving Head", "Color Changer"],
      "physical": {"focus": {"panMax": 540, "tiltMax": 270}},
      "wheels": {"Color Wheel": {"slots": [{"type": "Open"}, {"type": "Color", "name": "Red"}]}},
      "availableChannels": {
        "Pan": {"fineChannelAliases": ["Pan fine"], "capability": {"type": "Pan", "angleStart": "0deg", "angleEnd": "540deg"}},
        "Dimmer": {"capability": {"type": "Intensity"}},
        "Color Wheel": {"capabilities": [
          {"dmxRange": [0, 9], "type": "WheelSlot", "slotNumber": 1},
          {"dmxRange": [10, 19], "type": "WheelSlot", "slotNumber": 2}
        ]},
        "Shutter": {"defaultValue": 255, "capabilities": [
          {"dmxRange": [0, 9], "type": "ShutterStrobe", "shutterEffect": "Closed"},
          {"dmxRange": [10, 255], "type": "ShutterStrobe", "shutterEffect": "Strobe", "speedStart": "1Hz", "speedEnd": "20Hz"}
        ]}
      },
      "modes": [{"name": "5ch", "channels": ["Pan", "Pan fine", "Dimmer", "Color Wheel", null, "Shutter"]}]
    }"#;

    #[test]
    fn an_archive_unpacks_its_fixtures_only_and_loads() {
        let to = std::env::temp_dir().join(format!("ofl-unpack-{}", std::process::id()));
        let zip = crate::zip::stored("library-master/fixtures/maker/spot-7.json", PAR.as_bytes());
        assert_eq!(unpack(&zip, &to).unwrap(), 1);
        let other = crate::zip::stored("library-master/README.md", b"x");
        assert_eq!(unpack(&other, &to).unwrap(), 0);
        let defs = load_dir(&to);
        let _ = std::fs::remove_dir_all(&to);
        assert_eq!(defs.len(), 1);
        assert_eq!((defs[0].manufacturer.as_str(), defs[0].name.as_str()), ("maker", "Spot 7"));
    }

    #[test]
    fn a_fixture_reads_into_its_modes_and_jobs() {
        let d = parse(PAR, "Maker").unwrap();
        assert_eq!(d.kind, Kind::MovingHead);
        assert_eq!(d.pan_degrees, Some(540.0));
        let m = &d.modes[0];
        assert_eq!(m.channels.len(), 6);
        assert_eq!(m.find(Function::Pan), Some(0));
        assert_eq!(m.fine(0), Some(1));
        assert_eq!(m.find(Function::Dimmer), Some(2));
        assert_eq!(m.channels[3].ranges[1].color, Some([1.0, 0.0, 0.0]));
        assert_eq!(m.channels[4].function, Function::Other);
        assert_eq!(m.find(Function::Strobe), Some(5));
        assert_eq!(m.channels[5].default, 255);
    }

    #[test]
    fn matrix_channels_repeat_for_each_pixel() {
        let bar = r#"{
          "name": "Bar", "categories": ["Pixel Bar"],
          "matrix": {"pixelCount": [3, 1, 1]},
          "availableChannels": {"Master": {"capability": {"type": "Intensity"}}},
          "templateChannels": {"Red $pixelKey": {"capability": {"type": "ColorIntensity", "color": "Red"}}},
          "modes": [{"name": "4ch", "channels": ["Master",
            {"insert": "matrixChannels", "repeatFor": "eachPixelABC", "channelOrder": "perPixel", "templateChannels": ["Red $pixelKey"]}]}]
        }"#;
        let d = parse(bar, "Maker").unwrap();
        let names: Vec<&str> = d.modes[0].channels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Master", "Red 1", "Red 2", "Red 3"]);
        assert_eq!(d.modes[0].channels[2].function, Function::Red);
    }
}
