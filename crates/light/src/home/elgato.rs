//! Elgato key lights and light strips: REST on port 9123. Key lights are white only, so a look sets brightness
//! and a warmth from the colour; strips take hue and saturation too.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use super::{Brand, scaled, wire};
use super::{Lamp, Look};

#[derive(Debug)]
pub struct Elgato {
    name: String,
    at: SocketAddr,
    strip: bool,
}

impl Elgato {
    pub fn new(ip: IpAddr, port: u16, name: &str, strip: bool) -> Elgato {
        Elgato { name: name.into(), at: (ip, port).into(), strip }
    }
}

pub(crate) fn body(look: Look, strip: bool) -> serde_json::Value {
    let on = u8::from(!look.is_off());
    let bright = scaled(look.level, 3, 100);
    let (h, s, _) = look.color.hsv();
    let light = if strip {
        serde_json::json!({"on": on, "brightness": bright, "hue": h, "saturation": s * 100.0})
    } else {
        // Warmer for red-leaning looks: 143 (7000 K) to 344 (2900 K) on the lamp's scale.
        let c = look.color;
        let warm = f32::from(c.r) / (f32::from(c.r) + f32::from(c.b) + 1.0);
        serde_json::json!({"on": on, "brightness": bright, "temperature": scaled(warm, 143, 344)})
    };
    serde_json::json!({"numberOfLights": 1, "lights": [light]})
}

impl Lamp for Elgato {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Elgato.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Elgato.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        let b = body(look, self.strip).to_string();
        wire::http("PUT", self.at, "/elgato/lights", &[("Content-Type", "application/json")], b.as_bytes()).map(drop)
    }
}
