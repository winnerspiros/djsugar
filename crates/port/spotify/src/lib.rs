//! Spotify for the decks, on Spotify's own client protocol: no developer app or client id to register.
//! Login is on Spotify's web page; the account is kept as reusable credentials in the cache directory.
//! Lists and lyrics come from the client endpoints of the session; the sound of a track is got elsewhere.

mod browse;
mod canvas;
mod lyrics;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::SessionConfig;
use librespot_core::http_client::HttpClient;
use librespot_core::session::Session;
use librespot_core::spotify_id::SpotifyId;
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use tokio::sync::watch;

/// The client id librespot logs in with on the web (Spotify's own; its
/// login page takes a loopback redirect)
const WEB_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
const WEB_PORT: u16 = 5588;
/// The login's scopes (the session itself only needs "streaming")
const WEB_API_SCOPES: &str = "streaming user-read-private user-library-read \
playlist-read-private playlist-read-collaborative";
/// Left by builds that browsed through the Web API; removed at logout
const OLD_WEB_TOKEN_FILE: &str = "web_token.json";

/// How long the steps after the browser wait for the network to come back
const NETWORK_WAIT: Duration = Duration::from_secs(60);

/// Stack of every thread running librespot (its futures are large)
const WORK_STACK: usize = 16 * 1024 * 1024;

fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("spotify")
            .thread_stack_size(WORK_STACK)
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// The logged-in session; made again from the stored credentials when the
/// connection dropped
fn current() -> &'static Mutex<Option<Session>> {
    static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}

/// Ends a running login (spotify_cancel_login)
fn cancel() -> &'static watch::Sender<u64> {
    static CANCEL: OnceLock<watch::Sender<u64>> = OnceLock::new();
    CANCEL.get_or_init(|| watch::channel(0).0)
}

/// The redirect URL caught by a login page shown inside the app
fn redirect() -> &'static watch::Sender<String> {
    static REDIRECT: OnceLock<watch::Sender<String>> = OnceLock::new();
    REDIRECT.get_or_init(|| watch::channel(String::new()).0)
}

/// What a redirect query means for the login with `state`: None when it is
/// not this login's, else its code or error
fn answer(query: &str, state: &str) -> Option<Result<String, String>> {
    if query_value(query, "state").as_deref() != Some(state) {
        return None;
    }
    Some(query_value(query, "code").ok_or_else(|| query_value(query, "error").unwrap_or_else(|| "refused".to_owned())))
}

async fn cancelled(mut rx: watch::Receiver<u64>) {
    let _ = rx.changed().await;
}

fn cache(dir: &Path) -> Result<Cache, String> {
    Cache::new(Some(dir), None, None, None).map_err(|e| format!("Cache: {e}"))
}

/// One per install: Spotify lists the device under it
fn device_id(dir: &Path) -> String {
    let path = dir.join("device_id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        if id.trim().len() == 40 {
            return id.trim().to_owned();
        }
    }
    let mut bytes = [0u8; 20];
    rand::rng().fill_bytes(&mut bytes);
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let _ = std::fs::write(&path, &id);
    id
}

fn config(dir: &Path) -> SessionConfig {
    let tmp_dir = dir.join("tmp");
    let _ = std::fs::create_dir_all(&tmp_dir);
    // The login's client id: the stored credentials belong to it, and login5 sends the session's.
    // The default on Android is the Spotify app's id, which Spotify answers with INVALID_CREDENTIALS.
    SessionConfig {
        client_id: WEB_CLIENT_ID.to_owned(),
        device_id: device_id(dir),
        tmp_dir,
        ..SessionConfig::default()
    }
}

/// Logs in and keeps the session; the reusable credentials Spotify returns
/// are stored in `dir`, so later starts need no login
async fn connect(dir: &Path, credentials: Credentials) -> Result<Session, String> {
    let session = Session::new(config(dir), Some(cache(dir)?));
    session.connect(credentials, true).await.map_err(|e| format!("Spotify login: {e}"))?;
    // Not shut down: a download may still use the old one; it ends with
    // its last user
    *current().lock().unwrap() = Some(session.clone());
    Ok(session)
}

fn live_session() -> Option<Session> {
    current().lock().unwrap().as_ref().filter(|session| !session.is_invalid()).cloned()
}

/// The logged-in session; one connect at a time, so downloads started
/// together share it
async fn session(dir: &Path) -> Result<Session, String> {
    static CONNECTING: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    if let Some(session) = live_session() {
        return Ok(session);
    }
    let _connecting = CONNECTING.get_or_init(Default::default).lock().await;
    if let Some(session) = live_session() {
        return Ok(session); // made while this one waited
    }
    let credentials = cache(dir)?.credentials().ok_or_else(|| "Not logged in to Spotify".to_owned())?;
    connect(dir, credentials).await
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
                continue;
            }
            (b'+', _) => out.push(b' '),
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn form_encode(pairs: &[(&str, &str)]) -> String {
    let encode = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&")
}

/// Opens DJ Sugar again: the Android package claims this link.
const BACK_TO_APP: &str = "djsugar://back";

fn html_page(title: &str, text: &str) -> String {
    format!(
        "<!doctype html><html><head><meta name=\"viewport\" content=\"width=device-width\">\
         </head><body style=\"font-family:sans-serif;text-align:center;margin-top:30vh;\
         background:#121212;color:#fff\"><h2>{title}</h2><p>{text}</p>\
         <p><a href=\"{BACK_TO_APP}\" style=\"color:#1ed760;font-size:1.2em\">Back to DJ Sugar</a></p>\
         <script>location.href=\"{BACK_TO_APP}\";</script></body></html>"
    )
}

/// No connection (DNS, connect), not an answer from Spotify
fn is_network_error(error: &str) -> bool {
    let error = error.to_lowercase();
    [
        "lookup address",
        "dns error",
        "client error (connect)",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "timed out",
    ]
    .iter()
    .any(|marker| error.contains(marker))
}

/// Android keeps the network from an app in the background for a moment:
/// the login steps after the browser are tried again (only when the
/// network failed) until it is in front
async fn retry<T, F, Fut>(mut step: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let until = Instant::now() + NETWORK_WAIT;
    let mut pause = Duration::from_millis(200);
    loop {
        match step().await {
            Ok(value) => return Ok(value),
            Err(e) if Instant::now() < until && is_network_error(&e) => {
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(2));
            }
            Err(e) => return Err(e),
        }
    }
}

/// The code: from the in-app login page, or the browser's redirect to
/// http://127.0.0.1:5588/login
async fn wait_for_code(
    listener: TcpListener,
    mut redirects: watch::Receiver<String>,
    state: &str,
) -> Result<String, String> {
    loop {
        let (mut stream, _) = tokio::select! {
            accepted = listener.accept() => accepted.map_err(|e| e.to_string())?,
            changed = redirects.changed() => {
                changed.map_err(|e| e.to_string())?;
                let url = redirects.borrow_and_update().clone();
                let query = url.split_once('?').map_or("", |(_, q)| q);
                match answer(query, state) {
                    Some(result) => return result,
                    None => continue,
                }
            }
        };
        let mut request = vec![0u8; 8192];
        let n = match tokio::time::timeout(Duration::from_secs(10), stream.read(&mut request)).await {
            Ok(Ok(n)) => n,
            _ => continue,
        };
        let request = String::from_utf8_lossy(&request[..n]).into_owned();
        let target = request.split_whitespace().nth(1).unwrap_or("");
        let Some(query) = target.strip_prefix("/login?") else {
            // favicon and the like
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        };
        // Not from the login started here (another page, an old tab): answered,
        // but the login keeps waiting for its own
        let result = answer(query, state);
        let body = if matches!(result, Some(Ok(_))) {
            html_page("Logged in to Spotify", "Go back to DJ Sugar.")
        } else {
            html_page("Spotify login failed", "Go back to DJ Sugar and try again.")
        };
        let _ = stream
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await;
        let _ = stream.shutdown().await;
        if let Some(result) = result {
            return result;
        }
    }
}

/// Spotify's login page in the browser (PKCE), back on a loopback port
async fn login_web(dir: PathBuf, open_url: Box<dyn Fn(&str) + Send>) -> Result<String, String> {
    // First: a cancel sent from now on is seen
    let rx = cancel().subscribe();
    tokio::select! {
        user = login_web_steps(dir, open_url) => user,
        () = cancelled(rx) => Err("cancelled".to_owned()),
    }
}

/// The port of a login just cancelled can take a moment to be free
async fn bind_login_port() -> Result<TcpListener, String> {
    let mut attempt = 0;
    loop {
        match TcpListener::bind(("127.0.0.1", WEB_PORT)).await {
            Ok(listener) => return Ok(listener),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && attempt < 20 => {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(e) => return Err(format!("Login port {WEB_PORT}: {e}")),
        }
    }
}

async fn login_web_steps(dir: PathBuf, open_url: Box<dyn Fn(&str) + Send>) -> Result<String, String> {
    let redirect = format!("http://127.0.0.1:{WEB_PORT}/login");
    let mut redirects = self::redirect().subscribe();
    redirects.mark_unchanged(); // only redirects of this login
    let listener = bind_login_port().await?;
    let mut random = [0u8; 64];
    rand::rng().fill_bytes(&mut random);
    let verifier = URL_SAFE_NO_PAD.encode(random);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = URL_SAFE_NO_PAD.encode(&random[..16]);
    open_url(&format!(
        "https://accounts.spotify.com/authorize?{}",
        form_encode(&[
            ("client_id", WEB_CLIENT_ID),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("scope", WEB_API_SCOPES),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("state", &state),
        ])
    ));
    let code = wait_for_code(listener, redirects, &state).await?;
    let json = token_request(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("client_id", WEB_CLIENT_ID),
        ("code_verifier", &verifier),
    ])
    .await?;
    let token = json["access_token"].as_str().ok_or_else(|| format!("Spotify login: {json}"))?.to_owned();
    retry(|| connect(&dir, Credentials::with_access_token(token.clone()))).await.map(|session| session.username())
}

/// accounts.spotify.com/api/token, retried while the network is away
async fn token_request(form: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let body = form_encode(form);
    let response = retry(|| async {
        let request = http::Request::post("https://accounts.spotify.com/api/token")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(bytes::Bytes::from(body.clone()))
            .map_err(|e| e.to_string())?;
        HttpClient::new(None).request_body(request).await.map_err(|e| format!("Spotify login: {e:?}"))
    })
    .await?;
    serde_json::from_slice(&response).map_err(|e| format!("Spotify login: {e}"))
}

/// Runs `work` on a large-stack thread, kept a while for the next call, and waits:
/// the session's futures are large, and a panic there ends in an error message.
fn guarded<T, Fut>(work: impl FnOnce() -> Fut + Send + 'static) -> Result<T, String>
where
    T: Send + 'static,
    Fut: Future<Output = Result<T, String>>,
{
    type Job = Box<dyn FnOnce() + Send>;
    static IDLE: Mutex<Vec<std::sync::mpsc::Sender<Job>>> = Mutex::new(Vec::new());
    const KEPT: Duration = Duration::from_secs(60);
    let (done, answer) = std::sync::mpsc::channel();
    let mut job: Job = Box::new(move || {
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime().block_on(work())));
        let _ = done.send(out.unwrap_or_else(|_| Err("Spotify: internal error".to_owned())));
    });
    // A thread kept idle too long has gone: its job comes back and the next is asked.
    while let Some(idle) = IDLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop() {
        match idle.send(job) {
            Ok(()) => return answer.recv().unwrap_or_else(|_| Err("Spotify: internal error".to_owned())),
            Err(back) => job = back.0,
        }
    }
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    tx.send(job).map_err(|_| "Spotify: internal error".to_owned())?;
    std::thread::Builder::new()
        .name("spotify-call".to_owned())
        .stack_size(WORK_STACK)
        .spawn(move || {
            while let Ok(job) = rx.recv_timeout(KEPT) {
                job();
                IDLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(tx.clone());
            }
        })
        .map_err(|e| format!("Spotify: {e}"))?;
    answer.recv().unwrap_or_else(|_| Err("Spotify: internal error".to_owned()))
}

/// Login on Spotify's web page: `open` gets the page to show, and the page
/// comes back to a loopback port or through [`login_redirect`]. Blocks until
/// then or [`cancel_login`] ("cancelled"); gives the account's name.
pub fn login(dir: &Path, open: impl Fn(&str) + Send + 'static) -> Result<String, String> {
    let dir = dir.to_path_buf();
    guarded(move || login_web(dir, Box::new(open)))
}

/// A login page shown inside the app reached the redirect address `url`.
pub fn login_redirect(url: &str) {
    redirect().send_replace(url.to_owned());
}

/// Ends the running login.
pub fn cancel_login() {
    cancel().send_modify(|n| *n += 1);
}

/// An account is stored in `dir`, so no login is needed.
pub fn logged_in(dir: &Path) -> bool {
    cache(dir).is_ok_and(|c| c.credentials().is_some())
}

/// Forgets the stored account.
pub fn logout(dir: &Path) {
    if let Some(session) = current().lock().unwrap().take() {
        session.shutdown();
    }
    let _ = std::fs::remove_file(dir.join("credentials.json"));
    let _ = std::fs::remove_file(dir.join(OLD_WEB_TOKEN_FILE));
}

/// Connects the stored account ahead of its first use, so the first list does not wait for the connection.
pub fn warm(dir: &Path) {
    let dir = dir.to_path_buf();
    let _ = guarded(move || async move { session(&dir).await.map(drop) });
}

/// A list of the account: `request` is "profile" (`{"name"}`), "playlists",
/// "liked", `playlist:ID` or `search:WORDS`. Lists are `{"items": [...],
/// "next": offset of the next page or -1}`. Blocks until done.
pub fn browse(dir: &Path, request: &str, offset: usize, limit: usize) -> Result<serde_json::Value, String> {
    let (dir, request, limit) = (dir.to_path_buf(), request.to_owned(), limit.clamp(1, 100));
    guarded(move || async move {
        let session = session(&dir).await?;
        browse::browse(&session, &request, offset, limit).await
    })
}

/// A track's (base62 id) lyrics as LRC text, timed as far as Spotify times them; None when it has none. Any account
/// may ask. Blocks until done.
pub fn lyrics(dir: &Path, track: &str) -> Result<Option<String>, String> {
    let (dir, track) = (dir.to_path_buf(), track.to_owned());
    guarded(move || async move {
        let id = SpotifyId::from_base62(&track).map_err(|e| format!("Track id: {e}"))?;
        let session = session(&dir).await?;
        match session.spclient().get_lyrics(&id).await {
            Ok(reply) => Ok(serde_json::from_slice(&reply).ok().and_then(|v| lyrics::to_lrc(&v))),
            Err(e) if e.kind == librespot_core::error::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Lyrics: {e}")),
        }
    })
}

/// The link of a track's (base62 id) Canvas video, None when it has none, asked of the canvaz cache as the
/// account's own client asks. Blocks until done.
pub fn canvas(dir: &Path, track: &str) -> Result<Option<String>, String> {
    let (dir, uri) = (dir.to_path_buf(), format!("spotify:track:{track}"));
    guarded(move || async move {
        let session = session(&dir).await?;
        let mut headers = http::HeaderMap::new();
        headers.insert(http::header::CONTENT_TYPE, http::HeaderValue::from_static("application/x-protobuf"));
        headers.insert(http::header::ACCEPT, http::HeaderValue::from_static("application/protobuf"));
        let body = canvas::request(&uri);
        let method = http::Method::POST;
        match session.spclient().request(&method, canvas::PATH, Some(headers), Some(&body)).await {
            Ok(reply) => Ok(canvas::video(&reply, &uri)),
            Err(e) if e.kind == librespot_core::error::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Canvas: {e}")),
        }
    })
}

/// What Spotify knows of a song found by `artist` and `title`: its artist's genres (its tempo and key are
/// closed to apps since 2024). Asked of the Web API with the session's own token.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub genres: Vec<String>,
}

/// Looks `title` by `artist` up on Spotify: [`About`] it, or None when no song of that artist is found.
/// Blocks until done.
pub fn about(dir: &Path, artist: &str, title: &str) -> Result<Option<About>, String> {
    let (dir, artist, title) = (dir.to_path_buf(), artist.to_owned(), title.to_owned());
    guarded(move || async move {
        let session = session(&dir).await?;
        let token = session.login5().auth_token().await.map_err(|e| format!("Token: {e}"))?.access_token;
        let get = |url: String| {
            let (session, token) = (session.clone(), token.clone());
            async move {
                let req = http::Request::get(url)
                    .header("Authorization", format!("Bearer {token}"))
                    .body(bytes::Bytes::new())
                    .map_err(|e| e.to_string())?;
                let body = session.http_client().request_body(req).await.map_err(|e| e.to_string())?;
                serde_json::from_slice::<serde_json::Value>(&body).map_err(|e| e.to_string())
            }
        };
        let q: String =
            if title.is_empty() { format!("artist:{artist}") } else { format!("artist:{artist} track:{title}") }
                .bytes()
                .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
                .collect();
        let found = get(format!("https://api.spotify.com/v1/search?type=track&limit=5&q={q}")).await?;
        let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        let want = bare(&artist);
        let Some(track) = found["tracks"]["items"].as_array().into_iter().flatten().find(|t| {
            t["artists"].as_array().into_iter().flatten().any(|a| {
                let n = bare(a["name"].as_str().unwrap_or_default());
                !n.is_empty() && (want.contains(&n) || n.contains(&want))
            })
        }) else {
            return Ok(None);
        };
        let mut about = About::default();
        if let Some(id) = track["artists"][0]["id"].as_str() {
            if let Ok(a) = get(format!("https://api.spotify.com/v1/artists/{id}")).await {
                about.genres = a["genres"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|g| g.as_str().map(str::to_owned))
                    .collect();
            }
        }
        Ok(Some(about))
    })
}

/// A Web API answer with the session's own token, apart from the browse lists so the owner's open list is kept.
async fn web(session: &Session, url: String) -> Result<serde_json::Value, String> {
    let token = session.login5().auth_token().await.map_err(|e| format!("Token: {e}"))?.access_token;
    let req = http::Request::get(url)
        .header("Authorization", format!("Bearer {token}"))
        .body(bytes::Bytes::new())
        .map_err(|e| e.to_string())?;
    let body = session.http_client().request_body(req).await.map_err(|e| e.to_string())?;
    serde_json::from_slice::<serde_json::Value>(&body).map_err(|e| e.to_string())
}

/// The playlists Spotify's search finds for `query`: (id, name, owner's id). Blocks until done.
pub fn find_playlists(dir: &Path, query: &str) -> Result<Vec<(String, String, String)>, String> {
    let (dir, query) = (dir.to_path_buf(), query.to_owned());
    guarded(move || async move {
        let session = session(&dir).await?;
        let q: String = query
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        let v = web(&session, format!("https://api.spotify.com/v1/search?type=playlist&limit=10&q={q}")).await?;
        Ok(v["playlists"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let id = p["id"].as_str()?.to_owned();
                Some((
                    id,
                    p["name"].as_str().unwrap_or("").to_owned(),
                    p["owner"]["id"].as_str().unwrap_or("").to_owned(),
                ))
            })
            .collect())
    })
}

/// A playlist's first hundred songs as (artist, title, ISRC), by the Web API. Blocks until done.
pub fn playlist_rows(dir: &Path, id: &str) -> Result<Vec<(String, String, String)>, String> {
    let (dir, id) = (dir.to_path_buf(), id.to_owned());
    guarded(move || async move {
        let session = session(&dir).await?;
        let fields = "items(track(name,artists(name),external_ids(isrc)))";
        let v = web(&session, format!("https://api.spotify.com/v1/playlists/{id}/tracks?limit=100&fields={fields}"))
            .await?;
        Ok(v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                let t = &i["track"];
                Some((
                    t["artists"][0]["name"].as_str()?.to_owned(),
                    t["name"].as_str()?.to_owned(),
                    t["external_ids"]["isrc"].as_str().unwrap_or("").to_owned(),
                ))
            })
            .collect())
    })
}

/// The account's history for Flow, asked of the Web API with the session's own token and apart from the lists
/// browsed: last plays and saved tracks with their times, top tracks and artists over each term.
/// `[{"artist", "title", "isrc", "ms", "at", "how": "played" | "liked" | "top"}]`; one turned down is left out.
pub fn history(dir: &Path) -> Result<Vec<serde_json::Value>, String> {
    let dir = dir.to_path_buf();
    guarded(move || async move {
        let session = session(&dir).await?;
        let token = session.login5().auth_token().await.map_err(|e| format!("Token: {e}"))?.access_token;
        let get = |path: String| {
            let (session, token) = (session.clone(), token.clone());
            async move {
                let req = http::Request::get(format!("https://api.spotify.com/v1/me/{path}"))
                    .header("Authorization", format!("Bearer {token}"))
                    .body(bytes::Bytes::new())
                    .ok()?;
                let body = session.http_client().request_body(req).await.ok()?;
                serde_json::from_slice::<serde_json::Value>(&body).ok()
            }
        };
        let row = |t: &serde_json::Value, at: &str, how: &str| {
            let artists: Vec<&str> =
                t["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
            serde_json::json!({
                "artist": artists.join(", "),
                "title": t["name"],
                "isrc": t["external_ids"]["isrc"],
                "ms": t["duration_ms"],
                "at": at,
                "how": how,
            })
        };
        let mut out = Vec::new();
        if let Some(v) = get("player/recently-played?limit=50".into()).await {
            for i in v["items"].as_array().into_iter().flatten() {
                out.push(row(&i["track"], i["played_at"].as_str().unwrap_or_default(), "played"));
            }
        }
        if let Some(v) = get("tracks?limit=50".into()).await {
            for i in v["items"].as_array().into_iter().flatten() {
                out.push(row(&i["track"], i["added_at"].as_str().unwrap_or_default(), "liked"));
            }
        }
        for term in ["short_term", "medium_term", "long_term"] {
            if let Some(v) = get(format!("top/tracks?time_range={term}&limit=20")).await {
                out.extend(v["items"].as_array().into_iter().flatten().map(|t| row(t, "", "top")));
            }
            if let Some(v) = get(format!("top/artists?time_range={term}&limit=20")).await {
                for a in v["items"].as_array().into_iter().flatten() {
                    out.push(serde_json::json!({ "artist": a["name"], "title": "", "at": "", "how": "top" }));
                }
            }
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_queries() {
        assert_eq!(query_value("code=AQ%2Bx_y&state=s1", "code").as_deref(), Some("AQ+x_y"));
        assert_eq!(query_value("state=s1", "code"), None);
        assert_eq!(percent_decode("a%zz%4"), "a%zz%4");
        assert_eq!(percent_decode("a+b%20c"), "a b c");
    }

    #[test]
    fn work_gets_a_large_stack_and_panics_become_errors() {
        // 2 MiB on the stack, held more than once in an unoptimised build: over a pool thread's 1 MiB
        let sum = guarded(|| async {
            let big = std::hint::black_box([1u8; 2 * 1024 * 1024]);
            Ok(big.iter().map(|&b| b as usize).sum::<usize>())
        });
        assert_eq!(sum, Ok(2 * 1024 * 1024));
        let panicked: Result<(), String> = guarded(|| async { panic!("boom") });
        assert_eq!(panicked, Err("Spotify: internal error".to_owned()));
    }

    /// Needs the network: Spotify must answer a made-up login code itself, which takes a working TLS link.
    #[test]
    #[ignore = "talks to accounts.spotify.com"]
    fn spotify_answers_over_tls() {
        let form = [("grant_type", "authorization_code"), ("code", "none"), ("client_id", WEB_CLIENT_ID)];
        let answer = runtime().block_on(token_request(&form));
        let said = format!("{answer:?}");
        assert!(said.contains("StatusCode(400)"), "{said}");
    }

    #[test]
    fn tells_network_errors() {
        assert!(is_network_error(
            "Spotify login: Unknown error {failed to lookup address information: No address associated with hostname}"
        ));
        assert!(is_network_error("Spotify login: Service unavailable { client error (Connect) }"));
        assert!(!is_network_error("Error { kind: InvalidArgument, error: StatusCode(400) }"));
        assert!(!is_network_error("Spotify login: Bad connection ID"));
        assert!(!is_network_error("Spotify token: Service unavailable { MercuryResponse status_code: 403 }"));
        assert!(!is_network_error("Spotify login: Permission denied { Login failed with reason: Bad credentials }"));
    }

    #[test]
    fn encodes_forms() {
        assert_eq!(
            form_encode(&[("redirect_uri", "http://127.0.0.1:5588/login"), ("s", "a b")]),
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A5588%2Flogin&s=a%20b"
        );
    }
}
