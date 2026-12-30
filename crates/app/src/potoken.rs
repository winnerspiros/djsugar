//! Mints YouTube PO tokens: an unseen web view runs the attestation script (on a phone in a process of its own,
//! on a computer the sign-in program in `--mint` mode) and Rust reads its results back.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use sugar_net::botguard;
use sugar_net::youtube::PoTokens;

/// Minting state: when the integrity token runs out, the page is set up again.
struct Mint {
    expires: Option<Instant>,
    /// After a failed setup, none is tried again before this, so a computer with no web engine is not asked twice.
    retry: Option<Instant>,
    seq: u32,
    /// Streaming tokens of the last few visitors (signed in and out ask as different ones): a token belongs to its
    /// visitor, so it serves every video.
    streaming: Vec<(String, String)>,
    /// The attestation challenge and when it was had: it holds for hours, so a new page set up reuses it.
    challenge: Option<(Instant, String)>,
}

static MINT: Mutex<Mint> =
    Mutex::new(Mint { expires: None, retry: None, seq: 0, streaming: Vec::new(), challenge: None });
/// Visitors whose streaming tokens are kept.
const VISITORS: usize = 4;
/// How long a challenge is used, a little under the six hours it holds.
const CHALLENGE_LIFE: Duration = Duration::from_secs(6 * 3600 - 300);
/// How long a failed setup holds off the next.
const BACK_OFF: Duration = Duration::from_secs(120);
const CHUNK: usize = 1000;
/// Requests `Mint.java` answers: load the page, run a script, read the title.
const LOAD: i32 = 1;
const EVAL: i32 = 2;
const TITLE: i32 = 3;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The token source handed to the YouTube client. With `anew`, the attestation is run again on a new challenge
/// and no kept token handed back: a refused token came back unchanged from the kept ones in 0 ms.
pub fn mint(video: &str, visitor: &str, anew: bool) -> Result<PoTokens, String> {
    if !crate::services::shown(crate::hub::Service::YouTube) {
        return Err(crate::services::UNKNOWN.into());
    }
    let started = Instant::now();
    let mut m = lock(&MINT);
    if anew {
        m.expires = None;
        m.challenge = None;
    }
    let out = mint_inner(&mut m, video, visitor);
    match &out {
        Ok(_) => crate::diag(&format!(
            "token mint ok in {} ms{}",
            started.elapsed().as_millis(),
            if anew { ", attested anew" } else { "" }
        )),
        Err(e) => {
            // The page may have gone with its process: the next mint loads it again.
            if m.expires.is_none() {
                m.retry = Some(Instant::now() + BACK_OFF);
                m.challenge = None;
            }
            m.expires = None;
            crate::diag(&format!("token mint failed: {e}"));
        }
    }
    out
}

/// Installs the token source and sets the page up off the startup path, then again shortly before each
/// integrity token runs out, so a song's first ask finds one ready.
pub fn start() {
    if !page::here() {
        return;
    }
    sugar_net::youtube::set_po_token_source(mint);
    std::thread::spawn(|| {
        loop {
            let next = {
                let mut m = lock(&MINT);
                if fresh(&mut m).is_err() {
                    m.retry = Some(Instant::now() + BACK_OFF);
                    m.challenge = None;
                    return;
                }
                m.expires
            };
            let Some(at) = next else { return };
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            lock(&MINT).expires = None;
        }
    });
}

/// Sets the page up when its integrity token has run out.
fn fresh(m: &mut Mint) -> Result<(), String> {
    if !crate::services::shown(crate::hub::Service::YouTube) {
        return Err(crate::services::UNKNOWN.into());
    }
    if m.expires.is_some_and(|t| Instant::now() < t) {
        return Ok(());
    }
    if m.retry.is_some_and(|t| Instant::now() < t) {
        return Err("the token page failed a moment ago".into());
    }
    m.expires = None;
    m.streaming.clear();
    setup(m)?;
    m.retry = None;
    Ok(())
}

fn mint_inner(m: &mut Mint, video: &str, visitor: &str) -> Result<PoTokens, String> {
    fresh(m)?;
    let visitor = if visitor.is_empty() { video } else { visitor };
    let kept = m.streaming.iter().find(|(v, _)| v == visitor).map(|(_, t)| t.clone());
    let streaming = match kept {
        Some(t) => t,
        None => {
            let t = token(m, visitor)?;
            if m.streaming.len() >= VISITORS {
                m.streaming.remove(0);
            }
            m.streaming.push((visitor.to_owned(), t.clone()));
            t
        }
    };
    let player = if video.is_empty() { String::new() } else { token(m, video)? };
    Ok(PoTokens { player, streaming, visitor: visitor.to_owned() })
}

/// Loads the page, runs the attestation script and stores the integrity token in it.
fn setup(m: &mut Mint) -> Result<(), String> {
    page::call(LOAD, botguard::USER_AGENT, "https://www.youtube.com", botguard::PAGE)?;
    wait_title(|t| t == "ready", Duration::from_secs(20)).map_err(|e| format!("page: {e}"))?;
    let kept = m.challenge.as_ref().filter(|(at, _)| at.elapsed() < CHALLENGE_LIFE).map(|(_, c)| c.clone());
    let challenge = match kept {
        Some(c) => c,
        None => {
            let c = botguard::challenge().map_err(|e| format!("challenge: {e}"))?;
            m.challenge = Some((Instant::now(), c.clone()));
            c
        }
    };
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
    page::call(EVAL, &js, "", "").map(drop)
}

fn wait_title(done: impl Fn(&str) -> bool, limit: Duration) -> Result<String, String> {
    let until = Instant::now() + limit;
    loop {
        let t = page::call(TITLE, "", "", "")?;
        if done(&t) {
            return Ok(t);
        }
        if Instant::now() >= until {
            return Err(format!("timed out, title {:?}", t.chars().take(80).collect::<String>()));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(target_os = "android")]
mod page {
    use jni::objects::{JObject, JString, JValue};
    use jni::{JavaVM, jni_sig, jni_str};

    pub fn here() -> bool {
        true
    }

    /// One request to the web view, which `Mint` in the app's Java keeps in a process of its own, so the system
    /// ending that process along with Google Play services never ends the music. Never called on the main thread.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers, valid for the process's life")]
    pub fn call(code: i32, a: &str, b: &str, c: &str) -> Result<String, String> {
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
}

/// A computer's token page: the sign-in program beside the app's, kept running with no window shown. It takes
/// scripts as lines on its input and writes each message of the page as a line, the last one kept as the title.
#[cfg(not(target_os = "android"))]
mod page {
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::{Arc, Mutex};

    use super::{EVAL, LOAD, TITLE, botguard, lock};

    struct Page {
        child: Child,
        input: ChildStdin,
        title: Arc<Mutex<String>>,
    }

    static PAGE: Mutex<Option<Page>> = Mutex::new(None);

    fn program() -> Option<PathBuf> {
        let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
        Some(dir.join(format!("djsugar-signin{}", std::env::consts::EXE_SUFFIX))).filter(|p| p.is_file())
    }

    pub fn here() -> bool {
        program().is_some()
    }

    pub fn call(code: i32, a: &str, _: &str, _: &str) -> Result<String, String> {
        let mut g = lock(&PAGE);
        match code {
            LOAD => {
                if let Some(mut old) = g.take() {
                    let _ = old.child.kill();
                    let _ = old.child.wait();
                }
                *g = Some(open(a)?);
                Ok(String::new())
            }
            EVAL => {
                let p = g.as_mut().ok_or("no token page")?;
                writeln!(p.input, "{}", a.replace(['\n', '\r'], " "))
                    .and_then(|()| p.input.flush())
                    .map_err(|e| format!("token page: {e}"))?;
                Ok(String::new())
            }
            TITLE => {
                let p = g.as_mut().ok_or("no token page")?;
                if let Ok(Some(end)) = p.child.try_wait() {
                    *g = None;
                    return Err(format!("the token page ended ({end})"));
                }
                Ok(lock(&*p.title).clone())
            }
            _ => Err("unknown request".into()),
        }
    }

    fn open(agent: &str) -> Result<Page, String> {
        let mut child = Command::new(program().ok_or("no sign-in program")?)
            .args(["--mint", agent, botguard::SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("token page: {e}"))?;
        let input = child.stdin.take().ok_or("no input")?;
        let output = child.stdout.take().ok_or("no output")?;
        let title = Arc::new(Mutex::new(String::new()));
        let shared = Arc::clone(&title);
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                *lock(&*shared) = line;
            }
        });
        Ok(Page { child, input, title })
    }
}
