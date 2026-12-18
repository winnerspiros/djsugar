//! Mints YouTube PO tokens on Android: a hidden web view in a process of its own runs
//! the attestation script and Rust reads results from its title.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use jni::objects::{JObject, JString, JValue};
use jni::{JavaVM, jni_sig, jni_str};
use sugar_net::botguard;
use sugar_net::youtube::PoTokens;

/// Minting state: when the integrity token runs out, the page is set up again.
struct Mint {
    expires: Option<Instant>,
    seq: u32,
    /// The streaming token of the last visitor: it belongs to the visitor, so it serves every video.
    streaming: Option<(String, String)>,
}

static MINT: Mutex<Mint> = Mutex::new(Mint { expires: None, seq: 0, streaming: None });
const CHUNK: usize = 1000;
/// Requests `Mint.java` answers: load the page, run a script, read the title.
const LOAD: i32 = 1;
const EVAL: i32 = 2;
const TITLE: i32 = 3;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The token source handed to the YouTube client.
pub fn mint(video: &str, visitor: &str) -> Result<PoTokens, String> {
    let started = Instant::now();
    let mut m = lock(&MINT);
    let out = mint_inner(&mut m, video, visitor);
    match &out {
        Ok(_) => crate::diag(&format!("token mint ok in {} ms", started.elapsed().as_millis())),
        Err(e) => {
            // The page may have gone with its process: the next mint loads it again.
            m.expires = None;
            crate::diag(&format!("token mint failed: {e}"));
        }
    }
    out
}

fn mint_inner(m: &mut Mint, video: &str, visitor: &str) -> Result<PoTokens, String> {
    if m.expires.is_none_or(|t| Instant::now() >= t) {
        m.expires = None;
        m.streaming = None;
        setup(m)?;
    }
    let visitor = if visitor.is_empty() { video } else { visitor };
    let streaming = match m.streaming.clone().filter(|(v, _)| v == visitor) {
        Some((_, t)) => t,
        None => {
            let t = token(m, visitor)?;
            m.streaming = Some((visitor.to_owned(), t.clone()));
            t
        }
    };
    let player = if video.is_empty() { String::new() } else { token(m, video)? };
    Ok(PoTokens { player, streaming, visitor: visitor.to_owned() })
}

/// Loads the page, runs the attestation script and stores the integrity token in it.
fn setup(m: &mut Mint) -> Result<(), String> {
    call(LOAD, botguard::USER_AGENT, "https://www.youtube.com", botguard::PAGE)?;
    wait_title(|t| t == "ready", Duration::from_secs(20)).map_err(|e| format!("page: {e}"))?;
    let challenge = botguard::challenge().map_err(|e| format!("challenge: {e}"))?;
    let response = run(
        m,
        &format!(
            "runBotGuard({challenge}).then(function (r) {{ signals = r.out; report(TAG, r.response); }}, function (e) {{ fail(TAG, e); }});"
        ),
        Duration::from_secs(30),
    )?;
    let (integrity, ttl) = botguard::integrity(&response).map_err(|e| format!("integrity: {e}"))?;
    eval(format!("integrity = {integrity};"))?;
    m.expires = Some(Instant::now() + ttl.saturating_sub(Duration::from_secs(600)));
    Ok(())
}

fn token(m: &mut Mint, id: &str) -> Result<String, String> {
    let bytes = botguard::js_bytes(id.as_bytes());
    let csv = run(
        m,
        &format!("report(TAG, Array.from(mint(signals, integrity, {bytes})).join(','));"),
        Duration::from_secs(10),
    )?;
    botguard::token_from_csv(&csv).ok_or_else(|| "token bytes unreadable".into())
}

/// Runs `body` in the page with `TAG` bound to a fresh tag and returns what it
/// reports, read back through the title in pieces.
fn run(m: &mut Mint, body: &str, limit: Duration) -> Result<String, String> {
    m.seq = m.seq.wrapping_add(1);
    let tag = format!("r{}", m.seq);
    eval(format!("(function (TAG) {{ try {{ {body} }} catch (e) {{ fail(TAG, e); }} }})('{tag}');"))?;
    let (head, fail) = (format!("{tag}:"), format!("!{tag}:"));
    let title = wait_title(|t| t.starts_with(&head) || t.starts_with(&fail), limit)?;
    if let Some(why) = title.strip_prefix(&fail) {
        return Err(why.chars().take(300).collect());
    }
    let len: usize = title[head.len()..].parse().map_err(|_| "bad length")?;
    let mut out = String::with_capacity(len);
    let mut at = 0;
    while at < len {
        let piece = format!("{tag}.{at}:");
        eval(format!("chunk('{}', {at}, {CHUNK});", &piece[..piece.len() - 1]))?;
        let t = wait_title(|t| t.starts_with(&piece), Duration::from_secs(5))?;
        let part = &t[piece.len()..];
        if part.is_empty() {
            return Err("result cut short".into());
        }
        at += part.encode_utf16().count();
        out.push_str(part);
    }
    Ok(out)
}

fn eval(js: String) -> Result<(), String> {
    call(EVAL, &js, "", "").map(drop)
}

fn wait_title(done: impl Fn(&str) -> bool, limit: Duration) -> Result<String, String> {
    let until = Instant::now() + limit;
    loop {
        let t = call(TITLE, "", "", "")?;
        if done(&t) {
            return Ok(t);
        }
        if Instant::now() >= until {
            return Err(format!("timed out, title {:?}", t.chars().take(80).collect::<String>()));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// One request to the web view, which `Mint` in the app's Java keeps in a process of its own, so the system
/// ending that process along with Google Play services never ends the music. Never called on the main thread.
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers, valid for the process's life")]
fn call(code: i32, a: &str, b: &str, c: &str) -> Result<String, String> {
    let app = crate::android::app().ok_or("no activity")?;
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<String> {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let (a, b, c) = (env.new_string(a)?, env.new_string(b)?, env.new_string(c)?);
        let r = env
            .call_method(
                &activity,
                jni_str!("mint"),
                jni_sig!("(ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Int(code), JValue::Object(&a), JValue::Object(&b), JValue::Object(&c)],
            )
            .and_then(|t| t.l())
            .and_then(|t| env.cast_local::<JString>(t)?.try_to_string(env));
        if r.is_err() {
            env.exception_clear();
        }
        r
    })
    .map_err(|e| format!("token process: {e}"))
}
