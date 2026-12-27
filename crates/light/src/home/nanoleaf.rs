//! Nanoleaf panels: REST on port 16021 to pair and to start external control, then every panel's colour streamed
//! over UDP 60222. Each panel is a zone, in the order the layout lists them.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;

use super::{Brand, io_err, wire};
use super::{Lamp, Look};

const PORT: u16 = 16021;

/// Pairs while the power button has been held 5-7 s; gives the token to keep.
pub fn pair(ip: IpAddr) -> std::io::Result<String> {
    let r = wire::http("POST", (ip, PORT).into(), "/api/v1/new", &[], &[])?;
    if r.status == 403 {
        return Err(io_err("hold the power button until the lights flash, then pair again"));
    }
    r.json()?["auth_token"].as_str().map(str::to_string).ok_or_else(|| io_err("no token in the answer"))
}

#[derive(Debug)]
pub struct Nanoleaf {
    name: String,
    to: SocketAddr,
    s: UdpSocket,
    panels: Vec<u16>,
}

impl Nanoleaf {
    pub fn new(ip: IpAddr, name: &str, token: &str) -> std::io::Result<Nanoleaf> {
        let at = SocketAddr::new(ip, PORT);
        let layout = wire::http("GET", at, &format!("/api/v1/{token}/panelLayout/layout"), &[], &[])?.json()?;
        let panels = panel_ids(&layout);
        if panels.is_empty() {
            return Err(io_err("the layout names no panels"));
        }
        let start = br#"{"write":{"command":"display","animType":"extControl","extControlVersion":"v2"}}"#;
        let r = wire::http("PUT", at, &format!("/api/v1/{token}/effects"), &[], start)?;
        if r.status >= 300 {
            return Err(io_err(format!("external control refused ({})", r.status)));
        }
        Ok(Nanoleaf { name: name.into(), to: (ip, 60222).into(), s: wire::udp()?, panels })
    }
}

/// Panel ids from a layout, the controller itself (shape 12) left out.
pub(crate) fn panel_ids(layout: &serde_json::Value) -> Vec<u16> {
    let all = layout["positionData"].as_array().map(Vec::as_slice).unwrap_or_default();
    all.iter().filter(|p| p["shapeType"] != 12).filter_map(|p| p["panelId"].as_u64().map(|n| n as u16)).collect()
}

/// A v2 frame: panel count, then id, r, g, b, w and a transition of one tenth.
pub(crate) fn frame(panels: &[u16], looks: &[Look]) -> Vec<u8> {
    let mut p = (panels.len() as u16).to_be_bytes().to_vec();
    for (i, id) in panels.iter().enumerate() {
        let c = looks.get(i).or(looks.last()).copied().unwrap_or(Look::OFF).shown();
        p.extend_from_slice(&id.to_be_bytes());
        p.extend_from_slice(&[c.r, c.g, c.b, 0, 0, 1]);
    }
    p
}

impl Lamp for Nanoleaf {
    fn name(&self) -> &str {
        &self.name
    }
    fn zones(&self) -> usize {
        self.panels.len()
    }
    fn latency(&self) -> Duration {
        Brand::Nanoleaf.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Nanoleaf.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        self.s.send_to(&frame(&self.panels, looks), self.to).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Rgb;

    #[test]
    fn a_frame_lists_each_panel() {
        let layout = serde_json::json!({"positionData": [
            {"panelId": 7, "shapeType": 2}, {"panelId": 0, "shapeType": 12}, {"panelId": 300, "shapeType": 2}]});
        let ids = panel_ids(&layout);
        assert_eq!(ids, [7, 300]);
        let f = frame(&ids, &[Look::new(Rgb::new(9, 8, 7), 1.0)]);
        assert_eq!(f, [0, 2, 0, 7, 9, 8, 7, 0, 0, 1, 1, 44, 9, 8, 7, 0, 0, 1]);
    }
}
