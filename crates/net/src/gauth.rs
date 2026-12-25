//! A Google account signed in the way an Android phone keeps it: the sign-in page leaves a one-time
//! `oauth_token` cookie, which is traded once for a lasting master token, and that is traded for an hour's
//! access token for one scope whenever one runs out. No password passes through here: the user signs in on
//! Google's own page. The flow is the one microG implements (Apache-2.0); this is our own code of it.

use std::collections::HashMap;

use crate::http::{agent, read};
use crate::{Error, Result};

const AUTH: &str = "https://android.clients.google.com/auth";
/// Play services' version the exchange claims to come from.
const GMS_VERSION: &str = "240913000";

/// Where the sign-in starts, the host whose cookies it leaves, and the cookie that tells it is done.
pub const SIGN_IN: (&str, &str, &str) =
    ("https://accounts.google.com/EmbeddedSetup", "accounts.google.com", "oauth_token");

/// The scope, app and app signature the YouTube app asks its access tokens with.
pub const YOUTUBE: Scope = Scope {
    scope: "oauth2:https://www.googleapis.com/auth/youtube",
    app: "com.google.android.youtube",
    sig: "24bb24c05e47e0aefa68a58a766179d9b613a600",
};

#[derive(Clone, Copy, Debug)]
pub struct Scope {
    pub scope: &'static str,
    pub app: &'static str,
    pub sig: &'static str,
}

/// The lasting sign-in: the account's address, its master token, and the device ID it was given to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Master {
    pub email: String,
    pub token: String,
    pub android_id: String,
}

/// An access token and the Unix second it runs out at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
    pub token: String,
    pub expires: u64,
}

impl Access {
    /// Whether it still serves for a minute more.
    pub fn fresh(&self, now: u64) -> bool {
        !self.token.is_empty() && now + 60 < self.expires
    }
}

/// A new device ID: sixteen hex digits, kept with the master token it is given to.
pub fn android_id(seed: u64) -> String {
    let mut x = seed ^ 0x9e37_79b9_7f4a_7c15;
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    format!("{:016x}", (x ^ (x >> 31)) | 1 << 60)
}

/// The `oauth_token` cookie among a page's cookies.
pub fn oauth_token(cookies: &str) -> Option<&str> {
    cookies.split(';').filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == "oauth_token").map(|(_, v)| v)
}

/// The `key=value` lines the auth server answers with.
fn lines(text: &str) -> HashMap<&str, &str> {
    text.lines().filter_map(|l| l.split_once('=')).collect()
}

fn post(form: &[(&str, &str)], app: &str) -> Result<HashMap<String, String>> {
    let req = agent()
        .post(AUTH)
        .header("User-Agent", "GoogleAuth/1.4")
        .header("app", app)
        .header("device", form.iter().find(|(k, _)| *k == "androidId").map_or("", |(_, v)| *v));
    let (status, text) = read(req.send_form(form.iter().copied()))?;
    let got = lines(&text);
    if let Some(why) = got.get("Error") {
        return Err(Error::Refused(format!("Google sign-in: {why}")));
    }
    if status >= 400 {
        return Err(Error::Status(status));
    }
    Ok(got.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())
}

/// Trades the sign-in page's one-time `oauth_token` for the lasting master token.
pub fn master(oauth_token: &str, android_id: &str) -> Result<Master> {
    let got = post(
        &[
            ("androidId", android_id),
            ("lang", "en_US"),
            ("google_play_services_version", GMS_VERSION),
            ("sdk_version", "30"),
            ("device_country", "us"),
            ("service", "ac2dm"),
            ("ACCESS_TOKEN", "1"),
            ("callerPkg", "com.google.android.gms"),
            ("add_account", "1"),
            ("get_accountid", "1"),
            ("has_permission", "1"),
            ("Token", oauth_token),
        ],
        "com.google.android.gms",
    )?;
    let token = got.get("Token").filter(|t| t.starts_with("aas_et/")).cloned();
    let token = token.ok_or_else(|| Error::Refused("Google sign-in: no master token".into()))?;
    let email = got.get("Email").cloned().unwrap_or_default();
    Ok(Master { email, token, android_id: android_id.to_owned() })
}

/// An access token for the scope, from the master token; asked again whenever the last runs out.
pub fn access(m: &Master, s: Scope, now: u64) -> Result<Access> {
    let got = post(
        &[
            ("androidId", m.android_id.as_str()),
            ("lang", "en_US"),
            ("google_play_services_version", GMS_VERSION),
            ("sdk_version", "30"),
            ("device_country", "us"),
            ("accountType", "HOSTED_OR_GOOGLE"),
            ("Email", m.email.as_str()),
            ("has_permission", "1"),
            ("EncryptedPasswd", m.token.as_str()),
            ("service", s.scope),
            ("source", "android"),
            ("app", s.app),
            ("client_sig", s.sig),
            ("callerPkg", s.app),
            ("callerSig", s.sig),
        ],
        s.app,
    )?;
    access_of(&got, now)
}

fn access_of(got: &HashMap<String, String>, now: u64) -> Result<Access> {
    let token = got.get("Auth").filter(|t| !t.is_empty()).cloned();
    let token = token.ok_or_else(|| Error::Refused("Google sign-in: no access token".into()))?;
    let expires = got.get("Expiry").and_then(|e| e.parse().ok()).unwrap_or(now + 3000);
    Ok(Access { token, expires })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cookie_and_the_answer_are_read() {
        assert_eq!(oauth_token("a=1; oauth_token=oauth2_4/x=y; b=2"), Some("oauth2_4/x=y"));
        assert_eq!(oauth_token("a=1"), None);
        let text = "SID=s\nAuth=ya29.t\nExpiry=1700003600\n";
        let got: HashMap<String, String> = lines(text).into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        let a = access_of(&got, 1_700_000_000).unwrap();
        assert_eq!(a, Access { token: "ya29.t".into(), expires: 1_700_003_600 });
        assert!(a.fresh(1_700_000_000) && !a.fresh(1_700_003_590));
    }

    #[test]
    fn a_device_id_is_sixteen_hex_digits_and_differs_by_seed() {
        let (a, b) = (android_id(1), android_id(2));
        assert!(a.len() == 16 && a.chars().all(|c| c.is_ascii_hexdigit()) && a != b);
    }
}
