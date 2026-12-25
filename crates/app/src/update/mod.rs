//! Updates: the nightly build and this device's model parts, each put in as it allows (models at the next song,
//! runtimes and an AppImage on the next start, a build by installing it). Looks at launch and at most every six
//! hours, asking only whether anything changed; downloads resume, are sha256-checked and land by a rename.

mod adb;
mod helper;
pub mod keep;
mod pair;
pub mod pick;
mod silent;

use pick::{How, Tier};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const RELEASE: &str = "https://api.github.com/repos/winnerspiros/djsugar/releases/tags/nightly";
pub const PAGE: &str = "https://github.com/winnerspiros/djsugar/releases/tag/nightly";

/// The commit this build was made from (CI's), and its short form for the About page.
pub const COMMIT: Option<&str> = option_env!("GITHUB_SHA");

pub fn build() -> &'static str {
    COMMIT.map_or("own build", |c| &c[..c.len().min(7)])
}

/// Where an update stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Found, not fetched: a tap or the next auto update brings it.
    Found,
    /// Bytes so far, of all (0 while unknown).
    Getting(u64, u64),
    /// Fetched and checked: waits for its restart or install.
    Ready,
    /// In, nothing more to do.
    Done,
    /// Held back, and why (heat, battery).
    Waiting(&'static str),
    Failed(String),
    /// Fetched but would not load: the one before it is back, and this one is never fetched again.
    Back(String),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub tier: Tier,
    pub size: u64,
    pub notes: Vec<String>,
    pub stage: Stage,
    /// For a build: its file's link, sha256 and name.
    pub file: Option<(String, String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub checked: Option<u64>,
    pub looking: bool,
    pub error: Option<String>,
    pub items: Vec<Item>,
}

static STATUS: Mutex<Status> = Mutex::new(Status { checked: None, looking: false, error: None, items: Vec::new() });
static AUTO: AtomicBool = AtomicBool::new(true);
static MODELS: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
/// The parts put back to their previous generation this run, each with why, for a card of their own.
static BACK: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn status() -> std::sync::MutexGuard<'static, Status> {
    STATUS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the About page shows.
pub fn now() -> Status {
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let t = secs();
    if t > SEEN.swap(t, Ordering::Relaxed) + 1
        && let Some(said) = install_said()
    {
        let mut s = status();
        s.items.iter_mut().filter(|i| i.file.is_some()).for_each(|i| i.stage = Stage::Failed(said.clone()));
    }
    let mut st = status().clone();
    if st.items.iter().any(|i| i.file.is_some())
        && let Some(note) = helper_note()
    {
        let more = silent::more_ways();
        for i in st.items.iter_mut().filter(|i| i.file.is_some()) {
            i.notes.insert(0, note.clone());
            if let Some(m) = &more {
                i.notes.insert(1, m.clone());
            }
        }
    }
    st
}

/// Whether something waits for the app to open again: shown in Help too.
pub fn restart_waits() -> bool {
    status().items.iter().any(|i| i.tier == Tier::Restart && i.stage == Stage::Ready)
}

fn secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn folder() -> Option<PathBuf> {
    let d = crate::store::dir()?.join("updates");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// The settings that steer updates: auto update, and whether models are used at all.
pub fn prefs(auto: bool, models: bool, quiet: bool) {
    AUTO.store(auto, Ordering::Relaxed);
    MODELS.store(models, Ordering::Relaxed);
    silent::wanted(quiet);
}

/// Starts the looks by themselves: the first a while after launch, so it takes nothing from it.
pub fn start() {
    djsugar_infer::guard::report_to(loaded);
    for dir in model_dirs() {
        for name in djsugar_infer::guard::left_behind(&dir) {
            let mut back = keep::outcome(&dir, &name, false);
            for lib in keep::fresh_runtimes(&dir) {
                back.extend(keep::outcome(&dir, &lib.file_name().unwrap_or_default().to_string_lossy(), false));
            }
            put_back(&back, &format!("the app closed while {name} loaded"));
        }
    }
    if let Some(d) = folder() {
        let last = std::fs::read_to_string(d.join("checked")).ok().and_then(|t| t.trim().parse().ok());
        status().checked = last;
        if keep::launch(&d.join("starts")) > 2 {
            undo_restart_tier();
        }
    }
    if cfg!(target_os = "android") {
        std::thread::spawn(silent::watch);
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(STARTED));
        started();
        std::thread::sleep(std::time::Duration::from_secs(40 - STARTED));
        loop {
            let last = status().checked;
            // A look that panics leaves the looks after it going, the app open for days or not.
            if AUTO.load(Ordering::Relaxed)
                && pick::due(secs(), last, false)
                && std::panic::catch_unwind(|| look(false)).is_err()
            {
                BUSY.store(false, Ordering::Release);
                status().looking = false;
            }
            std::thread::sleep(std::time::Duration::from_secs(20 * 60));
        }
    });
}

/// Seconds after launch that count it as a start that worked.
const STARTED: u64 = 15;

/// The folders model parts are kept in.
fn model_dirs() -> Vec<PathBuf> {
    let Some(root) = djsugar_engine::cache::models_dir() else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = ["xplat", "apple"].iter().map(|d| root.join(d)).collect();
    if let Ok(read) = std::fs::read_dir(&root) {
        dirs.extend(
            read.flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("npu-"))),
        );
    }
    dirs.retain(|d| d.is_dir());
    dirs
}

/// Each model's load, told by the loader: a fresh part that fails twice, or once the app died in, is put back.
fn loaded(dir: &std::path::Path, name: &str, got: Result<(), &str>) {
    static FAILS: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());
    let mut fails = FAILS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = (dir.to_owned(), name.to_owned());
    match got {
        Ok(()) => {
            fails.retain(|k| *k != key);
            keep::outcome(dir, name, true);
        }
        Err(why) if fails.contains(&key) => {
            fails.retain(|k| *k != key);
            put_back(&keep::outcome(dir, name, false), why);
        }
        Err(_) => fails.push(key),
    }
}

/// Logs the parts put back and shows them on the About page.
fn put_back(files: &[String], why: &str) {
    if files.is_empty() {
        return;
    }
    let what = files.join(", ");
    crate::log::note(&format!(
        "update: {what} did not load ({why}); the one before is back, this one never comes again"
    ));
    BACK.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((what, why.to_owned()));
    let card = back_items();
    let mut s = status();
    s.items.retain(|i| !matches!(i.stage, Stage::Back(_)));
    s.items.extend(card);
}

fn back_items() -> Vec<Item> {
    let back = BACK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    back.iter()
        .map(|(what, why)| Item {
            name: "Kept the models before".into(),
            tier: Tier::Live,
            size: 0,
            notes: vec![what.clone()],
            stage: Stage::Back(why.clone()),
            file: None,
        })
        .collect()
}

/// Two starts in a row died before [`STARTED`]: what came with the last restart goes back.
fn undo_restart_tier() {
    for dir in model_dirs() {
        for lib in keep::fresh_runtimes(&dir) {
            let back = keep::outcome(&dir, &lib.file_name().unwrap_or_default().to_string_lossy(), false);
            put_back(&back, "the app did not start twice after it came");
        }
    }
    if let Some(at) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
        let old = at.with_extension("old");
        if old.exists() && std::fs::rename(&old, &at).is_ok() {
            if let (Some(d), Some(sha)) = (folder(), std::fs::read_to_string(at.with_extension("sha256")).ok()) {
                let mut list = std::fs::read_to_string(d.join("rejected.txt")).unwrap_or_default();
                list += &format!("{}\n", sha.trim());
                let _ = std::fs::write(d.join("rejected.txt"), list);
            }
            put_back(&["the AppImage".to_owned()], "the new build did not start twice");
        }
    }
    if let Some(d) = folder() {
        let _ = std::fs::remove_file(d.join("starts"));
    }
}

/// This start worked: the runtimes and AppImage that came with it are kept, the old AppImage goes.
fn started() {
    if let Some(d) = folder() {
        let _ = std::fs::remove_file(d.join("starts"));
    }
    for dir in model_dirs() {
        for lib in keep::fresh_runtimes(&dir) {
            keep::outcome(&dir, &lib.file_name().unwrap_or_default().to_string_lossy(), true);
        }
    }
    if let Some(at) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
        let _ = std::fs::remove_file(at.with_extension("old"));
        let _ = std::fs::remove_file(at.with_extension("sha256"));
    }
}

/// Looks for updates now, on a thread of its own.
pub fn check() {
    std::thread::spawn(|| look(true));
}

fn look(asked: bool) {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    status().looking = true;
    let mut items = Vec::new();
    let mut error = None;
    match release() {
        Ok(r) => items.extend(build_item(&r)),
        Err(e) => error = Some(e),
    }
    if MODELS.load(Ordering::Relaxed) {
        items.extend(model_items());
    }
    let now = secs();
    {
        let mut s = status();
        // A build being fetched or fetched stays so; one installed is gone from the release's answer.
        for i in items.iter_mut().filter(|i| i.file.is_some() && matches!(i.stage, Stage::Found)) {
            if let Some(old) = s.items.iter().find(|o| o.name == i.name && o.tier == i.tier) {
                i.stage = old.stage.clone();
            }
        }
        items.extend(back_items());
        s.items = items;
        s.error = error;
        s.checked = Some(now);
        s.looking = false;
    }
    if let Some(d) = folder() {
        let _ = std::fs::write(d.join("checked"), now.to_string());
    }
    if AUTO.load(Ordering::Relaxed) || asked {
        fetch_all(asked);
    }
    BUSY.store(false, Ordering::Release);
}

/// The nightly as the app needs it, from its `djsugar-update.json` or GitHub's API.
#[derive(Clone, Debug, Default)]
struct Release {
    commit: String,
    /// The commit's time, ISO 8601, where known.
    date: Option<String>,
    notes: Vec<String>,
    /// Each file: name, link, size, sha256.
    assets: Vec<(String, String, u64, String)>,
}

const JSON: &str = "https://github.com/winnerspiros/djsugar/releases/download/nightly/djsugar-update.json";
const DOWNLOAD: &str = "https://github.com/winnerspiros/djsugar/releases/download/nightly";
/// This build's commit time, set by CI, so an older nightly is never put over it.
const COMMIT_DATE: Option<&str> = option_env!("DJSUGAR_COMMIT_DATE");

/// The release's `djsugar-update.json`, from the download servers that count no limit; GitHub's API when it is
/// missing or not what it should be (a sign-in page on a hotel network), and that only once GitHub allows.
fn release() -> Result<Release, String> {
    match cached(JSON, "update.json", &[("User-Agent", "djsugar")], from_json) {
        Ok(r) => return Ok(r),
        Err(e) => crate::log::note(&format!("update: the update list: {e}; asking GitHub's API")),
    }
    let dir = folder().ok_or("no folder")?;
    let wait: u64 = std::fs::read_to_string(dir.join("api.wait")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    if secs() < wait {
        return Err("GitHub asked to wait; looks again later".into());
    }
    let headers = [("Accept", "application/vnd.github+json"), ("User-Agent", "djsugar")];
    let got = cached(RELEASE, "release.json", &headers, from_api);
    if let Some((after, reset)) = sugar_net::http::limited() {
        let _ = std::fs::write(dir.join("api.wait"), pick::wait_until(secs(), after, reset).to_string());
    }
    got.map_err(|e| format!("Could not reach GitHub ({e})"))
}

/// `url`'s answer, kept in `file` with its ETag so an unchanged one costs a 304; an answer `parse` cannot read is
/// never kept, so a page a network puts in its place does not stay.
fn cached(
    url: &str,
    file: &str,
    headers: &[(&str, &str)],
    parse: fn(&str) -> Option<Release>,
) -> Result<Release, String> {
    let dir = folder().ok_or("no folder")?;
    let (body_at, tag_at) = (dir.join(file), dir.join(format!("{file}.etag")));
    let kept = std::fs::read_to_string(&body_at).ok().filter(|b| parse(b).is_some());
    let tag = std::fs::read_to_string(&tag_at).ok().filter(|_| kept.is_some());
    match sugar_net::http::get_if(url, tag.as_deref(), headers).map_err(|e| e.to_string())? {
        None => kept.as_deref().and_then(parse).ok_or_else(|| "nothing kept".to_owned()),
        Some((body, tag)) => {
            let r = parse(&body).ok_or("an odd answer")?;
            let _ = std::fs::write(&body_at, &body);
            let _ = std::fs::write(&tag_at, tag.unwrap_or_default());
            Ok(r)
        }
    }
}

/// Forgets the answers kept, so the next look reads the release anew.
fn forget_release() {
    if let Some(d) = folder() {
        for f in ["update.json", "update.json.etag", "release.json", "release.json.etag"] {
            let _ = std::fs::remove_file(d.join(f));
        }
    }
}

fn sha_ok(sha: &str) -> bool {
    sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn from_json(body: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let commit = v["commit"].as_str().filter(|c| c.len() >= 7)?.to_owned();
    let mut assets = Vec::new();
    for f in v["files"].as_array()? {
        let (name, sha) = (f["name"].as_str()?, f["sha256"].as_str()?);
        if name.contains('/') || !sha_ok(sha) {
            return None;
        }
        assets.push((name.to_owned(), format!("{DOWNLOAD}/{name}"), f["size"].as_u64()?, sha.to_owned()));
    }
    let date = v["date"].as_str().map(str::to_owned);
    Some(Release { commit, date, notes: pick::changes(v["notes"].as_str().unwrap_or(""), 4), assets })
}

fn from_api(body: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let commit = v["target_commitish"].as_str().filter(|c| c.len() >= 7)?.to_owned();
    let assets = v["assets"].as_array()?.iter().filter_map(|a| {
        let sha = a["digest"].as_str()?.trim_start_matches("sha256:");
        let url = a["browser_download_url"].as_str()?;
        Some((a["name"].as_str()?.to_owned(), url.to_owned(), a["size"].as_u64()?, sha.to_owned()))
    });
    // The API gives no commit time: a release's own would let an older commit published later through.
    Some(Release {
        commit,
        date: None,
        notes: pick::changes(v["body"].as_str().unwrap_or(""), 4),
        assets: assets.collect(),
    })
}

/// The ABIs this Android device runs, its own first (Build.SUPPORTED_ABIS, as the system property lists them).
fn abis() -> Vec<String> {
    if !cfg!(target_os = "android") {
        return Vec::new();
    }
    let out = std::process::Command::new("getprop").arg("ro.product.cpu.abilist").output();
    let list = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    list.trim().split(',').filter(|a| !a.is_empty()).map(str::to_owned).collect()
}

/// The nightly build as an item, when it is a later one than this; stages left of other builds are cleared.
fn build_item(r: &Release) -> Option<Item> {
    let worth = pick::worth(COMMIT, COMMIT_DATE, &r.commit, r.date.as_deref());
    let names: Vec<&str> = r.assets.iter().map(|a| a.0.as_str()).collect();
    let abis = abis();
    let abis: Vec<&str> = abis.iter().map(String::as_str).collect();
    let found = pick::asset(std::env::consts::OS, std::env::consts::ARCH, &abis, &names);
    let how = way(found.is_some());
    let takes = matches!(how, How::Run | How::Apk | How::Swap | How::Image);
    let mine = found.filter(|_| worth && takes).map(|i| &r.assets[i]);
    clean(mine.map(|a| stage_name(&a.0, &a.3)).as_deref());
    if !worth {
        return None;
    }
    let short = &r.commit[..r.commit.len().min(7)];
    let mut item = Item {
        name: format!("DJ Sugar {short}"),
        tier: pick::build_tier(how),
        size: 0,
        notes: r.notes.clone(),
        stage: Stage::Found,
        file: None,
    };
    let Some((name, url, size, sha)) = mine else { return Some(item) };
    item.size = *size;
    if folder().is_some_and(|d| keep::rejected(&d, sha)) {
        item.stage = Stage::Back("it did not start here; the next build is waited for".into());
        return Some(item);
    }
    item.file = Some((url.clone(), sha.clone(), name.clone()));
    if staged(name, sha).is_some_and(|p| p.exists()) {
        item.stage = install_said().map_or(Stage::Ready, Stage::Failed);
    }
    let swapped = std::env::var_os("APPIMAGE").map(|a| PathBuf::from(a).with_extension("sha256"));
    if swapped.and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|h| h.trim() == sha) {
        item.stage = Stage::Ready;
    }
    Some(item)
}

/// What the last install said when it did not go in: Android's package installer, or a Windows installer's exit.
fn install_said() -> Option<String> {
    let d = folder()?;
    for (file, said) in
        [("install.result", pick::android_said as fn(i32) -> Option<String>), ("installer.exit", pick::installer_said)]
    {
        let Ok(text) = std::fs::read_to_string(d.join(file)) else { continue };
        let _ = std::fs::remove_file(d.join(file));
        let code = text.trim().parse().unwrap_or(1);
        let msg = said(code);
        if let Some(m) = &msg {
            crate::log::note(&format!("update: the install did not go in ({code}): {m}"));
        }
        return msg;
    }
    None
}

/// Removes every staged build and download but `keep`'s: those of older nightlies, of a build since installed by
/// hand, of a release replaced while it came.
fn clean(keep: Option<&str>) {
    let Some(d) = folder() else { return };
    let Ok(read) = std::fs::read_dir(&d) else { return };
    for e in read.flatten() {
        if pick::stale(&e.file_name().to_string_lossy(), keep) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// How this copy takes a new build.
pub fn way(found: bool) -> How {
    let appimage = std::env::var_os("APPIMAGE").is_some();
    pick::how(std::env::consts::OS, appimage, manager(), found)
}

/// The package manager this copy came from, if one did, and its command: it, not the app, updates it.
fn manager() -> Option<(&'static str, &'static str)> {
    let exe = std::env::current_exe().ok()?;
    let (flatpak, snap) = (std::env::var_os("FLATPAK_ID").is_some(), std::env::var_os("SNAP").is_some());
    let has = |p: &str| std::path::Path::new(p).exists();
    pick::manager(std::env::consts::OS, &exe.to_string_lossy(), flatpak, snap, &has)
}

/// The model parts listed anew for this device, as one item for the weights and one for the runtimes.
fn model_items() -> Vec<Item> {
    let Some(parts) = crate::models::pending() else { return Vec::new() };
    let mut out = Vec::new();
    for tier in [Tier::Live, Tier::Restart] {
        let mine: Vec<&(String, u64)> = parts.iter().filter(|p| pick::part_tier(&p.0) == tier).collect();
        if mine.is_empty() {
            continue;
        }
        let name = if tier == Tier::Live { "Models" } else { "Model runtime" };
        out.push(Item {
            name: name.into(),
            tier,
            size: mine.iter().map(|p| p.1).sum(),
            notes: vec![mine.iter().map(|p| p.0.as_str()).take(4).collect::<Vec<_>>().join(", ")],
            stage: Stage::Found,
            file: None,
        });
    }
    out
}

/// Whether the device is hot, or on battery and low: big downloads wait.
fn strained() -> (bool, bool) {
    let hot = djsugar_engine::background::heat_felt() >= 3;
    let low = if cfg!(target_os = "android") {
        let read =
            |f: &str| std::fs::read_to_string(format!("/sys/class/power_supply/battery/{f}")).unwrap_or_default();
        let level: u32 = read("capacity").trim().parse().unwrap_or(100);
        level < 20 && !read("status").starts_with("Charging")
    } else {
        false
    };
    (hot, low)
}

/// Fetches what may come now: everything found when `asked`, else what auto update allows.
fn fetch_all(asked: bool) {
    static FETCHING: AtomicBool = AtomicBool::new(false);
    if FETCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    if hold() {
        fetch_each(asked);
        let_go();
    } else {
        crate::log::note("update: another copy of the app is fetching; this one only shows");
    }
    FETCHING.store(false, Ordering::Release);
}

fn fetch_each(asked: bool) {
    let (hot, low) = strained();
    let items = status().items.clone();
    let mut models = false;
    for (k, item) in items.iter().enumerate() {
        if !matches!(item.stage, Stage::Found | Stage::Waiting(_) | Stage::Failed(_)) {
            continue;
        }
        if let Err(why) = pick::may_fetch(item.size, hot && !asked, low && !asked) {
            set(k, Stage::Waiting(why));
            continue;
        }
        if item.file.is_some() {
            set(k, fetch_build(k, item));
        } else {
            models = true;
        }
    }
    if models {
        fetch_models();
    }
}

fn set(k: usize, stage: Stage) {
    if let Some(i) = status().items.get_mut(k) {
        i.stage = stage;
    }
}

/// A build's file as staged: its sha256 leads its name, so a nightly replaced under the same name never resumes
/// into the old one's bytes.
fn stage_name(name: &str, sha: &str) -> String {
    format!("{}-{name}", &sha[..sha.len().min(12)])
}

/// Where a build's file is kept once fetched.
fn staged(name: &str, sha: &str) -> Option<PathBuf> {
    folder().map(|d| d.join(stage_name(name, sha)))
}

/// The free bytes where `dir` lies, as the system's own tool reports them; None where it cannot tell.
fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    if cfg!(windows) {
        let line = format!("(Get-Item -LiteralPath '{}').PSDrive.Free", dir.display().to_string().replace('\'', "''"));
        let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &line]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    } else {
        let out = std::process::Command::new("df").arg("-Pk").arg(dir).output().ok()?;
        pick::df_free(&String::from_utf8_lossy(&out.stdout))
    }
}

/// Whether this copy of the app holds the updates folder: one of several open at once downloads, the others show.
/// A hold left by a copy that died lapses after two hours.
fn hold() -> bool {
    let Some(at) = folder().map(|d| d.join("lock")) else { return true };
    let me = std::process::id().to_string();
    let fresh = std::fs::metadata(&at).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if fresh.is_some_and(|e| e.as_secs() < 2 * 3600) && std::fs::read_to_string(&at).is_ok_and(|p| p.trim() != me) {
        return false;
    }
    std::fs::write(&at, me).is_ok()
}

fn let_go() {
    if let Some(at) = folder().map(|d| d.join("lock"))
        && std::fs::read_to_string(&at).is_ok_and(|p| p.trim() == std::process::id().to_string())
    {
        let _ = std::fs::remove_file(at);
    }
}

/// Downloads a build's file, resuming one broken off (in this run or an earlier), checks its sha256 and puts it in
/// place by a rename; an AppImage then goes over the running one's file, which the next start runs.
fn fetch_build(k: usize, item: &Item) -> Stage {
    let Some((url, sha, name)) = &item.file else { return Stage::Found };
    let Some(to) = staged(name, sha) else { return Stage::Failed("no folder".into()) };
    if to.exists() {
        return if let Stage::Failed(_) = item.stage { item.stage.clone() } else { Stage::Ready };
    }
    let part = PathBuf::from(format!("{}.part", to.display()));
    let had = std::fs::metadata(&part).map_or(0, |m| m.len());
    let dir = to.parent().map(std::path::Path::to_owned).unwrap_or_default();
    if !pick::room(free_bytes(&dir).map(|f| f + had), item.size) {
        let _ = std::fs::remove_file(&part);
        return Stage::Failed(format!("Needs {} free to come", pick::size(item.size * 2)));
    }
    let got = sugar_net::http::resume(url, &part, &|d, a| {
        set(k, Stage::Getting(d, a));
        true
    });
    match got {
        Err(sugar_net::Error::Status(404 | 410)) => {
            // The nightly was published anew while this came: its list is read again at the next look.
            let _ = std::fs::remove_file(&part);
            forget_release();
            status().checked = None;
            return Stage::Failed("The nightly changed while it came; looks again soon".into());
        }
        Err(e) => return Stage::Failed(format!("{e}; goes on from here next time")),
        Ok(_) => {}
    }
    if sugar_net::http::sha256(&part).ok().as_deref() != Some(sha.as_str()) {
        // A sign-in page or a cut answer in its place: thrown away, fetched again at the next look, not now.
        let _ = std::fs::remove_file(&part);
        return Stage::Failed("came damaged (a network's sign-in page?); tries again later".into());
    }
    if std::fs::rename(&part, &to).is_err() {
        let _ = std::fs::remove_file(&part);
        return Stage::Failed("could not be kept".into());
    }
    if way(true) == How::Swap {
        return swap_appimage(&to, sha);
    }
    Stage::Ready
}

/// Writes the new AppImage beside the running one and renames it over: the running copy goes on from its open
/// file, the next start runs the new.
fn swap_appimage(new: &std::path::Path, sha: &str) -> Stage {
    let Some(at) = std::env::var_os("APPIMAGE").map(PathBuf::from) else { return Stage::Failed("no AppImage".into()) };
    let beside = at.with_extension("new");
    let put = std::fs::copy(new, &beside).and_then(|_| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o755))?;
        }
        // The running one is kept until the new one has started once, to go back to if it does not.
        std::fs::rename(&at, at.with_extension("old"))?;
        std::fs::write(at.with_extension("sha256"), sha)?;
        std::fs::rename(&beside, &at)
    });
    match put {
        Ok(()) => {
            let _ = std::fs::remove_file(new);
            Stage::Ready
        }
        Err(e) => {
            let _ = std::fs::remove_file(&beside);
            if !at.exists() {
                let _ = std::fs::rename(at.with_extension("old"), &at);
            }
            Stage::Failed(format!("not written: {e}"))
        }
    }
}

/// Fetches the model parts anew (each checked by its listed sha256), with the bar of the download under way;
/// weights are in once whole, a runtime on the next start.
fn fetch_models() {
    crate::models::refresh();
    while crate::models::fetching() {
        if let Some((_, done, all)) = crate::models::getting() {
            let mut s = status();
            s.items
                .iter_mut()
                .filter(|i| i.file.is_none() && i.tier != Tier::Reinstall && !matches!(i.stage, Stage::Back(_)))
                .for_each(|i| i.stage = Stage::Getting(done, all));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let left = crate::models::pending().unwrap_or_default();
    let mut s = status();
    for i in s
        .items
        .iter_mut()
        .filter(|i| i.file.is_none() && i.tier != Tier::Reinstall && !matches!(i.stage, Stage::Back(_)))
    {
        let still = left.iter().any(|p| pick::part_tier(&p.0) == i.tier);
        i.stage = match (still, i.tier) {
            (true, _) => Stage::Failed("not all parts came; tries again later".into()),
            (false, Tier::Live) => Stage::Done,
            (false, _) => Stage::Ready,
        };
    }
}

/// Fetches what was found, heat or battery aside, as a tap asks.
pub fn fetch_now() {
    std::thread::spawn(|| fetch_all(true));
}

/// When music or a recording last went on, and whether one goes on now and the app is in front.
#[cfg(target_os = "android")]
static QUIET_FROM: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(target_os = "android")]
static TRIED: AtomicBool = AtomicBool::new(false);

/// Told each turn of the Android loop: a fetched build goes in by itself once nothing would be cut off.
#[cfg(target_os = "android")]
pub fn idle(busy: bool, fore: bool) {
    static LOOKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let t = secs();
    if busy || QUIET_FROM.load(Ordering::Relaxed) == 0 {
        QUIET_FROM.store(t, Ordering::Relaxed);
    }
    if !cfg!(target_os = "android") || t < LOOKED.load(Ordering::Relaxed) + 30 || TRIED.load(Ordering::Relaxed) {
        return;
    }
    LOOKED.store(t, Ordering::Relaxed);
    let quiet = t.saturating_sub(QUIET_FROM.load(Ordering::Relaxed));
    if !pick::may_install(AUTO.load(Ordering::Relaxed), busy, fore, quiet) {
        return;
    }
    let ready = status().items.iter().find(|i| i.file.is_some() && i.stage == Stage::Ready).cloned();
    let Some(path) = ready.and_then(|i| i.file.and_then(|f| staged(&f.2, &f.1))).filter(|p| p.exists()) else {
        return;
    };
    TRIED.store(true, Ordering::Relaxed);
    crate::log::note(&format!("update: installing by itself (in front: {fore}, quiet {quiet}s)"));
    if helper_up() {
        crate::log::note("update: installing by the install helper");
        return helper_install(path);
    }
    let file = path.to_string_lossy().into_owned();
    android::broadcast(&[("apk", file.as_str()), ("fore", if fore { "1" } else { "0" })]);
}

/// The helper's token, when the app has its folder.
fn helper_token() -> Option<String> {
    folder().and_then(|d| helper::token(&d))
}

/// Whether the install helper answered at the last look of [`silent::watch`].
fn helper_up() -> bool {
    silent::up()
}

/// The card's line about silent updates while they are not on: what is going on, or what is needed.
fn helper_note() -> Option<String> {
    if !cfg!(target_os = "android") {
        return None;
    }
    silent::note()
}

/// Puts the APK in through the helper, on a thread: checked first to be DJ Sugar and newer than this one.
fn helper_install(path: PathBuf) {
    std::thread::spawn(move || {
        let file = path.to_string_lossy().into_owned();
        let said = match (android::archive(&file), helper_token()) {
            (Some((_, _, false)), _) => Err("signed by another key than the app; not installed".into()),
            (Some((name, code, true)), Some(token)) if name == "app.djsugar" => helper::install(&token, &path, code),
            _ => Err("the downloaded build is not DJ Sugar or could not be read".into()),
        };
        if let Err(why) = said {
            crate::log::note(&format!("update: the install helper did not install: {why}"));
            if let Some(d) = folder() {
                let _ = std::fs::write(d.join("install.result"), "-106");
            }
        }
    });
}

/// Puts in the build: false when it is not fetched yet (it is then fetched, and a second tap installs it).
pub fn install() -> bool {
    let item = status().items.iter().find(|i| i.file.is_some()).cloned();
    let how = way(item.as_ref().is_some_and(|i| i.file.is_some()));
    let Some(item) = item.filter(|_| matches!(how, How::Run | How::Apk | How::Image)) else {
        crate::open::open(PAGE);
        return false;
    };
    let Some(path) = item.file.as_ref().and_then(|f| staged(&f.2, &f.1)).filter(|p| p.exists()) else {
        std::thread::spawn(|| fetch_all(true));
        return false;
    };
    let file = path.to_string_lossy().into_owned();
    match how {
        How::Apk if helper_up() => {
            helper_install(path);
            true
        }
        How::Apk => android::activity(&[("apk", file.as_str())]),
        How::Run => run_installer(&path),
        _ => crate::open::open(&file),
    }
}

/// Runs a Windows installer through the shell, which writes its exit code where the next start reads it; Err
/// (the app stays open) when it cannot be run.
#[cfg(windows)]
fn run_installer(path: &std::path::Path) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(exit) = folder().map(|d| d.join("installer.exit")) else { return false };
    let line = format!("/v:on /c \"\"{}\" & echo !errorlevel!> \"{}\"\"", path.display(), exit.display());
    let ran = std::process::Command::new("cmd").raw_arg(line).spawn();
    if let Err(e) = &ran {
        crate::log::note(&format!("update: the installer would not run: {e}"));
    }
    ran.is_ok()
}

#[cfg(not(windows))]
fn run_installer(path: &std::path::Path) -> bool {
    std::process::Command::new(path).spawn().is_ok()
}

/// Whether the app closes for its new build to go in: a Windows installer and a Mac's disk image want it gone;
/// Android's installer ends it itself.
pub fn closes_to_install() -> bool {
    matches!(way(true), How::Run | How::Image)
}

/// Opens the app again once this one has closed: the caller quits it right after.
pub fn relaunch() -> bool {
    if cfg!(target_os = "android") {
        return android::activity(&[("restart", "1")]);
    }
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = std::env::var_os("APPIMAGE").map_or(exe, PathBuf::from);
    if cfg!(windows) {
        let line = format!("timeout /t 2 /nobreak >nul & start \"\" \"{}\"", exe.display());
        std::process::Command::new("cmd").args(["/c", &line]).spawn().is_ok()
    } else {
        let script = "sleep 2; exec \"$0\"";
        std::process::Command::new("sh").arg("-c").arg(script).arg(&exe).spawn().is_ok()
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};

    /// Runs `f` with the activity, on this thread attached to the VM.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    fn with<R>(f: impl FnOnce(&mut jni::Env<'_>, &JObject<'_>) -> jni::errors::Result<R>) -> Option<R> {
        let app = crate::android::app()?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<R> {
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            let r = f(env, &activity);
            if r.is_err() {
                env.exception_clear();
            }
            r
        })
        .ok()
    }

    /// The package name and versionCode of the APK at `path`, read by Android's package manager, and whether
    /// its signers are all among this app's own (its signing history, so a rotated key still counts).
    pub fn archive(path: &str) -> Option<(String, u64, bool)> {
        const SIGNING: i32 = 0x0800_0000;
        with(|env, activity| {
            let pm = env
                .call_method(
                    activity,
                    jni_str!("getPackageManager"),
                    jni_sig!("()Landroid/content/pm/PackageManager;"),
                    &[],
                )?
                .l()?;
            let path = env.new_string(path)?;
            let info = env
                .call_method(
                    &pm,
                    jni_str!("getPackageArchiveInfo"),
                    jni_sig!("(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;"),
                    &[JValue::Object(&path), JValue::Int(SIGNING)],
                )?
                .l()?;
            if info.is_null() {
                return Ok(None);
            }
            let code = env.call_method(&info, jni_str!("getLongVersionCode"), jni_sig!("()J"), &[])?.j()?;
            let name = env.get_field(&info, jni_str!("packageName"), jni_sig!("Ljava/lang/String;"))?.l()?;
            let name = env.cast_local::<jni::objects::JString>(name)?.try_to_string(env)?;
            let me =
                env.call_method(activity, jni_str!("getPackageName"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
            let mine = env
                .call_method(
                    &pm,
                    jni_str!("getPackageInfo"),
                    jni_sig!("(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;"),
                    &[JValue::Object(&me), JValue::Int(SIGNING)],
                )?
                .l()?;
            let theirs = signers(env, &info, true)?;
            let ours = signers(env, &mine, false)?;
            let empty = env.call_method(&theirs, jni_str!("isEmpty"), jni_sig!("()Z"), &[])?.z()?;
            let within = env
                .call_method(
                    &ours,
                    jni_str!("containsAll"),
                    jni_sig!("(Ljava/util/Collection;)Z"),
                    &[JValue::Object(&theirs)],
                )?
                .z()?;
            Ok(Some((name, code as u64, within && !empty)))
        })
        .flatten()
    }

    /// The signers of a `PackageInfo` as a `List`: the APK's own, or the installed app's whole history.
    fn signers<'l>(env: &mut jni::Env<'l>, of: &JObject<'_>, apk: bool) -> jni::errors::Result<JObject<'l>> {
        let si = env.get_field(of, jni_str!("signingInfo"), jni_sig!("Landroid/content/pm/SigningInfo;"))?.l()?;
        let get = if apk { jni_str!("getApkContentsSigners") } else { jni_str!("getSigningCertificateHistory") };
        let arr = env.call_method(&si, get, jni_sig!("()[Landroid/content/pm/Signature;"), &[])?.l()?;
        env.call_static_method(
            jni_str!("java/util/Arrays"),
            jni_str!("asList"),
            jni_sig!("([Ljava/lang/Object;)Ljava/util/List;"),
            &[JValue::Object(&arr)],
        )?
        .l()
    }

    /// Whether USB debugging is on: Samsung Auto Blocker's maximum setting turns it off, and with it adb.
    pub fn adb_on() -> bool {
        with(|env, activity| {
            let cr = env
                .call_method(
                    activity,
                    jni_str!("getContentResolver"),
                    jni_sig!("()Landroid/content/ContentResolver;"),
                    &[],
                )?
                .l()?;
            let key = env.new_string("adb_enabled")?;
            env.call_static_method(
                jni_str!("android/provider/Settings$Global"),
                jni_str!("getInt"),
                jni_sig!("(Landroid/content/ContentResolver;Ljava/lang/String;I)I"),
                &[JValue::Object(&cr), JValue::Object(&key), JValue::Int(0)],
            )?
            .i()
        })
        .is_some_and(|on| on != 0)
    }

    /// Starts the app's `Update` activity with `extras`.
    pub fn activity(extras: &[(&str, &str)]) -> bool {
        send("app.djsugar.Update", None, extras)
    }

    /// Tells the app's `Installed` receiver to do `action` (the platform's part of silent updates).
    pub fn tell(action: &str, extras: &[(&str, &str)]) -> bool {
        send("app.djsugar.Installed", Some(action), extras)
    }

    /// Hands the APK to the app's `Installed` receiver, which installs it in the background too.
    pub fn broadcast(extras: &[(&str, &str)]) -> bool {
        send("app.djsugar.Installed", Some("app.djsugar.INSTALL"), extras)
    }

    /// An activity started, or a broadcast sent when it has an `action`, to `class` of this app.
    fn send(class: &str, action: Option<&str>, extras: &[(&str, &str)]) -> bool {
        with(|env, activity| {
            let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
            if let Some(action) = action {
                let action = env.new_string(action)?;
                env.call_method(
                    &intent,
                    jni_str!("setAction"),
                    jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
                    &[JValue::Object(&action)],
                )?;
            }
            let class = env.new_string(class)?;
            env.call_method(
                &intent,
                jni_str!("setClassName"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(activity), JValue::Object(&class)],
            )?;
            for &(key, value) in extras {
                let (key, value) = (env.new_string(key)?, env.new_string(value)?);
                env.call_method(
                    &intent,
                    jni_str!("putExtra"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;"),
                    &[JValue::Object(&key), JValue::Object(&value)],
                )?;
            }
            let start = if action.is_some() { jni_str!("sendBroadcast") } else { jni_str!("startActivity") };
            env.call_method(activity, start, jni_sig!("(Landroid/content/Intent;)V"), &[JValue::Object(&intent)])?;
            Ok(())
        })
        .is_some()
    }
}

#[cfg(not(target_os = "android"))]
mod android {
    pub fn archive(_: &str) -> Option<(String, u64, bool)> {
        None
    }

    pub fn adb_on() -> bool {
        false
    }

    pub fn activity(_: &[(&str, &str)]) -> bool {
        false
    }

    pub fn tell(_: &str, _: &[(&str, &str)]) -> bool {
        false
    }
}
