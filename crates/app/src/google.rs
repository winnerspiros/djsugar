//! Staying signed in to YouTube as an Android phone stays signed in to Google: the master token from Google's
//! own page is kept sealed by the system, and the ANDROID client asks with access tokens renewed before they
//! run out, off the UI thread. No token is ever written to the log.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use sugar_net::gauth::{self, Access, Master};

/// How long before an access token runs out a new one is asked for, in seconds.
const EARLY: u64 = 300;

static FILE: OnceLock<PathBuf> = OnceLock::new();
static MASTER: Mutex<Option<Master>> = Mutex::new(None);
static ACCESS: Mutex<Access> = Mutex::new(Access { token: String::new(), expires: 0 });
static RENEWING: AtomicBool = AtomicBool::new(false);
/// Set when Google stopped taking the master token; the hub tells the DJ once.
static LOST: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Where the sealed sign-in is kept, read back off the UI thread; the YouTube client is told to ask for tokens.
pub fn start(file: PathBuf) {
    if FILE.set(file).is_err() {
        return;
    }
    sugar_net::youtube::set_bearer_source(bearer);
    std::thread::spawn(|| {
        let Some(file) = FILE.get() else { return };
        if let Some(m) = vault::open(file).as_deref().and_then(parse) {
            crate::log::note("google: the lasting sign-in is kept");
            *lock(&MASTER) = Some(m);
        }
    });
}

/// Whether a lasting sign-in is kept.
pub fn kept() -> bool {
    lock(&MASTER).is_some()
}

/// The sign-in page whose `oauth_token` cookie is traded for the master token.
pub fn form() -> crate::signin::Form {
    let (url, host, cookie) = gauth::SIGN_IN;
    crate::signin::Form { url, host, cookie, wide: false }
}

/// Trades the page's cookies for the lasting sign-in and keeps it; the account's address, or why not.
/// Blocks on the network: never called on the UI thread.
pub fn sign_in(cookies: &str) -> Result<String, String> {
    let token = gauth::oauth_token(cookies).ok_or("Google's page left no sign-in")?;
    let id = gauth::android_id(seed());
    let m = gauth::master(token, &id).map_err(|e| e.to_string())?;
    let a = gauth::access(&m, gauth::YOUTUBE, now()).map_err(|e| e.to_string())?;
    if let Some(file) = FILE.get()
        && !vault::seal(file, &text(&m))
    {
        crate::log::note("google: the lasting sign-in could not be kept, it lasts until the app closes");
    }
    let email = m.email.clone();
    *lock(&ACCESS) = a;
    *lock(&MASTER) = Some(m);
    LOST.store(false, Ordering::Release);
    crate::log::note("google: signed in to stay");
    Ok(email)
}

/// Another secret, in its own file beside the sign-in and sealed as it is; not kept on Linux and macOS,
/// whose keeping holds the one secret under the app's name.
pub fn seal_other(name: &str, text: &str) -> bool {
    let file = FILE.get().map(|f| f.with_file_name(name));
    !cfg!(any(target_os = "macos", target_os = "linux")) && file.is_some_and(|f| vault::seal(&f, text))
}

pub fn open_other(name: &str) -> Option<String> {
    let file = FILE.get()?.with_file_name(name);
    (!cfg!(any(target_os = "macos", target_os = "linux"))).then(|| vault::open(&file)).flatten()
}

/// Forgets the lasting sign-in, here and in the system's keeping.
pub fn sign_out() {
    *lock(&MASTER) = None;
    *lock(&ACCESS) = Access::default();
    if let Some(file) = FILE.get() {
        vault::forget(file);
    }
}

/// Whether Google stopped taking the sign-in since last asked; true once.
pub fn lost() -> bool {
    LOST.swap(false, Ordering::AcqRel)
}

/// The access token the ANDROID client asks with: a fresh one is kept, one about to run out is renewed in the
/// background, and only one gone stale is asked for here, on the network thread that wants it.
fn bearer() -> Option<String> {
    let t = now();
    {
        let a = lock(&ACCESS);
        if a.fresh(t + EARLY) {
            return Some(a.token.clone());
        }
        if a.fresh(t) {
            if !RENEWING.swap(true, Ordering::AcqRel) {
                std::thread::spawn(|| {
                    renew();
                    RENEWING.store(false, Ordering::Release);
                });
            }
            return Some(a.token.clone());
        }
    }
    renew();
    let a = lock(&ACCESS);
    a.fresh(t).then(|| a.token.clone())
}

fn renew() {
    let Some(m) = lock(&MASTER).clone().filter(|_| crate::services::shown(crate::hub::Service::YouTube)) else {
        return;
    };
    match gauth::access(&m, gauth::YOUTUBE, now()) {
        Ok(a) => *lock(&ACCESS) = a,
        Err(sugar_net::Error::Refused(why)) if revoked(&why) => {
            crate::log::note("google: the lasting sign-in was turned down, the cookies serve again");
            sign_out();
            LOST.store(true, Ordering::Release);
        }
        Err(e) => crate::log::note(&format!("google: no access token this time ({e})")),
    }
}

/// Whether Google's refusal means the master token is gone for good.
fn revoked(why: &str) -> bool {
    ["BadAuthentication", "NeedsBrowser", "DeviceManagementRequiredOrSyncDisabled"].iter().any(|w| why.contains(w))
}

fn seed() -> u64 {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    (n as u64) ^ u64::from(std::process::id()).rotate_left(32)
}

/// The kept text: address, device ID and token, a line each.
fn text(m: &Master) -> String {
    format!("{}\n{}\n{}", m.email, m.android_id, m.token)
}

fn parse(text: &str) -> Option<Master> {
    let mut l = text.lines();
    let (email, android_id, token) = (l.next()?, l.next()?, l.next()?);
    (token.starts_with("aas_et/") && android_id.len() == 16).then(|| Master {
        email: email.to_owned(),
        token: token.to_owned(),
        android_id: android_id.to_owned(),
    })
}

/// A file only the user may read.
fn write_private(file: &Path, bytes: &[u8]) -> bool {
    let ok = std::fs::write(file, bytes).is_ok();
    #[cfg(unix)]
    if ok {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600));
    }
    ok
}

/// The system's keeping: Windows seals the file with the user's DPAPI key.
#[cfg(windows)]
mod vault {
    use std::path::Path;

    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::PCWSTR;

    #[allow(unsafe_code, reason = "DPAPI takes and hands back raw blobs; the one it allocates is freed here")]
    fn run(data: &[u8], seal: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: u32::try_from(data.len()).ok()?, pbData: data.as_ptr().cast_mut() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let r = unsafe {
            if seal {
                CryptProtectData(&input, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            } else {
                CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            }
        };
        r.ok()?;
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        }
        Some(bytes)
    }

    pub fn seal(file: &Path, text: &str) -> bool {
        run(text.as_bytes(), true).is_some_and(|b| super::write_private(file, &b))
    }

    pub fn open(file: &Path) -> Option<String> {
        String::from_utf8(run(&std::fs::read(file).ok()?, false)?).ok()
    }

    pub fn forget(file: &Path) {
        let _ = std::fs::remove_file(file);
    }
}

/// The system's keeping: the Keychain on a Mac, the Secret Service on Linux, through their own command-line
/// tools, the secret going in on standard input and never on the command line. A 0600 file where neither is.
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod vault {
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// What the secret is kept under.
    const NAME: &str = "app.djsugar.google";

    fn put(text: &str) -> bool {
        let (tool, args, input): (&str, Vec<&str>, String) = if cfg!(target_os = "macos") {
            // `security -i` reads its commands from standard input; hex keeps the secret free of quoting.
            let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
            ("security", vec!["-i"], format!("add-generic-password -U -a google -s {NAME} -X {hex}\n"))
        } else {
            let args = vec!["store", "--label=DJ Sugar Google sign-in", "service", NAME, "account", "google"];
            ("secret-tool", args, text.to_owned())
        };
        let Ok(mut child) = Command::new(tool).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).spawn() else {
            return false;
        };
        let wrote = child.stdin.take().is_some_and(|mut s| s.write_all(input.as_bytes()).is_ok());
        child.wait().is_ok_and(|s| s.success()) && wrote
    }

    fn get() -> Option<String> {
        let out = if cfg!(target_os = "macos") {
            Command::new("security").args(["find-generic-password", "-a", "google", "-s", NAME, "-w"]).output()
        } else {
            Command::new("secret-tool").args(["lookup", "service", NAME, "account", "google"]).output()
        };
        let out = out.ok().filter(|o| o.status.success())?;
        let text = String::from_utf8(out.stdout).ok()?;
        let text = text.trim_end_matches('\n');
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// The file only says the secret is in the system's keeping, or holds it where there is none.
    pub fn seal(file: &Path, text: &str) -> bool {
        if put(text) {
            return super::write_private(file, b"kept");
        }
        super::write_private(file, text.as_bytes())
    }

    pub fn open(file: &Path) -> Option<String> {
        let text = std::fs::read_to_string(file).ok()?;
        if text == "kept" { get() } else { Some(text) }
    }

    pub fn forget(file: &Path) {
        if std::fs::read(file).is_ok_and(|t| t == b"kept") {
            let _ = if cfg!(target_os = "macos") {
                Command::new("security").args(["delete-generic-password", "-a", "google", "-s", NAME]).output()
            } else {
                Command::new("secret-tool").args(["clear", "service", NAME, "account", "google"]).output()
            };
        }
        let _ = std::fs::remove_file(file);
    }
}

/// The system's keeping: on Android the file is sealed with an AES key the Keystore makes and keeps, never letting
/// it out. The sealed text is the IV and the ciphertext in Base64, `iv:body`, so only this app on this phone opens it.
#[cfg(target_os = "android")]
mod vault {
    use std::path::Path;

    use jni::errors::Result;
    use jni::objects::{JByteArray, JObject, JObjectArray, JString, JValue};
    use jni::{Env, JavaVM, jni_sig, jni_str};

    const ALIAS: &str = "djsugar.google";
    /// `KeyProperties.PURPOSE_ENCRYPT | PURPOSE_DECRYPT`, and `Cipher.ENCRYPT_MODE` and `DECRYPT_MODE`.
    const BOTH_WAYS: i32 = 1 | 2;
    const ENCRYPT: i32 = 1;
    const DECRYPT: i32 = 2;
    /// `android.util.Base64.NO_WRAP`.
    const NO_WRAP: i32 = 2;

    /// A `String[]` of one.
    fn one<'l>(env: &mut Env<'l>, text: &str) -> Result<JObjectArray<'l>> {
        let s = env.new_string(text)?;
        env.new_object_array(1, jni_str!("java/lang/String"), &s)
    }

    fn key<'l>(env: &mut Env<'l>) -> Result<JObject<'l>> {
        let store = env.new_string("AndroidKeyStore")?;
        let ks = env
            .call_static_method(
                jni_str!("java/security/KeyStore"),
                jni_str!("getInstance"),
                jni_sig!("(Ljava/lang/String;)Ljava/security/KeyStore;"),
                &[JValue::Object(&store)],
            )?
            .l()?;
        let none = JObject::null();
        let sig = jni_sig!("(Ljava/security/KeyStore$LoadStoreParameter;)V");
        env.call_method(&ks, jni_str!("load"), sig, &[JValue::Object(&none)])?;
        let alias = env.new_string(ALIAS)?;
        let sig = jni_sig!("(Ljava/lang/String;[C)Ljava/security/Key;");
        let k = env.call_method(&ks, jni_str!("getKey"), sig, &[JValue::Object(&alias), JValue::Object(&none)])?.l()?;
        if !k.is_null() && env.is_instance_of(&k, jni_str!("javax/crypto/SecretKey"))? {
            return Ok(k);
        }
        let aes = env.new_string("AES")?;
        let g = env
            .call_static_method(
                jni_str!("javax/crypto/KeyGenerator"),
                jni_str!("getInstance"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;"),
                &[JValue::Object(&aes), JValue::Object(&store)],
            )?
            .l()?;
        let b = env.new_object(
            jni_str!("android/security/keystore/KeyGenParameterSpec$Builder"),
            jni_sig!("(Ljava/lang/String;I)V"),
            &[JValue::Object(&alias), JValue::Int(BOTH_WAYS)],
        )?;
        let gcm = one(env, "GCM")?;
        let sig = jni_sig!("([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;");
        env.call_method(&b, jni_str!("setBlockModes"), &sig, &[JValue::Object(&gcm)])?;
        let plain = one(env, "NoPadding")?;
        env.call_method(&b, jni_str!("setEncryptionPaddings"), &sig, &[JValue::Object(&plain)])?;
        let sig = jni_sig!("(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;");
        env.call_method(&b, jni_str!("setKeySize"), sig, &[JValue::Int(256)])?;
        let sig = jni_sig!("()Landroid/security/keystore/KeyGenParameterSpec;");
        let spec = env.call_method(&b, jni_str!("build"), sig, &[])?.l()?;
        let sig = jni_sig!("(Ljava/security/spec/AlgorithmParameterSpec;)V");
        env.call_method(&g, jni_str!("init"), sig, &[JValue::Object(&spec)])?;
        env.call_method(&g, jni_str!("generateKey"), jni_sig!("()Ljavax/crypto/SecretKey;"), &[])?.l()
    }

    fn cipher<'l>(env: &mut Env<'l>) -> Result<JObject<'l>> {
        let how = env.new_string("AES/GCM/NoPadding")?;
        env.call_static_method(
            jni_str!("javax/crypto/Cipher"),
            jni_str!("getInstance"),
            jni_sig!("(Ljava/lang/String;)Ljavax/crypto/Cipher;"),
            &[JValue::Object(&how)],
        )?
        .l()
    }

    fn base64(env: &mut Env<'_>, bytes: &JObject<'_>) -> Result<String> {
        let t = env
            .call_static_method(
                jni_str!("android/util/Base64"),
                jni_str!("encodeToString"),
                jni_sig!("([BI)Ljava/lang/String;"),
                &[JValue::Object(bytes), JValue::Int(NO_WRAP)],
            )?
            .l()?;
        env.cast_local::<JString>(t)?.try_to_string(env)
    }

    fn unbase64<'l>(env: &mut Env<'l>, text: &str) -> Result<JObject<'l>> {
        let t = env.new_string(text)?;
        env.call_static_method(
            jni_str!("android/util/Base64"),
            jni_str!("decode"),
            jni_sig!("(Ljava/lang/String;I)[B"),
            &[JValue::Object(&t), JValue::Int(NO_WRAP)],
        )?
        .l()
    }

    fn seal_text(env: &mut Env<'_>, text: &str) -> Result<String> {
        let key = key(env)?;
        let c = cipher(env)?;
        let sig = jni_sig!("(ILjava/security/Key;)V");
        env.call_method(&c, jni_str!("init"), sig, &[JValue::Int(ENCRYPT), JValue::Object(&key)])?;
        let iv = env.call_method(&c, jni_str!("getIV"), jni_sig!("()[B"), &[])?.l()?;
        let plain = env.byte_array_from_slice(text.as_bytes())?;
        let body = env.call_method(&c, jni_str!("doFinal"), jni_sig!("([B)[B"), &[JValue::Object(&plain)])?.l()?;
        Ok(format!("{}:{}", base64(env, &iv)?, base64(env, &body)?))
    }

    fn open_text(env: &mut Env<'_>, sealed: &str) -> Result<String> {
        let Some((iv, body)) = sealed.split_once(':') else { return Ok(String::new()) };
        let iv = unbase64(env, iv)?;
        let body = unbase64(env, body.trim())?;
        let key = key(env)?;
        let c = cipher(env)?;
        let spec = env.new_object(
            jni_str!("javax/crypto/spec/GCMParameterSpec"),
            jni_sig!("(I[B)V"),
            &[JValue::Int(128), JValue::Object(&iv)],
        )?;
        let sig = jni_sig!("(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V");
        env.call_method(
            &c,
            jni_str!("init"),
            sig,
            &[JValue::Int(DECRYPT), JValue::Object(&key), JValue::Object(&spec)],
        )?;
        let plain = env.call_method(&c, jni_str!("doFinal"), jni_sig!("([B)[B"), &[JValue::Object(&body)])?.l()?;
        let plain = env.cast_local::<JByteArray>(plain)?;
        Ok(String::from_utf8_lossy(&env.convert_byte_array(&plain)?).into_owned())
    }

    #[allow(unsafe_code, reason = "JNI hands us the raw VM pointer, valid for the process's life")]
    fn call(seal: bool, text: &str) -> Option<String> {
        let app = crate::android::app()?;
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> Result<String> {
            let r = if seal { seal_text(env, text) } else { open_text(env, text) };
            if r.is_err() {
                env.exception_clear();
            }
            r
        })
        .ok()
        .filter(|s| !s.is_empty())
    }

    pub fn seal(file: &Path, text: &str) -> bool {
        call(true, text).is_some_and(|s| super::write_private(file, s.as_bytes()))
    }

    pub fn open(file: &Path) -> Option<String> {
        call(false, &std::fs::read_to_string(file).ok()?)
    }

    pub fn forget(file: &Path) {
        let _ = std::fs::remove_file(file);
    }
}

/// An iPhone keeps the app's files encrypted while locked and to the app alone.
#[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android")))]
mod vault {
    use std::path::Path;

    pub fn seal(file: &Path, text: &str) -> bool {
        super::write_private(file, text.as_bytes())
    }

    pub fn open(file: &Path) -> Option<String> {
        std::fs::read_to_string(file).ok()
    }

    pub fn forget(file: &Path) {
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kept_text_reads_back_and_refusals_are_told_apart() {
        let m = Master { email: "a@b.c".into(), token: "aas_et/xyz".into(), android_id: gauth::android_id(7) };
        assert_eq!(parse(&text(&m)), Some(m));
        assert_eq!(parse("a\nb\nc"), None);
        assert!(revoked("Google sign-in: BadAuthentication") && !revoked("Google sign-in: ServiceUnavailable"));
    }
}
