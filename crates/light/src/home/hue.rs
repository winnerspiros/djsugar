//! Philips Hue: bridges found by SSDP, multicast DNS or the maker's lookup, paired by the link button. Single
//! lamps take REST at about ten a second; an entertainment area streams every lamp at once over DTLS.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use super::dtls::Channel;
use super::{Brand, Found, io_err, scaled, wire};
use super::{Lamp, Look};

/// Bridges answering SSDP; they announce an `hue-bridgeid` header.
pub fn discover_ssdp(wait: Duration) -> Vec<Found> {
    wire::ssdp("ssdp:all", 1900, wait)
        .into_iter()
        .filter_map(|(ip, headers)| {
            let id = wire::header(&headers, "hue-bridgeid")?.to_string();
            Some(Found { brand: Brand::Hue, ip, port: 80, name: format!("Hue bridge {id}"), id })
        })
        .collect()
}

/// Bridges the maker's lookup knows on this network's public address, for networks that drop multicast.
pub fn discover_cloud() -> std::io::Result<Vec<Found>> {
    let mut r = wire::agent().get("https://discovery.meethue.com/").call().map_err(io_err)?;
    let v: serde_json::Value = r.body_mut().read_json().map_err(io_err)?;
    Ok(v.as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|b| {
            let ip = b["internalipaddress"].as_str()?.parse().ok()?;
            let id = b["id"].as_str().unwrap_or("").to_string();
            Some(Found { brand: Brand::Hue, ip, port: 80, name: format!("Hue bridge {id}"), id })
        })
        .collect())
}

/// What pairing gives: the user name for REST and the client key for streaming.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paired {
    pub user: String,
    pub client_key: String,
}

/// Pairs within 30 s of the link button being pressed.
pub fn pair(bridge: IpAddr) -> std::io::Result<Paired> {
    let ask = br#"{"devicetype":"djsugar#lights","generateclientkey":true}"#;
    let v = wire::http("POST", (bridge, 80).into(), "/api", &[], ask)?.json()?;
    let first = &v[0];
    if first["error"]["type"] == 101 {
        return Err(io_err("press the bridge's link button, then pair again"));
    }
    let ok = &first["success"];
    match (ok["username"].as_str(), ok["clientkey"].as_str()) {
        (Some(u), Some(k)) => Ok(Paired { user: u.into(), client_key: k.into() }),
        _ => Err(io_err(format!("the bridge answered {v}"))),
    }
}

/// The bridge's lamps (id, name) and entertainment areas (id, name, lamp ids in channel order).
pub fn lamps(bridge: IpAddr, user: &str) -> std::io::Result<Lamps> {
    let at = (bridge, 80).into();
    let lights = wire::http("GET", at, &format!("/api/{user}/lights"), &[], &[])?.json()?;
    let groups = wire::http("GET", at, &format!("/api/{user}/groups"), &[], &[])?.json()?;
    let mut ls: Vec<(String, String)> = lights
        .as_object()
        .map(|m| m.iter().map(|(id, l)| (id.clone(), l["name"].as_str().unwrap_or(id).to_string())).collect())
        .unwrap_or_default();
    ls.sort();
    Ok((ls, areas(&groups)))
}

/// Lamps as (id, name) and the entertainment areas.
pub type Lamps = (Vec<(String, String)>, Vec<Area>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Area {
    pub id: String,
    pub name: String,
    pub lamps: Vec<u16>,
}

pub(crate) fn areas(groups: &serde_json::Value) -> Vec<Area> {
    let Some(m) = groups.as_object() else { return Vec::new() };
    m.iter()
        .filter(|(_, g)| g["type"] == "Entertainment")
        .map(|(id, g)| Area {
            id: id.clone(),
            name: g["name"].as_str().unwrap_or(id).to_string(),
            lamps: g["lights"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|l| l.as_str()?.parse().ok())
                .collect(),
        })
        .collect()
}

pub(crate) fn state(look: Look) -> serde_json::Value {
    if look.is_off() {
        return serde_json::json!({"on": false, "transitiontime": 0});
    }
    let (x, y) = look.color.xy();
    serde_json::json!({"on": true, "xy": [x, y], "bri": scaled(look.level, 1, 254), "transitiontime": 0})
}

/// One lamp by REST.
#[derive(Debug)]
pub struct Bulb {
    name: String,
    at: SocketAddr,
    path: String,
}

impl Bulb {
    pub fn new(bridge: IpAddr, user: &str, lamp: &str, name: &str) -> Bulb {
        Bulb { name: name.into(), at: (bridge, 80).into(), path: format!("/api/{user}/lights/{lamp}/state") }
    }
}

impl Lamp for Bulb {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Hue.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Hue.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let body = state(looks.first().copied().unwrap_or(Look::OFF)).to_string();
        wire::http("PUT", self.at, &self.path, &[], body.as_bytes()).map(drop)
    }
}

/// An entertainment area streamed: one zone per lamp, about 50 frames a second.
#[derive(Debug)]
pub struct Stream {
    name: String,
    channel: Channel,
    lamps: Vec<u16>,
    seq: u8,
    stop: (SocketAddr, String),
}

impl Stream {
    pub fn new(bridge: IpAddr, paired: &Paired, area: &Area) -> std::io::Result<Stream> {
        let at = SocketAddr::new(bridge, 80);
        let path = format!("/api/{}/groups/{}", paired.user, area.id);
        let r = wire::http("PUT", at, &path, &[], br#"{"stream":{"active":true}}"#)?.json()?;
        if r[0]["error"].is_object() {
            return Err(io_err(format!("the bridge would not stream: {}", r[0]["error"]["description"])));
        }
        let psk = wire::unhex(&paired.client_key).ok_or_else(|| io_err("the client key is not hex"))?;
        let channel = Channel::open((bridge, 2100).into(), paired.user.as_bytes(), &psk)?;
        Ok(Stream { name: area.name.clone(), channel, lamps: area.lamps.clone(), seq: 0, stop: (at, path) })
    }
}

/// A HueStream v1 frame in RGB, 16 bits a channel.
pub(crate) fn frame(seq: u8, lamps: &[u16], looks: &[Look]) -> Vec<u8> {
    let mut p = b"HueStream".to_vec();
    p.extend_from_slice(&[1, 0, seq, 0, 0, 0, 0]);
    for (i, id) in lamps.iter().enumerate() {
        let c = looks.get(i).or(looks.last()).copied().unwrap_or(Look::OFF).shown();
        p.push(0);
        p.extend_from_slice(&id.to_be_bytes());
        for v in [c.r, c.g, c.b] {
            p.extend_from_slice(&(u16::from(v) * 257).to_be_bytes());
        }
    }
    p
}

impl Lamp for Stream {
    fn name(&self) -> &str {
        &self.name
    }
    fn zones(&self) -> usize {
        self.lamps.len()
    }
    fn latency(&self) -> Duration {
        Brand::HueStream.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::HueStream.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        self.seq = self.seq.wrapping_add(1);
        self.channel.send(&frame(self.seq, &self.lamps, looks))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = wire::http("PUT", self.stop.0, &self.stop.1, &[], br#"{"stream":{"active":false}}"#);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Rgb;

    #[test]
    fn a_stream_frame_is_header_then_lamps() {
        let f = frame(9, &[3, 10], &[Look::new(Rgb::new(255, 0, 1), 1.0)]);
        assert_eq!(&f[..16], b"HueStream\x01\x00\x09\x00\x00\x00\x00");
        assert_eq!(f.len(), 16 + 2 * 9);
        assert_eq!(&f[16..25], &[0, 0, 3, 255, 255, 0, 0, 1, 1]);
    }

    #[test]
    fn only_entertainment_groups_are_areas() {
        let g = serde_json::json!({"1": {"type": "Room", "name": "Den", "lights": ["1"]},
            "5": {"type": "Entertainment", "name": "TV", "lights": ["4", "2"]}});
        assert_eq!(areas(&g), [Area { id: "5".into(), name: "TV".into(), lamps: vec![4, 2] }]);
    }

    #[test]
    fn white_is_near_the_white_point() {
        let (x, y) = Rgb::WHITE.xy();
        assert!((x - 0.3127).abs() < 0.002 && (y - 0.329).abs() < 0.002);
        assert_eq!(state(Look::new(Rgb::WHITE, 1.0))["bri"], 254);
    }
}
