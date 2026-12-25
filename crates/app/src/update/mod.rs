//! Updates: the nightly build and this device's model parts, each put in as it allows (models at the next song,
//! runtimes and an AppImage on the next start, a build by installing it). Looks at launch and at most every six
//! hours, asking only whether anything changed; downloads resume, are sha256-checked and land by a rename.

pub mod keep;
pub mod pick;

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
    status().clone()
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
pub fn prefs(auto: bool, models: bool) {
    AUTO.store(auto, Ordering::Relaxed);
    MODELS.store(models, Ordering::Relaxed);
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
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(STARTED));
        started();
        std::thread::sleep(std::time::Duration::from_secs(40 - STARTED));
        loop {
            let last = status().checked;
            if AUTO.load(Ordering::Relaxed) && pick::due(secs(), last, false) {
                look(false);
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
    match build_item() {
        Ok(Some(i)) => items.push(i),
        Ok(None) => {}
        Err(e) => error = Some(format!("Could not reach GitHub ({e})")),
    }
    if MODELS.load(Ordering::Relaxed) {
        items.extend(model_items());
    }
    let now = secs();
    {
        let mut s = status();
        // A build being fetched or fetched stays so; one installed is gone from the release's answer.
        for i in items.iter_mut().filter(|i| i.file.is_some()) {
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

/// The nightly build, when it is another than this one; its release's answer is kept with its ETag so an
/// unchanged release costs a 304.
fn build_item() -> Result<Option<Item>, String> {
    let dir = folder();
    let kept = dir.as_ref().and_then(|d| std::fs::read_to_string(d.join("release.json")).ok());
    let tag = dir.as_ref().and_then(|d| std::fs::read_to_string(d.join("release.etag")).ok());
    let headers = [("Accept", "application/vnd.github+json"), ("User-Agent", "djsugar")];
    let tag = tag.filter(|_| kept.is_some());
    let body = match sugar_net::http::get_if(RELEASE, tag.as_deref(), &headers).map_err(|e| e.to_string())? {
        None => kept.unwrap_or_default(),
        Some((body, tag)) => {
            if let Some(d) = &dir {
                let _ = std::fs::write(d.join("release.json"), &body);
                let _ = std::fs::write(d.join("release.etag"), tag.unwrap_or_default());
            }
            body
        }
    };
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "an odd answer")?;
    let theirs = v["target_commitish"].as_str().unwrap_or("");
    if !pick::newer(COMMIT, theirs) {
        return Ok(None);
    }
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let names: Vec<&str> = assets.iter().map(|a| a["name"].as_str().unwrap_or("")).collect();
    let found = pick::asset(std::env::consts::OS, std::env::consts::ARCH, &names);
    let how = way(found.is_some());
    let notes = pick::changes(v["body"].as_str().unwrap_or(""), 4);
    let short = &theirs[..theirs.len().min(7)];
    let mut item = Item {
        name: format!("DJ Sugar {short}"),
        tier: pick::build_tier(how),
        size: 0,
        notes,
        stage: Stage::Found,
        file: None,
    };
    if let (Some(i), true) = (found, matches!(how, How::Run | How::Apk | How::Swap | How::Image)) {
        let a = &assets[i];
        let sha = a["digest"].as_str().unwrap_or("").trim_start_matches("sha256:").to_owned();
        let url = a["browser_download_url"].as_str().unwrap_or("").to_owned();
        item.size = a["size"].as_u64().unwrap_or(0);
        if dir.as_ref().is_some_and(|d| keep::rejected(d, &sha)) {
            item.stage = Stage::Back("it did not start here; the next build is waited for".into());
            return Ok(Some(item));
        }
        item.file = Some((url, sha, names[i].to_owned()));
        if staged(names[i]).is_some_and(|p| p.exists()) {
            item.stage = Stage::Ready;
        }
    }
    Ok(Some(item))
}

/// How this copy takes a new build.
pub fn way(found: bool) -> How {
    let appimage = std::env::var_os("APPIMAGE").is_some();
    pick::how(std::env::consts::OS, appimage, manager(), found)
}

/// The package manager this copy came from, if one did: it, not the app, updates it.
fn manager() -> Option<&'static str> {
    if std::env::var_os("FLATPAK_ID").is_some() {
        return Some("Flatpak");
    }
    if std::env::var_os("SNAP").is_some() {
        return Some("Snap");
    }
    if cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none() {
        let exe = std::env::current_exe().ok()?;
        if exe.starts_with("/usr") || exe.starts_with("/nix") || exe.starts_with("/opt") {
            return Some("your package manager");
        }
    }
    None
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
    fetch_each(asked);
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

/// Where a build's file is kept once fetched.
fn staged(name: &str) -> Option<PathBuf> {
    folder().map(|d| d.join(name))
}

/// Downloads a build's file, resuming one broken off, checks its sha256 and puts it in place by a rename; an
/// AppImage then goes over the running one's file, which the next start runs.
fn fetch_build(k: usize, item: &Item) -> Stage {
    let Some((url, sha, name)) = &item.file else { return Stage::Found };
    let Some(to) = staged(name) else { return Stage::Failed("no folder".into()) };
    if to.exists() {
        return Stage::Ready;
    }
    let part = to.with_extension("part");
    let got = sugar_net::http::resume(url, &part, &|d, a| {
        set(k, Stage::Getting(d, a));
        true
    });
    if let Err(e) = got {
        return Stage::Failed(e.to_string());
    }
    if !sha.is_empty() && sugar_net::http::sha256(&part).ok().as_deref() != Some(sha.as_str()) {
        let _ = std::fs::remove_file(&part);
        return Stage::Failed("came damaged".into());
    }
    if std::fs::rename(&part, &to).is_err() {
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

/// Puts in the build: false when it is not fetched yet (it is then fetched, and a second tap installs it).
pub fn install() -> bool {
    let item = status().items.iter().find(|i| i.file.is_some()).cloned();
    let how = way(item.as_ref().is_some_and(|i| i.file.is_some()));
    let Some(item) = item.filter(|_| matches!(how, How::Run | How::Apk | How::Image)) else {
        crate::open::open(PAGE);
        return false;
    };
    let Some(path) = item.file.as_ref().and_then(|f| staged(&f.2)).filter(|p| p.exists()) else {
        std::thread::spawn(|| fetch_all(true));
        return false;
    };
    let file = path.to_string_lossy().into_owned();
    match how {
        How::Apk => android::activity(&[("apk", file.as_str())]),
        How::Run => std::process::Command::new(&path).spawn().is_ok(),
        _ => crate::open::open(&file),
    }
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

    /// Starts the app's `Update` activity with `extras`.
    pub fn activity(extras: &[(&str, &str)]) -> bool {
        with(|env, activity| {
            let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
            let class = env.new_string("app.djsugar.Update")?;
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
            env.call_method(
                activity,
                jni_str!("startActivity"),
                jni_sig!("(Landroid/content/Intent;)V"),
                &[JValue::Object(&intent)],
            )?;
            Ok(())
        })
        .is_some()
    }
}

#[cfg(not(target_os = "android"))]
mod android {
    pub fn activity(_: &[(&str, &str)]) -> bool {
        false
    }
}
