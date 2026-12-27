//! A home automation hub's REST API with a long-lived token: the way in to any lamp the hub knows, Matter, Zigbee
//! and Z-Wave ones included, when no direct way exists here.

use std::net::SocketAddr;
use std::time::Duration;

use super::{Brand, io_err, scaled, wire};
use super::{Lamp, Look};

/// The hub's light entities: (entity id, friendly name).
pub fn lights(at: SocketAddr, token: &str) -> std::io::Result<Vec<(String, String)>> {
    let auth = format!("Bearer {token}");
    let r = wire::http("GET", at, "/api/states", &[("Authorization", &auth)], &[])?;
    if r.status == 401 {
        return Err(io_err("the hub refused the token"));
    }
    let all = r.json()?;
    Ok(all
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            let id = s["entity_id"].as_str().filter(|id| id.starts_with("light."))?;
            Some((id.to_string(), s["attributes"]["friendly_name"].as_str().unwrap_or(id).to_string()))
        })
        .collect())
}

#[derive(Debug)]
pub struct Hub {
    name: String,
    at: SocketAddr,
    auth: String,
    entity: String,
}

impl Hub {
    pub fn new(at: SocketAddr, token: &str, entity: &str, name: &str) -> Hub {
        Hub { name: name.into(), at, auth: format!("Bearer {token}"), entity: entity.into() }
    }
}

pub(crate) fn call(entity: &str, look: Look) -> (&'static str, serde_json::Value) {
    if look.is_off() {
        return ("/api/services/light/turn_off", serde_json::json!({"entity_id": entity, "transition": 0}));
    }
    let c = look.color;
    let body = serde_json::json!({"entity_id": entity, "rgb_color": [c.r, c.g, c.b],
        "brightness": scaled(look.level, 1, 255), "transition": 0});
    ("/api/services/light/turn_on", body)
}

impl Lamp for Hub {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::HomeAssistant.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::HomeAssistant.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let (path, body) = call(&self.entity, looks.first().copied().unwrap_or(Look::OFF));
        let headers = [("Authorization", self.auth.as_str()), ("Content-Type", "application/json")];
        let r = wire::http("POST", self.at, path, &headers, body.to_string().as_bytes())?;
        if r.status >= 300 { Err(io_err(format!("the hub answered {}", r.status))) } else { Ok(()) }
    }
}
