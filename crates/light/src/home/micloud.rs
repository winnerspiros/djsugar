//! Device tokens from the owner's Mi Home account: sign in once, list the devices of a region and keep each
//! lamp's token, so a Mi bulb can be driven over miIO on the local network. The password is never stored.

use std::time::{SystemTime, UNIX_EPOCH};

use super::{dtls, io_err, wire};

/// Where the account keeps its devices; the Mi Home app shows it as the server under its settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    China,
    Europe,
    Usa,
    Russia,
    Singapore,
    India,
}

impl Region {
    pub const ALL: [Region; 6] =
        [Region::Europe, Region::China, Region::Usa, Region::Russia, Region::Singapore, Region::India];

    pub fn code(self) -> &'static str {
        match self {
            Region::China => "cn",
            Region::Europe => "de",
            Region::Usa => "us",
            Region::Russia => "ru",
            Region::Singapore => "sg",
            Region::India => "i2",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Region::China => "Mainland China",
            Region::Europe => "Europe",
            Region::Usa => "United States",
            Region::Russia => "Russia",
            Region::Singapore => "Singapore",
            Region::India => "India",
        }
    }

    fn api(self) -> String {
        match self {
            Region::China => "https://api.io.mi.com/app".into(),
            r => format!("https://{}.api.io.mi.com/app", r.code()),
        }
    }
}

/// A device of the account with what is needed to reach it at home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudDevice {
    pub name: String,
    pub model: String,
    pub did: String,
    pub ip: String,
    pub token: String,
}

impl CloudDevice {
    /// Bulbs and strips, which are what a light show can use.
    pub fn is_light(&self) -> bool {
        self.model.contains(".light.") || self.model.contains("yeelink") || self.model.contains(".bulb")
    }
}

/// How a sign-in ended.
#[derive(Debug)]
pub enum SignedIn {
    Devices(Vec<CloudDevice>),
    /// The account asks for a code sent by mail or text; the page at this address takes it, then sign in again.
    Verify(String),
}

const UA: &str = "Android-7.1.1-1.0.0-ONEPLUS A3010-136-ABCDEF0123456789 APP/xiaomi.smarthome APPV/62830";
const LIST_PATH: &str = "/home/device_list";
const LIST_ASK: &str =
    r#"{"getVirtualModel":true,"getHuamiDevices":1,"get_split_device":false,"support_smart_home":true}"#;

/// Signs in with the account and returns the devices of `region` with their tokens.
pub fn devices(user: &str, password: &str, region: Region) -> std::io::Result<SignedIn> {
    let a = wire::agent_stepwise();
    let jar = format!("sdkVersion=accountsdk-18.8.15; deviceId={}", device_id(user));
    let mut r = a
        .get("https://account.xiaomi.com/pass/serviceLogin?sid=xiaomiio&_json=true")
        .header("User-Agent", UA)
        .header("Cookie", &jar)
        .call()
        .map_err(io_err)?;
    let first = unwrapped(&r.body_mut().read_to_string().map_err(io_err)?)?;
    let sign = first["_sign"].as_str().unwrap_or_default().to_string();
    let hash = wire::hex(&wire::md5(&[password.as_bytes()])).to_uppercase();
    let mut r = a
        .post("https://account.xiaomi.com/pass/serviceLoginAuth2")
        .header("User-Agent", UA)
        .header("Cookie", &jar)
        .send_form([
            ("sid", "xiaomiio"),
            ("hash", hash.as_str()),
            ("callback", "https://sts.api.io.mi.com/sts"),
            ("qs", "%3Fsid%3Dxiaomiio%26_json%3Dtrue"),
            ("user", user),
            ("_sign", sign.as_str()),
            ("_json", "true"),
        ])
        .map_err(io_err)?;
    let auth = unwrapped(&r.body_mut().read_to_string().map_err(io_err)?)?;
    let ssecurity = auth["ssecurity"].as_str().unwrap_or_default();
    let location = auth["location"].as_str().unwrap_or_default();
    if ssecurity.is_empty() || location.is_empty() {
        if let Some(url) = auth["notificationUrl"].as_str().filter(|u| !u.is_empty()) {
            return Ok(SignedIn::Verify(url.to_string()));
        }
        return Err(io_err("the account or password was not accepted"));
    }
    let user_id = auth["userId"].to_string().trim_matches('"').to_string();
    let r = a.get(location).header("User-Agent", UA).call().map_err(io_err)?;
    let service = r
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|c| c.strip_prefix("serviceToken=").map(|t| t.split(';').next().unwrap_or_default().to_string()))
        .ok_or_else(|| io_err("the account gave no service token"))?;
    let nonce = nonce();
    let (_, signature) = signed(LIST_PATH, ssecurity, &nonce, LIST_ASK)?;
    let cookies = format!(
        "userId={user_id}; yetAnotherServiceToken={service}; serviceToken={service}; locale=en_GB; \
         timezone=GMT%2B01%3A00; is_daylight=1; dst_offset=3600000; channel=MI_APP_STORE"
    );
    let mut r = a
        .post(format!("{}{LIST_PATH}", region.api()))
        .header("User-Agent", UA)
        .header("x-xiaomi-protocal-flag-cli", "PROTOCAL-HTTP2")
        .header("Cookie", &cookies)
        .send_form([("signature", signature.as_str()), ("_nonce", nonce.as_str()), ("data", LIST_ASK)])
        .map_err(io_err)?;
    let list: serde_json::Value =
        serde_json::from_str(&r.body_mut().read_to_string().map_err(io_err)?).map_err(io_err)?;
    Ok(SignedIn::Devices(listed(&list)))
}

/// The account's answers start with a guard before the JSON.
fn unwrapped(body: &str) -> std::io::Result<serde_json::Value> {
    serde_json::from_str(body.trim_start_matches("&&&START&&&")).map_err(io_err)
}

fn listed(v: &serde_json::Value) -> Vec<CloudDevice> {
    let text = |d: &serde_json::Value, k: &str| d[k].as_str().unwrap_or_default().to_string();
    v["result"]["list"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| CloudDevice {
            name: text(d, "name"),
            model: text(d, "model"),
            did: text(d, "did"),
            ip: text(d, "localip"),
            token: text(d, "token"),
        })
        .filter(|d| d.token.len() == 32)
        .collect()
}

/// A stable made-up phone id per account, which the sign-in asks for.
fn device_id(user: &str) -> String {
    wire::hex(&wire::md5(&[b"djsugar", user.as_bytes()]))[..16].to_string()
}

/// Eight bytes that never repeat for us, then the minute; the cloud refuses a nonce outside its clock window.
fn nonce() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut n = wire::md5(&[&now.as_nanos().to_be_bytes()])[..8].to_vec();
    n.extend_from_slice(&((now.as_secs() / 60) as u32).to_be_bytes());
    b64(&n)
}

/// The signed nonce and request signature over `path` and the `data` field.
fn signed(path: &str, ssecurity: &str, nonce: &str, data: &str) -> std::io::Result<(String, String)> {
    let bad = || io_err("the account sent a broken key");
    let key = wire::sha256(&[&unb64(ssecurity).ok_or_else(bad)?, &unb64(nonce).ok_or_else(bad)?]);
    let sn = b64(&key);
    let msg = format!("{path}&{sn}&{nonce}&data={data}");
    Ok((sn, b64(&dtls::hmac(&key, &[msg.as_bytes()]))))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for ch in s.bytes().filter(|&c| c != b'=') {
        acc = (acc << 6) | B64.iter().position(|&x| x == ch)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(unb64("TWE=").unwrap(), b"Ma");
    }

    #[test]
    fn the_list_ask_is_signed_as_the_cloud_expects() {
        // Worked out apart from this code with a reference HMAC-SHA256.
        let (sn, sig) = signed(LIST_PATH, "AAECAwQFBgcICQoLDA0ODw==", "ZGVmZ2hpamtsbW5v", LIST_ASK).unwrap();
        assert_eq!(sn, "+JfC+ScjV+jXa9PgCRtBpAfTWAAwPFTV0LabBt47GcA=");
        assert_eq!(sig, "qJCZ1fqKa926GjWFTEswKjIad+lcDiRTpQ/CPXn4fTc=");
    }

    #[test]
    fn a_saved_device_list_gives_the_bulb_and_its_token() {
        let saved = r#"{"code":0,"result":{"list":[
            {"did":"123456789","name":"Mi Smart LED Bulb Essential","model":"yeelink.light.color5",
             "localip":"192.168.1.40","token":"00112233445566778899aabbccddeeff"},
            {"did":"9","name":"Hub","model":"lumi.gateway.v3","localip":"","token":""}]}}"#;
        let got = listed(&serde_json::from_str(saved).unwrap());
        assert_eq!(got.len(), 1);
        assert!(got[0].is_light());
        assert_eq!(got[0].ip, "192.168.1.40");
        assert_eq!(unwrapped("&&&START&&&{\"code\":0}").unwrap()["code"], 0);
        assert_eq!(Region::Europe.api(), "https://de.api.io.mi.com/app");
    }
}
