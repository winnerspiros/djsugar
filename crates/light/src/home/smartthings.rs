//! Samsung SmartThings lamps through the cloud API with a personal access token. Slow and limited, so it is paced
//! hard; sends run on their own thread so a show never waits on the cloud.

use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::Duration;

use super::{Brand, io_err, scaled, wire};
use super::{Lamp, Look};

const API: &str = "https://api.smartthings.com/v1";

/// Colour-capable devices on the account: (device id, label).
pub fn lights(token: &str) -> std::io::Result<Vec<(String, String)>> {
    let mut r = wire::agent()
        .get(format!("{API}/devices?capability=colorControl"))
        .header("Authorization", &format!("Bearer {token}"))
        .call()
        .map_err(io_err)?;
    if r.status() == 401 {
        return Err(io_err("SmartThings refused the token"));
    }
    let v: serde_json::Value = r.body_mut().read_json().map_err(io_err)?;
    Ok(v["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|d| Some((d["deviceId"].as_str()?.to_string(), d["label"].as_str().unwrap_or("Lamp").to_string())))
        .collect())
}

pub(crate) fn commands(look: Look) -> serde_json::Value {
    let cmd = |cap: &str, command: &str, args: serde_json::Value| serde_json::json!({"component": "main", "capability": cap, "command": command, "arguments": args});
    if look.is_off() {
        return serde_json::json!({"commands": [cmd("switch", "off", serde_json::json!([]))]});
    }
    let (h, s, _) = look.color.hsv();
    serde_json::json!({"commands": [
        cmd("switch", "on", serde_json::json!([])),
        cmd("colorControl", "setColor", serde_json::json!([{"hue": h / 3.6, "saturation": s * 100.0}])),
        cmd("switchLevel", "setLevel", serde_json::json!([scaled(look.level, 1, 100)])),
    ]})
}

#[derive(Debug)]
pub struct SmartThings {
    name: String,
    tx: SyncSender<Look>,
}

impl SmartThings {
    pub fn new(token: &str, device: &str, name: &str) -> SmartThings {
        let (tx, rx) = sync_channel(1);
        let (auth, url) = (format!("Bearer {token}"), format!("{API}/devices/{device}/commands"));
        std::thread::spawn(move || sender(&rx, &auth, &url));
        SmartThings { name: name.into(), tx }
    }
}

fn sender(rx: &Receiver<Look>, auth: &str, url: &str) {
    while let Ok(mut look) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            look = newer;
        }
        let _ = wire::agent().post(url).header("Authorization", auth).send_json(commands(look));
    }
}

impl Lamp for SmartThings {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::SmartThings.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::SmartThings.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        match self.tx.try_send(looks.first().copied().unwrap_or(Look::OFF)) {
            Ok(()) | Err(TrySendError::Full(_)) => Ok(()),
            Err(TrySendError::Disconnected(_)) => Err(io_err("the SmartThings sender stopped")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Rgb;

    #[test]
    fn colour_goes_as_percent_hue() {
        let c = commands(Look::new(Rgb::new(0, 0, 255), 1.0));
        assert_eq!(c["commands"][1]["arguments"][0]["hue"].as_f64().unwrap().round(), 67.0);
        assert_eq!(commands(Look::OFF)["commands"].as_array().unwrap().len(), 1);
    }
}
