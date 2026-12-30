//! Custom fixtures written as plain text: a header of `key: value` lines, then one line per channel.
//! A channel line names its job, `fine` marks the low byte of the job before it, and `:` starts
//! its ranges, e.g. `color wheel: 0-9 white #ffffff, 10-19 red`. The same text saves any definition.

use crate::fixture::{Channel, Definition, Function, Kind, Mode, Range, hex_color, named_color};

const FUNCTIONS: &[(&str, Function)] = &[
    ("dimmer", Function::Dimmer),
    ("intensity", Function::Dimmer),
    ("red", Function::Red),
    ("green", Function::Green),
    ("blue", Function::Blue),
    ("white", Function::White),
    ("amber", Function::Amber),
    ("uv", Function::Uv),
    ("cyan", Function::Cyan),
    ("magenta", Function::Magenta),
    ("yellow", Function::Yellow),
    ("color temperature", Function::ColorTemperature),
    ("cto", Function::ColorTemperature),
    ("color wheel", Function::ColorWheel),
    ("colour wheel", Function::ColorWheel),
    ("pan", Function::Pan),
    ("tilt", Function::Tilt),
    ("pan tilt speed", Function::PanTiltSpeed),
    ("strobe", Function::Strobe),
    ("shutter", Function::Shutter),
    ("gobo", Function::Gobo),
    ("gobo rotation", Function::GoboRotation),
    ("prism", Function::Prism),
    ("zoom", Function::Zoom),
    ("focus", Function::Focus),
    ("iris", Function::Iris),
    ("frost", Function::Frost),
    ("effect", Function::Effect),
    ("effect speed", Function::EffectSpeed),
    ("speed", Function::Speed),
    ("fog", Function::Fog),
    ("haze", Function::Fog),
    ("fan", Function::Fan),
    ("control", Function::Control),
    ("macro", Function::Control),
    ("other", Function::Other),
];

const KINDS: &[(&str, Kind)] = &[
    ("par", Kind::Par),
    ("moving head", Kind::MovingHead),
    ("scanner", Kind::Scanner),
    ("strobe", Kind::Strobe),
    ("bar", Kind::Bar),
    ("laser", Kind::Laser),
    ("smoke", Kind::Smoke),
    ("dimmer", Kind::Dimmer),
    ("effect", Kind::Effect),
    ("other", Kind::Other),
];

fn squash(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c == '_' || c == '-' || c == '/')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// The job a channel name means; unknown names are kept as `Other`.
pub fn function(name: &str) -> Function {
    let n = squash(name);
    FUNCTIONS.iter().find(|(k, _)| *k == n).map_or(Function::Other, |&(_, f)| f)
}

fn function_name(f: Function) -> &'static str {
    FUNCTIONS.iter().find(|(_, g)| *g == f).map_or("other", |(k, _)| k)
}

fn kind_name(k: Kind) -> &'static str {
    KINDS.iter().find(|(_, g)| *g == k).map_or("other", |(n, _)| n)
}

fn read_range(s: &str, function: Function) -> Result<Range, String> {
    let s = s.trim();
    let (span, rest) = s.split_once(char::is_whitespace).unwrap_or((s, ""));
    let (a, b) = span.split_once('-').unwrap_or((span, span));
    let num = |x: &str| x.trim().parse::<u8>().map_err(|_| format!("bad range \"{s}\""));
    let (from, to) = (num(a)?, num(b)?);
    if from > to {
        return Err(format!("range \"{s}\" runs backwards"));
    }
    let mut label = rest.trim().to_string();
    let mut color = None;
    if let Some(at) = label.rfind('#') {
        color = hex_color(&label[at..]);
        if color.is_some() {
            label = label[..at].trim().to_string();
        }
    }
    let color = color.or_else(|| named_color(&label));
    Ok(Range { from, to, function, label, color })
}

fn read_channel(line: &str, channels: &[Channel]) -> Result<Channel, String> {
    let (head, ranges) = line.split_once(':').unwrap_or((line, ""));
    let mut name = head.trim().to_string();
    let mut default = 0;
    if let Some((n, d)) = name.split_once('=') {
        default = d.trim().parse().map_err(|_| format!("bad default in \"{line}\""))?;
        name = n.trim().to_string();
    }
    let squashed = squash(&name);
    let (base, fine) = match squashed.strip_suffix(" fine") {
        Some(b) => (b.to_string(), true),
        None => (squashed, false),
    };
    let f = function(&base);
    let fine_of = if fine {
        let at = channels.iter().rposition(|c| c.function == f && c.fine_of.is_none());
        Some(at.ok_or_else(|| format!("\"{name}\" has no coarse channel before it"))?)
    } else {
        None
    };
    let ranges =
        ranges.split(',').filter(|r| !r.trim().is_empty()).map(|r| read_range(r, f)).collect::<Result<_, _>>()?;
    Ok(Channel { name, function: f, fine_of, default, ranges })
}

/// Reads a fixture written in the builder's text.
pub fn parse(text: &str) -> Result<Definition, String> {
    let mut d = Definition {
        manufacturer: String::new(),
        name: String::new(),
        kind: Kind::Other,
        pan_degrees: None,
        tilt_degrees: None,
        modes: Vec::new(),
    };
    for raw in text.lines() {
        let line = raw.split_once("//").map_or(raw, |(a, _)| a).trim();
        if line.is_empty() {
            continue;
        }
        let header = line.split_once(':').filter(|(k, _)| {
            matches!(
                k.trim().to_ascii_lowercase().as_str(),
                "manufacturer" | "name" | "kind" | "pan degrees" | "tilt degrees" | "mode"
            )
        });
        if let Some((k, v)) = header {
            let v = v.trim();
            let degrees = || v.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<f32>().ok();
            match k.trim().to_ascii_lowercase().as_str() {
                "manufacturer" => d.manufacturer = v.to_string(),
                "name" => d.name = v.to_string(),
                "kind" => d.kind = KINDS.iter().find(|(n, _)| *n == squash(v)).map_or(Kind::Other, |&(_, k)| k),
                "pan degrees" => d.pan_degrees = degrees(),
                "tilt degrees" => d.tilt_degrees = degrees(),
                _ => d.modes.push(Mode { name: v.to_string(), channels: Vec::new() }),
            }
            continue;
        }
        if d.modes.is_empty() {
            d.modes.push(Mode { name: "Default".into(), channels: Vec::new() });
        }
        let mode = d.modes.last_mut().expect("a mode was just made");
        let c = read_channel(line, &mode.channels)?;
        mode.channels.push(c);
    }
    if d.name.is_empty() {
        return Err("the fixture needs a name".into());
    }
    if d.modes.iter().all(|m| m.channels.is_empty()) {
        return Err("the fixture needs at least one channel".into());
    }
    if let Some(m) = d.modes.iter().find(|m| m.channels.len() > crate::SLOTS) {
        return Err(format!("mode \"{}\" has more channels than a universe", m.name));
    }
    Ok(d)
}

/// Writes any definition in the builder's text, so a library fixture can be copied and edited.
pub fn write(d: &Definition) -> String {
    let mut s = format!("manufacturer: {}\nname: {}\nkind: {}\n", d.manufacturer, d.name, kind_name(d.kind));
    if let Some(p) = d.pan_degrees {
        s += &format!("pan degrees: {p}\n");
    }
    if let Some(t) = d.tilt_degrees {
        s += &format!("tilt degrees: {t}\n");
    }
    for m in &d.modes {
        s += &format!("mode: {}\n", m.name);
        for c in &m.channels {
            let own = c.name.trim();
            let plain = squash(own);
            let base = plain.strip_suffix(" fine").unwrap_or(&plain);
            let keeps = !own.contains([':', '=', ','])
                && function(base) == c.function
                && (plain != base) == c.fine_of.is_some();
            if keeps {
                s += own;
            } else {
                s += function_name(c.function);
                if c.fine_of.is_some() {
                    s += " fine";
                }
            }
            if c.default != 0 {
                s += &format!(" = {}", c.default);
            }
            let ranges: Vec<String> = c
                .ranges
                .iter()
                .map(|r| {
                    let mut t = format!("{}-{}", r.from, r.to);
                    if !r.label.is_empty() {
                        t += &format!(" {}", r.label.replace([',', ':'], " "));
                    }
                    if let Some(c) = r.color.filter(|_| named_color(&r.label).is_none()) {
                        let b = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
                        t += &format!(" #{:02x}{:02x}{:02x}", b[0], b[1], b[2]);
                    }
                    t
                })
                .collect();
            if !ranges.is_empty() {
                s += &format!(": {}", ranges.join(", "));
            }
            s += "\n";
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOT: &str = "manufacturer: Acme\nname: Spot 60\nkind: moving head\npan degrees: 540\ntilt degrees: 270\nmode: 10ch\n\
        pan\npan fine\ntilt\ntilt fine\npan/tilt speed\ndimmer\nshutter = 8: 0-7 closed, 8-15 open, 16-255 strobe\n\
        color wheel: 0-9 white, 10-19 deep red #c00000\ngobo\ncontrol: 0-99 nothing, 200-210 reset\n";

    #[test]
    fn a_written_spot_reads_into_channels_with_fine_pairs() {
        let d = parse(SPOT).unwrap();
        assert_eq!((d.kind, d.pan_degrees, d.modes.len()), (Kind::MovingHead, Some(540.0), 1));
        let m = &d.modes[0];
        assert_eq!(m.channels.len(), 10);
        assert_eq!(m.fine(m.find(Function::Pan).unwrap()), Some(1));
        assert_eq!(m.channels[4].function, Function::PanTiltSpeed);
        assert_eq!(m.channels[6].default, 8);
        assert_eq!(m.channels[7].ranges[1].color, Some([192.0 / 255.0, 0.0, 0.0]));
        assert_eq!(m.channels[9].ranges[1].label, "reset");
    }

    #[test]
    fn a_fixture_saved_as_text_reads_back_the_same() {
        let d = parse(SPOT).unwrap();
        assert_eq!(parse(&write(&d)).unwrap(), d);
    }

    #[test]
    fn mistakes_are_explained() {
        assert!(parse("name: x\npan fine\n").unwrap_err().contains("no coarse"));
        assert!(parse("name: x\ndimmer: 9-2\n").unwrap_err().contains("backwards"));
        assert!(parse("dimmer\n").unwrap_err().contains("name"));
    }

    #[test]
    fn several_modes_are_kept_apart() {
        let d = parse("name: Par\nmode: 3ch\nred\ngreen\nblue\nmode: 4ch\ndimmer\nred\ngreen\nblue\n").unwrap();
        assert_eq!(d.modes.iter().map(|m| m.channels.len()).collect::<Vec<_>>(), [3, 4]);
    }
}
