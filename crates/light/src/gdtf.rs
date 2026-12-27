//! GDTF import: a `.gdtf` package is a zip holding `description.xml`, whose DMX modes
//! list channels by byte offset with an attribute naming each one's job.

use crate::fixture::{Channel, Definition, Function, Kind, Mode, Range, named_color};

fn function(attribute: &str) -> Function {
    let a = attribute;
    match a {
        "Dimmer" => Function::Dimmer,
        "Pan" => Function::Pan,
        "Tilt" => Function::Tilt,
        "ColorAdd_R" | "ColorRGB_Red" => Function::Red,
        "ColorAdd_G" | "ColorRGB_Green" => Function::Green,
        "ColorAdd_B" | "ColorRGB_Blue" => Function::Blue,
        "ColorAdd_W" | "ColorAdd_WW" | "ColorAdd_CW" => Function::White,
        "ColorAdd_A" => Function::Amber,
        "ColorAdd_UV" => Function::Uv,
        "ColorSub_C" => Function::Cyan,
        "ColorSub_M" => Function::Magenta,
        "ColorSub_Y" => Function::Yellow,
        "CTO" | "CTC" | "CTB" => Function::ColorTemperature,
        "Shutter1" | "Shutter2" => Function::Shutter,
        "Zoom" => Function::Zoom,
        "Iris" => Function::Iris,
        "PanTiltSpeed" | "PositionMSpeed" | "PositionMTime" => Function::PanTiltSpeed,
        "Fog" | "Haze" | "FogOutput" => Function::Fog,
        "Fan" | "FanMode" => Function::Fan,
        _ if a.starts_with("Color") && a.chars().nth(5).is_some_and(|c| c.is_ascii_digit()) => Function::ColorWheel,
        _ if a.starts_with("Shutter") && (a.contains("Strobe") || a.ends_with("Pulse")) => Function::Strobe,
        _ if a.starts_with("StrobeFrequency") || a.starts_with("StrobeRate") => Function::Strobe,
        _ if a.starts_with("Gobo") && (a.contains("Pos") || a.contains("Spin")) => Function::GoboRotation,
        _ if a.starts_with("Gobo") => Function::Gobo,
        _ if a.starts_with("Prism") => Function::Prism,
        _ if a.starts_with("Focus") => Function::Focus,
        _ if a.starts_with("Frost") => Function::Frost,
        _ if a.starts_with("Effects") && a.contains("Rate") => Function::EffectSpeed,
        _ if a.starts_with("Effects") || a.starts_with("Animation") => Function::Effect,
        _ if a.contains("Reset") || a.contains("Control") || a.contains("Lamp") => Function::Control,
        _ => Function::Other,
    }
}

/// A GDTF DMX value "value/bytes" scaled down to one byte.
fn dmx_value(s: &str) -> u8 {
    let mut it = s.split('/');
    let v: u64 = it.next().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let bytes: u32 = it.next().and_then(|b| b.trim().parse().ok()).unwrap_or(1);
    (v >> (8 * bytes.saturating_sub(1).min(3))).min(255) as u8
}

/// Reads `description.xml` text.
pub fn parse_description(xml: &str) -> Result<Definition, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let ft = doc.descendants().find(|n| n.has_tag_name("FixtureType")).ok_or("no FixtureType")?;
    let name = ft.attribute("LongName").filter(|s| !s.is_empty()).or(ft.attribute("Name")).unwrap_or("Fixture");
    let mut modes = Vec::new();
    for m in ft.descendants().filter(|n| n.has_tag_name("DMXMode")) {
        let mut slots: Vec<(usize, Channel)> = Vec::new();
        for ch in m.descendants().filter(|n| n.has_tag_name("DMXChannel")) {
            let offsets: Vec<usize> =
                ch.attribute("Offset").unwrap_or("").split(',').filter_map(|o| o.trim().parse().ok()).collect();
            let Some(&first) = offsets.first() else { continue };
            let logical = ch.children().find(|n| n.has_tag_name("LogicalChannel"));
            let attribute = logical.and_then(|l| l.attribute("Attribute")).unwrap_or("");
            let geometry = ch.attribute("Geometry").unwrap_or("");
            let fun = function(attribute);
            let mut ranges = Vec::new();
            for cf in ch.descendants().filter(|n| n.has_tag_name("ChannelFunction")) {
                let f = cf.attribute("Attribute").map_or(fun, function);
                let sets: Vec<_> = cf.children().filter(|n| n.has_tag_name("ChannelSet")).collect();
                if sets.is_empty() {
                    ranges.push(Range {
                        from: dmx_value(cf.attribute("DMXFrom").unwrap_or("0/1")),
                        to: 255,
                        function: f,
                        label: cf.attribute("Name").unwrap_or("").to_owned(),
                        color: None,
                    });
                }
                for s in sets {
                    let label = s.attribute("Name").unwrap_or("").to_owned();
                    ranges.push(Range {
                        from: dmx_value(s.attribute("DMXFrom").unwrap_or("0/1")),
                        to: 255,
                        function: f,
                        color: named_color(&label),
                        label,
                    });
                }
            }
            ranges.sort_by_key(|r| r.from);
            let starts: Vec<u8> = ranges.iter().skip(1).map(|r| r.from).collect();
            for (r, next) in ranges.iter_mut().zip(starts) {
                r.to = next.saturating_sub(1).max(r.from);
            }
            let default = ch
                .attribute("Default")
                .or_else(|| {
                    logical.and_then(|l| l.children().find(|n| n.has_tag_name("ChannelFunction"))?.attribute("Default"))
                })
                .map_or(0, dmx_value);
            let label = if geometry.is_empty() { attribute.to_owned() } else { format!("{geometry} {attribute}") };
            for (i, &o) in offsets.iter().enumerate() {
                slots.push((
                    o,
                    Channel {
                        name: if i == 0 { label.clone() } else { format!("{label} fine") },
                        function: fun,
                        fine_of: (i > 0).then_some(first),
                        default: if i == 0 { default } else { 0 },
                        ranges: if i == 0 { ranges.clone() } else { Vec::new() },
                    },
                ));
            }
        }
        let len = slots.iter().map(|(o, _)| *o).max().unwrap_or(0);
        let mut channels: Vec<Channel> = (1..=len)
            .map(|i| Channel {
                name: format!("Channel {i}"),
                function: Function::Other,
                fine_of: None,
                default: 0,
                ranges: Vec::new(),
            })
            .collect();
        for (o, mut c) in slots {
            c.fine_of = c.fine_of.map(|f| f - 1);
            channels[o - 1] = c;
        }
        modes.push(Mode { name: m.attribute("Name").unwrap_or("Mode").to_owned(), channels });
    }
    if modes.is_empty() {
        return Err(format!("{name} has no DMX modes"));
    }
    let moving = modes.iter().any(|m| m.find(Function::Pan).is_some() && m.find(Function::Tilt).is_some());
    let colored = modes.iter().any(|m| m.find(Function::Red).is_some() || m.find(Function::ColorWheel).is_some());
    let kind = match (moving, colored) {
        (true, _) => Kind::MovingHead,
        (false, true) => Kind::Par,
        _ if modes.iter().any(|m| m.find(Function::Fog).is_some()) => Kind::Smoke,
        _ if modes.iter().any(|m| m.find(Function::Strobe).is_some()) => Kind::Strobe,
        _ => Kind::Dimmer,
    };
    Ok(Definition {
        manufacturer: ft.attribute("Manufacturer").unwrap_or("").to_owned(),
        name: name.to_owned(),
        kind,
        pan_degrees: None,
        tilt_degrees: None,
        modes,
    })
}

/// Reads a `.gdtf` package's bytes.
pub fn parse(package: &[u8]) -> Result<Definition, String> {
    let xml = crate::zip::entry(package, "description.xml").ok_or("no description.xml in the package")?;
    parse_description(&String::from_utf8_lossy(&xml))
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?>
<GDTF DataVersion="1.2"><FixtureType Name="Beam 5" Manufacturer="Maker">
<DMXModes><DMXMode Name="Standard" Geometry="Base"><DMXChannels>
  <DMXChannel Offset="1,2" Geometry="Yoke" Default="32768/2"><LogicalChannel Attribute="Pan"><ChannelFunction Attribute="Pan" DMXFrom="0/1"/></LogicalChannel></DMXChannel>
  <DMXChannel Offset="3" Geometry="Head"><LogicalChannel Attribute="Tilt"/></DMXChannel>
  <DMXChannel Offset="5" Geometry="Beam"><LogicalChannel Attribute="Color1"><ChannelFunction Attribute="Color1">
    <ChannelSet Name="Open" DMXFrom="0/1"/><ChannelSet Name="Red" DMXFrom="10/1"/></ChannelFunction></LogicalChannel></DMXChannel>
  <DMXChannel Offset="6" Geometry="Beam"><LogicalChannel Attribute="Shutter1Strobe"/></DMXChannel>
  <DMXChannel Offset="" Geometry="Beam"><LogicalChannel Attribute="Dimmer"/></DMXChannel>
</DMXChannels></DMXMode></DMXModes></FixtureType></GDTF>"#;

    #[test]
    fn a_description_reads_into_channels_by_offset() {
        let d = parse_description(XML).unwrap();
        assert_eq!(d.kind, Kind::MovingHead);
        let m = &d.modes[0];
        assert_eq!(m.channels.len(), 6);
        assert_eq!(m.find(Function::Pan), Some(0));
        assert_eq!(m.fine(0), Some(1));
        assert_eq!(m.channels[0].default, 128);
        assert_eq!(m.find(Function::Tilt), Some(2));
        assert_eq!(m.channels[3].function, Function::Other);
        assert_eq!(m.channels[4].function, Function::ColorWheel);
        assert_eq!(m.channels[4].ranges[0].to, 9);
        assert_eq!(m.channels[4].ranges[1].color, Some([1.0, 0.0, 0.0]));
        assert_eq!(m.find(Function::Strobe), Some(5));
    }

    #[test]
    fn a_package_opens() {
        let z = crate::zip::stored("description.xml", XML.as_bytes());
        assert_eq!(parse(&z).unwrap().name, "Beam 5");
    }
}
