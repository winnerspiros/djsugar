//! Device tokens from the owner's Mi Home account: sign in once (with the captcha or the code by mail or text
//! the account may ask for), list the homes, rooms and devices of a region and keep each lamp's token, so a Mi
//! bulb can be driven over miIO on the local network. The password is never stored and no secret is logged.

use std::time::{SystemTime, UNIX_EPOCH};

use super::{io_err, wire};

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
    pub room: String,
    pub online: bool,
}

impl CloudDevice {
    /// Bulbs and strips, which are what a light show can use.
    pub fn is_light(&self) -> bool {
        self.model.contains(".light.") || self.model.contains("yeelink") || self.model.contains(".bulb")
    }

    /// Reached over Wi-Fi with a token; Bluetooth mesh bulbs are only reached through a hub.
    pub fn on_wifi(&self) -> bool {
        self.token.len() == 32 && !self.did.starts_with("blt.") && !self.ip.is_empty()
    }
}

/// What the account wants next, or the devices once it is satisfied.
#[derive(Debug)]
pub enum Step {
    Devices(Vec<CloudDevice>),
    /// The picture of a captcha whose letters are typed back.
    Captcha(Vec<u8>),
    /// A code was sent by e-mail or text (named here); it is typed back.
    Code(&'static str),
}

/// A sign-in under way: the cookies the account set and how far it got.
#[derive(Debug, Default)]
pub struct Login {
    jar: Vec<(String, String)>,
    user: String,
    hash: String,
    sign: String,
    region: Option<Region>,
    context: String,
    by_phone: bool,
    user_id: String,
    ssecurity: String,
    service: String,
}

const UA: &str = "Android-7.1.1-1.0.0-ONEPLUS A3010-136-ABCDEF0123456789 APP/com.xiaomi.mihome APPV/10.5.201";
const ACCOUNT: &str = "https://account.xiaomi.com";

type Reply = ureq::http::Response<ureq::Body>;

impl Login {
    /// Starts signing in; only the password's hash is kept, for a retry after a captcha.
    pub fn start(user: &str, password: &str, region: Region) -> std::io::Result<(Login, Step)> {
        let mut l = Login {
            user: user.trim().to_string(),
            hash: wire::hex(&wire::md5(&[password.as_bytes()])).to_uppercase(),
            region: Some(region),
            ..Login::default()
        };
        l.jar = vec![("sdkVersion".into(), "accountsdk-18.8.15".into()), ("deviceId".into(), device_id(user))];
        log::info!("mi account: signing in on the {} server", region.name());
        let mut r = l.get(&format!("{ACCOUNT}/pass/serviceLogin?sid=xiaomiio&_json=true"))?;
        let first = unwrapped(&r.body_mut().read_to_string().map_err(io_err)?)?;
        l.sign = first["_sign"].as_str().unwrap_or_default().to_string();
        let step = l.auth("")?;
        Ok((l, step))
    }

    /// The captcha's letters, typed from its picture.
    pub fn captcha(&mut self, letters: &str) -> std::io::Result<Step> {
        log::info!("mi account: captcha answered");
        self.auth(letters.trim())
    }

    /// The code sent by e-mail or text.
    pub fn code(&mut self, code: &str) -> std::io::Result<Step> {
        let (kind, flag) = if self.by_phone { ("Phone", "4") } else { ("Email", "8") };
        log::info!("mi account: checking the {} code", kind.to_lowercase());
        let (ick, context) = (self.cookie("ick"), self.context.clone());
        let url = format!("{ACCOUNT}/identity/auth/verify{kind}");
        let q = [("_flag", flag), ("_json", "true"), ("sid", "xiaomiio"), ("context", context.as_str()), ("mask", "0")];
        let mut r = self
            .post(&url, &q)
            .send_form([
                ("_flag", flag),
                ("ticket", code.trim()),
                ("trust", "true"),
                ("_json", "true"),
                ("ick", ick.as_str()),
            ])
            .map_err(io_err)?;
        self.absorb(&r);
        let said = unwrapped(&r.body_mut().read_to_string().map_err(io_err)?).unwrap_or_default();
        let mut at = said["location"].as_str().map(str::to_string).unwrap_or_default();
        if at.is_empty() {
            log::warn!("mi account: the code was refused (code {})", said["code"]);
            return Err(io_err("that code was not accepted"));
        }
        // The check page hands on to the end of the sign-in, whose headers carry the security key.
        for _ in 0..4 {
            let r = self.get(&at)?;
            if let Some(key) = r.headers().get("extension-pragma").and_then(|v| v.to_str().ok()).and_then(pragma_key) {
                self.ssecurity = key;
            }
            match r.headers().get("location").and_then(|v| v.to_str().ok()) {
                Some(next) if next.contains("sts.api.io.mi.com") && !self.ssecurity.is_empty() => {
                    return self.finish(next.to_string());
                }
                Some(next) => at = next.to_string(),
                None if r.status() == 200 => {}
                None => break,
            }
        }
        log::warn!("mi account: the code was taken but no key followed");
        Err(io_err("the account did not finish the sign-in; try again"))
    }

    fn auth(&mut self, captcha: &str) -> std::io::Result<Step> {
        let (user, hash, sign) = (self.user.clone(), self.hash.clone(), self.sign.clone());
        let mut form = vec![
            ("sid", "xiaomiio"),
            ("hash", hash.as_str()),
            ("callback", "https://sts.api.io.mi.com/sts"),
            ("qs", "%3Fsid%3Dxiaomiio%26_json%3Dtrue"),
            ("user", user.as_str()),
            ("_sign", sign.as_str()),
            ("_json", "true"),
        ];
        if !captcha.is_empty() {
            form.push(("captCode", captcha));
        }
        let mut r = self.post(&format!("{ACCOUNT}/pass/serviceLoginAuth2"), &[]).send_form(form).map_err(io_err)?;
        self.absorb(&r);
        let auth = unwrapped(&r.body_mut().read_to_string().map_err(io_err)?)?;
        let ssecurity = auth["ssecurity"].as_str().unwrap_or_default();
        if ssecurity.len() > 4 {
            self.ssecurity = ssecurity.to_string();
            self.user_id = auth["userId"].to_string().trim_matches('"').to_string();
            log::info!("mi account: password accepted");
            return self.finish(auth["location"].as_str().unwrap_or_default().to_string());
        }
        if let Some(url) = auth["captchaUrl"].as_str().filter(|u| !u.is_empty()) {
            log::info!("mi account: asks for a captcha (code {})", auth["code"]);
            let url = if url.starts_with('/') { format!("{ACCOUNT}{url}") } else { url.to_string() };
            let mut r = self.get(&url)?;
            return Ok(Step::Captcha(r.body_mut().read_to_vec().map_err(io_err)?));
        }
        if let Some(url) = auth["notificationUrl"].as_str().filter(|u| !u.is_empty()) {
            return self.second_factor(url);
        }
        log::warn!("mi account: sign-in refused (code {})", auth["code"]);
        Err(io_err("the account or password was not accepted"))
    }

    /// The account wants a code: the ways it offers are read, and one is sent by mail, or else by text.
    fn second_factor(&mut self, url: &str) -> std::io::Result<Step> {
        self.context = url.split(['?', '&']).find_map(|kv| kv.strip_prefix("context=")).unwrap_or_default().to_string();
        let mut at = url.to_string();
        for _ in 0..4 {
            let r = self.get(&at)?;
            match r.headers().get("location").and_then(|v| v.to_str().ok()) {
                Some(next) => at = next.to_string(),
                None => break,
            }
        }
        let context = self.context.clone();
        let q = [("sid", "xiaomiio"), ("context", context.as_str()), ("_locale", "en_US")];
        let mut r = self.call_get(&format!("{ACCOUNT}/identity/list"), &q)?;
        let list = unwrapped(&r.body_mut().read_to_string().map_err(io_err)?).unwrap_or_default();
        let ways: Vec<i64> =
            list["options"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_i64).collect();
        self.by_phone = !ways.contains(&8) && ways.contains(&4);
        let (kind, said) = if self.by_phone { ("Phone", "phone") } else { ("Email", "e-mail") };
        log::info!("mi account: asks for a code by {said} (ways {ways:?})");
        let ick = self.cookie("ick");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().to_string();
        let q = [
            ("_dc", now.as_str()),
            ("sid", "xiaomiio"),
            ("context", context.as_str()),
            ("mask", "0"),
            ("_locale", "en_US"),
        ];
        let mut r = self
            .post(&format!("{ACCOUNT}/identity/auth/send{kind}Ticket"), &q)
            .send_form([("retry", "0"), ("icode", ""), ("_json", "true"), ("ick", ick.as_str())])
            .map_err(io_err)?;
        self.absorb(&r);
        let sent = unwrapped(&r.body_mut().read_to_string().map_err(io_err)?).unwrap_or_default();
        if sent["code"] != 0 {
            log::warn!("mi account: the code could not be sent (code {})", sent["code"]);
            return Err(io_err("the account could not send a code now; wait a minute and sign in again"));
        }
        Ok(Step::Code(said))
    }

    /// Follows the account's last hop for the service token, then lists the region's devices.
    fn finish(&mut self, location: String) -> std::io::Result<Step> {
        let mut at = location;
        for _ in 0..4 {
            let r = self.get(&at)?;
            match r.headers().get("location").and_then(|v| v.to_str().ok()) {
                Some(next) if self.cookie("serviceToken").is_empty() => at = next.to_string(),
                _ => break,
            }
        }
        self.service = self.cookie("serviceToken");
        if self.user_id.is_empty() || self.user_id == "null" {
            self.user_id = self.cookie("userId");
        }
        if self.service.is_empty() {
            log::warn!("mi account: no service token at the end of the sign-in");
            return Err(io_err("the account gave no service token"));
        }
        log::info!("mi account: signed in");
        Ok(Step::Devices(self.session().devices()?))
    }

    /// The signed-in account, for reaching its devices through the cloud.
    pub fn session(&self) -> Session {
        Session {
            region: self.region.unwrap_or(Region::Europe),
            user_id: self.user_id.clone(),
            ssecurity: self.ssecurity.clone(),
            service: self.service.clone(),
        }
    }

    fn get(&mut self, url: &str) -> std::io::Result<Reply> {
        self.call_get(url, &[])
    }

    fn call_get(&mut self, url: &str, query: &[(&str, &str)]) -> std::io::Result<Reply> {
        let mut q = wire::agent_stepwise().get(url).header("User-Agent", UA).header("Cookie", &self.cookies());
        for (k, v) in query {
            q = q.query(k, v);
        }
        let r = q.call().map_err(io_err)?;
        self.absorb(&r);
        Ok(r)
    }

    fn post(&self, url: &str, query: &[(&str, &str)]) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        let mut q = wire::agent_stepwise().post(url).header("User-Agent", UA).header("Cookie", &self.cookies());
        for (k, v) in query {
            q = q.query(k, v);
        }
        q
    }

    fn absorb(&mut self, r: &Reply) {
        let set = r.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok());
        for (k, v) in set.filter_map(|c| c.split(';').next()?.split_once('=')) {
            if v.is_empty() || v == "EXPIRED" {
                continue;
            }
            self.jar.retain(|(n, _)| n != k);
            self.jar.push((k.to_string(), v.to_string()));
        }
    }

    fn cookie(&self, name: &str) -> String {
        self.jar.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    fn cookies(&self) -> String {
        self.jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
    }
}

/// A signed-in account's keys, kept in memory only and never shown.
#[derive(Clone)]
pub struct Session {
    region: Region,
    user_id: String,
    ssecurity: String,
    service: String,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Session({})", self.region.name())
    }
}

impl Session {
    /// Every home's devices with the room each is in.
    pub fn devices(&self) -> std::io::Result<Vec<CloudDevice>> {
        let homes = self.api(
            "/v2/homeroom/gethome",
            r#"{"fg":true,"fetch_share":true,"fetch_share_dev":true,"limit":300,"app_ver":7}"#,
        )?;
        let mut all = Vec::new();
        for home in homes["result"]["homelist"].as_array().into_iter().flatten() {
            let id = home["id"].to_string();
            let ask = format!(
                r#"{{"home_owner":{},"home_id":{},"limit":200,"get_split_device":true,"support_smart_home":true}}"#,
                self.user_id,
                id.trim_matches('"')
            );
            let list = self.api("/v2/home/home_device_list", &ask)?;
            all.extend(listed(home, &list));
        }
        let lights = all.iter().filter(|d| d.is_light()).count();
        log::info!("mi account: {} devices, {lights} lights", all.len());
        Ok(all)
    }

    /// A raw miIO call handed to the device by the cloud, which reaches it with no path at home.
    pub fn rpc(&self, did: &str, method: &str, params: serde_json::Value) -> std::io::Result<serde_json::Value> {
        let data = serde_json::json!({"id": 1, "method": method, "params": params}).to_string();
        let v = self.api(&format!("/home/rpc/{did}"), &data)?;
        if v["code"] != 0 {
            return Err(io_err(format!("the cloud did not pass the call on (code {})", v["code"])));
        }
        Ok(v["result"].clone())
    }

    /// The keys as one line, for keeping sealed between runs.
    pub fn to_kept(&self) -> String {
        [self.region.code(), &self.user_id, &self.ssecurity, &self.service].join("\t")
    }

    pub fn from_kept(line: &str) -> Option<Session> {
        let mut f = line.trim_end().split('\t');
        let region = f.next().and_then(|c| Region::ALL.into_iter().find(|r| r.code() == c))?;
        let (user_id, ssecurity, service) = (f.next()?.into(), f.next()?.into(), f.next()?.into());
        Some(Session { region, user_id, ssecurity, service })
    }

    /// Reads spec properties through the cloud: a cheap call to time the way to the bulb.
    pub fn get_properties(&self, props: &serde_json::Value) -> std::io::Result<()> {
        let v = self.api("/miotspec/prop/get", &serde_json::json!({"params": props}).to_string())?;
        if v["code"] != 0 {
            Err(io_err(format!("the cloud did not read the bulb (code {})", v["code"])))
        } else {
            Ok(())
        }
    }

    /// Sets spec properties of a device through the cloud; the answer's own codes are checked.
    pub fn set_properties(&self, props: &serde_json::Value) -> std::io::Result<()> {
        let data = serde_json::json!({"params": props}).to_string();
        let v = self.api("/miotspec/prop/set", &data)?;
        if v["code"] != 0 {
            return Err(io_err(format!("the cloud refused the change (code {})", v["code"])));
        }
        match v["result"].as_array().and_then(|r| r.iter().find(|p| p["code"] != 0)) {
            Some(p) => Err(io_err(format!("the bulb refused the change through the cloud (code {})", p["code"]))),
            None => Ok(()),
        }
    }

    /// A call to the region's device service, its fields and answer sealed with the session key.
    fn api(&self, path: &str, data: &str) -> std::io::Result<serde_json::Value> {
        let region = self.region;
        let nonce = nonce();
        let key = signed_nonce(&self.ssecurity, &nonce).ok_or_else(|| io_err("the account sent a broken key"))?;
        let fields = sealed_fields(path, &key, data);
        let cookies = format!(
            "userId={}; yetAnotherServiceToken={s}; serviceToken={s}; locale=en_GB; timezone=GMT%2B01%3A00; \
             is_daylight=1; dst_offset=3600000; channel=MI_APP_STORE",
            self.user_id,
            s = self.service
        );
        let mut q = wire::agent_stepwise()
            .post(format!("{}{path}", region.api()))
            .header("User-Agent", UA)
            .header("Accept-Encoding", "identity")
            .header("x-xiaomi-protocal-flag-cli", "PROTOCAL-HTTP2")
            .header("MIOT-ENCRYPT-ALGORITHM", "ENCRYPT-RC4")
            .header("Cookie", &cookies);
        for (k, v) in fields.iter().map(|(k, v)| (k.as_str(), v.as_str())) {
            q = q.query(k, v);
        }
        q = q.query("ssecurity", &self.ssecurity).query("_nonce", &nonce);
        let mut r = q.send_empty().map_err(io_err)?;
        let body = r.body_mut().read_to_string().map_err(io_err)?;
        if r.status() != 200 {
            log::warn!("mi account: {path} answered {}", r.status());
            return Err(io_err(format!("the account's service answered {}", r.status())));
        }
        opened_answer(&key, &body).ok_or_else(|| io_err("the account's answer did not open"))
    }
}

/// The security key in the header the end of a code sign-in carries.
fn pragma_key(header: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(header).ok()?;
    v["ssecurity"].as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// The account's answers start with a guard before the JSON.
fn unwrapped(body: &str) -> std::io::Result<serde_json::Value> {
    serde_json::from_str(body.trim_start_matches("&&&START&&&")).map_err(io_err)
}

/// A home's devices from its device list, each with its room from the home.
fn listed(home: &serde_json::Value, list: &serde_json::Value) -> Vec<CloudDevice> {
    let text = |d: &serde_json::Value, k: &str| d[k].as_str().unwrap_or_default().to_string();
    let room_of = |did: &str| {
        home["roomlist"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["dids"].as_array().is_some_and(|ds| ds.iter().any(|d| d == did)))
            .map(|r| text(r, "name"))
            .unwrap_or_default()
    };
    list["result"]["device_info"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| CloudDevice {
            name: text(d, "name"),
            model: text(d, "model"),
            did: text(d, "did"),
            ip: text(d, "localip"),
            token: text(d, "token"),
            room: room_of(d["did"].as_str().unwrap_or_default()),
            online: d["isOnline"].as_bool().unwrap_or(true),
        })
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

/// The session key of one call: the account's security key and the nonce, hashed.
fn signed_nonce(ssecurity: &str, nonce: &str) -> Option<String> {
    Some(b64(&wire::sha256(&[&unb64(ssecurity)?, &unb64(nonce)?])))
}

/// The SHA-1 signature over the method, the path, the fields and the key.
fn rc4_signature(path: &str, fields: &[(String, String)], key: &str) -> String {
    use sha1::Digest;
    let mut parts = vec!["POST".to_string(), path.to_string()];
    parts.extend(fields.iter().map(|(k, v)| format!("{k}={v}")));
    parts.push(key.to_string());
    b64(&sha1::Sha1::digest(parts.join("&").as_bytes()))
}

/// The call's fields: the data and its hash sealed with RC4, then signed again sealed.
fn sealed_fields(path: &str, key: &str, data: &str) -> Vec<(String, String)> {
    let mut fields = vec![("data".to_string(), data.to_string())];
    fields.push(("rc4_hash__".into(), rc4_signature(path, &fields, key)));
    for f in &mut fields {
        f.1 = b64(&rc4(key, f.1.as_bytes()));
    }
    let sig = rc4_signature(path, &fields, key);
    fields.push(("signature".into(), sig));
    fields
}

fn opened_answer(key: &str, body: &str) -> Option<serde_json::Value> {
    serde_json::from_slice(&rc4(key, &unb64(body.trim())?)).ok()
}

/// RC4 keyed by the base64 `key`, its first 1024 bytes of stream dropped as the cloud does.
fn rc4(key: &str, data: &[u8]) -> Vec<u8> {
    let key = unb64(key).unwrap_or_default();
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key.get(i % key.len().max(1)).copied().unwrap_or(0));
        s.swap(i, usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    let mut next = || {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[usize::from(i)]);
        s.swap(usize::from(i), usize::from(j));
        s[usize::from(s[usize::from(i)].wrapping_add(s[usize::from(j)]))]
    };
    for _ in 0..1024 {
        next();
    }
    data.iter().map(|b| b ^ next()).collect()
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

    const KEY: &str = "+JfC+ScjV+jXa9PgCRtBpAfTWAAwPFTV0LabBt47GcA=";
    const HOMES: &str = r#"{"fg":true,"fetch_share":true,"fetch_share_dev":true,"limit":300,"app_ver":7}"#;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(unb64("TWE=").unwrap(), b"Ma");
    }

    #[test]
    fn the_home_ask_is_sealed_and_signed_as_the_cloud_expects() {
        // Worked out apart from this code with a reference SHA-256, SHA-1 and RC4 dropping 1024 bytes.
        assert_eq!(signed_nonce("AAECAwQFBgcICQoLDA0ODw==", "ZGVmZ2hpamtsbW5v").unwrap(), KEY);
        let f = sealed_fields("/v2/homeroom/gethome", KEY, HOMES);
        assert_eq!(
            f[0].1,
            "cBCLsMSdgTdCRH90V7AOXrTR5eETRzfpawaUMs6FaCcJwTGDPRbNwBxtlQFws/OXBxv6t97DGavAEhvFBpBCgVhEwo5C3u6oRdYhLSI="
        );
        assert_eq!(f[1], ("rc4_hash__".into(), "PwuGuaWRvW5PdDJgea8Ac+X3p9g0YAu+AUuneg==".into()));
        assert_eq!(f[2], ("signature".into(), "C/ra29R4/8yg4VN9efhPfbcmZHo=".into()));
        assert_eq!(String::from_utf8(rc4(KEY, &unb64(&f[0].1).unwrap())).unwrap(), HOMES);
    }

    #[test]
    fn a_cloud_property_set_is_sealed_and_signed_as_the_reference_does() {
        // Worked out apart from this code, following the reference token extractor's signing.
        let data = r#"{"params":[{"did":"123456789","siid":2,"piid":1,"value":true}]}"#;
        let f = sealed_fields("/miotspec/prop/set", KEY, data);
        assert_eq!(f[0].1, "cBCdtpTGmDYVGwgtE7ETWf60tLhABmb+Z0XefomFaDIF3DbJWFeJgx5howE3/+CBUR/uvoeEV/jZCRqCQf4P");
        assert_eq!(f[1].1, "ZmeXutLGmDUDchI3B+RPT43Fo6IWZCG8JCTWeg==");
        assert_eq!(f[2], ("signature".into(), "kPdb6FbFTSCJfgUdXjt5rFiZOys=".into()));
    }

    #[test]
    fn a_kept_session_reads_back_whole() {
        let s = Session { region: Region::Europe, user_id: "1".into(), ssecurity: "k".into(), service: "t".into() };
        let back = Session::from_kept(&s.to_kept()).unwrap();
        assert_eq!(
            (back.region, back.user_id, back.ssecurity, back.service),
            (Region::Europe, "1".into(), "k".into(), "t".into())
        );
        assert!(Session::from_kept("zz\t1").is_none());
        assert_eq!(format!("{s:?}"), "Session(Europe)");
    }

    #[test]
    fn a_recorded_home_list_opens_and_gives_the_bulb_its_room() {
        let sealed = "cBCOuILC138HDXE7VKYJXLvrtLNQWjnpfVCUItjcJjVOjynJCgrIxAJhuRE3/4rWUQDr8MjDRPedS1/WDpBGk1hEzZ9f5Lr3Fbx0\
                      dzoC1xKXpOMGLTv9E9t/uJuWsNY1noqJFT0kSulUwY94eZ89yn07Ebhxf5kwAvCX3NztgqPMC+6+4L7DMgnY4HY/pZuIgb5lcrpl\
                      Lpkr6ROzA1gq8w==";
        let homes = opened_answer(KEY, sealed).unwrap();
        let home = &homes["result"]["homelist"][0];
        assert_eq!(home["name"], "Home");
        let list = serde_json::json!({"code": 0, "result": {"device_info": [
            {"did": "123456789", "name": "Desk lamp", "model": "yeelink.light.color5", "localip": "192.168.1.40",
             "token": "00112233445566778899aabbccddeeff", "isOnline": true}, // gitleaks:allow: test token
            {"did": "blt.3.abc", "name": "Hall", "model": "yeelink.light.mbulb3", "localip": "", "token": ""},
            {"did": "9", "name": "Hub", "model": "lumi.gateway.v3", "localip": "", "token": ""}]}});
        let got = listed(home, &list);
        assert_eq!(got.len(), 3);
        assert_eq!((got[0].room.as_str(), got[0].is_light(), got[0].on_wifi()), ("Living room", true, true));
        assert_eq!((got[1].is_light(), got[1].on_wifi()), (true, false));
        assert!(!got[2].is_light());
        assert_eq!(unwrapped("&&&START&&&{\"code\":0}").unwrap()["code"], 0);
        assert_eq!(Region::Europe.api(), "https://de.api.io.mi.com/app");
    }

    #[test]
    fn the_end_of_a_code_sign_in_gives_its_key() {
        assert_eq!(pragma_key(r#"{"nonce":1,"ssecurity":"AAEC","psecurity":"x"}"#).as_deref(), Some("AAEC"));
        assert_eq!(pragma_key(r#"{"ssecurity":""}"#), None);
    }
}
