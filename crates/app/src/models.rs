//! The engine's models (stems, beats, the lyrics' word times): the phones' NPU and GPU parts ([`npu`]), a
//! desktop's ONNX Runtime parts ([`desktop`]), and Beat This! for the CPU, each downloaded when first needed.

const URL: &str = "https://github.com/winnerspiros/djsugar/releases/download/stem-models";

#[cfg(target_os = "android")]
const NPU: &str = "https://github.com/winnerspiros/djsugar/releases/download/npu";

/// Whether this device's parts are being fetched: one fetch at a time, the one at launch or an update's.
static FETCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn fetching() -> bool {
    FETCHING.load(std::sync::atomic::Ordering::Acquire)
}

/// Fetches this device's parts anew: those whose list changed come in, each checked, and swap in for the next job.
pub fn refresh() {
    #[cfg(target_os = "android")]
    npu();
    #[cfg(any(windows, target_os = "linux"))]
    desktop();
    #[cfg(target_vendor = "apple")]
    apple();
}

/// The parts this device runs that its release lists anew, by name and size: None when the list cannot be had.
#[cfg(target_os = "android")]
pub fn pending() -> Option<Vec<(String, u64)>> {
    let v = parts(&soc());
    let dir = djsugar_engine::cache::models_dir()?.join(format!("npu-{v}"));
    let (listed, _) = sugar_net::http::get_if(&format!("{NPU}/npu-{v}.txt"), None, &[]).ok()??;
    let listed = crate::update::keep::settle(&listed, &dir, str::to_owned, |n| stamp(&dir, n));
    let size = |name: &str| std::fs::metadata(dir.join(name)).ok().map(|m| m.len());
    let hash = |name: &str| std::fs::read_to_string(stamp(&dir, name)).ok();
    let lines = fetch_order(&listed).0.into_iter().filter(|l| !current(l, size, hash));
    let parts = lines.filter_map(|l| {
        let [name, bytes, _] = l.split(' ').collect::<Vec<_>>()[..] else { return None };
        let old = name.starts_with("scnet") || name.starts_with("stems.");
        (!old).then(|| (name.to_owned(), bytes.parse().unwrap_or(0)))
    });
    Some(parts.collect())
}

#[cfg(any(windows, target_os = "linux"))]
pub fn pending() -> Option<Vec<(String, u64)>> {
    let dir = djsugar_engine::cache::models_dir()?.join("xplat");
    let (listed, _) = sugar_net::http::get_if(&format!("{XPLAT}/xplat.txt"), None, &[]).ok()??;
    let own = platform(cfg!(windows), std::env::consts::ARCH);
    let local = |n: &str| n.strip_prefix(own.as_str()).unwrap_or(n).to_owned();
    let listed = crate::update::keep::settle(&listed, &dir, local, |n| dir.join(format!("{n}.sha256")));
    let whole = |n: &str, size: &str, hash: &str| {
        std::fs::metadata(dir.join(n)).is_ok_and(|m| size.parse() == Ok(m.len()))
            && std::fs::read_to_string(dir.join(format!("{n}.sha256"))).is_ok_and(|h| h == hash)
    };
    let parts = desktop_parts(&listed, &own).into_iter().filter(|p| !whole(p.1, p.2, p.3));
    Some(parts.map(|p| (p.1.to_owned(), p.2.parse().unwrap_or(0))).collect())
}

#[cfg(target_vendor = "apple")]
pub fn pending() -> Option<Vec<(String, u64)>> {
    let dir = djsugar_engine::cache::models_dir()?.join("apple");
    let mut listed = String::new();
    for name in APPLE_LISTS {
        listed += &sugar_net::http::get_if(&format!("{APPLE}/{name}"), None, &[]).ok()??.0;
        listed.push('\n');
    }
    let listed = crate::update::keep::settle(&listed, &dir, str::to_owned, |n| {
        dir.join(format!("{}.sha256", n.replace('/', ".")))
    });
    let whole = |n: &str, size: &str, hash: &str| {
        std::fs::metadata(dir.join(n)).is_ok_and(|m| size.parse() == Ok(m.len()))
            && std::fs::read_to_string(dir.join(format!("{}.sha256", n.replace('/', ".")))).is_ok_and(|h| h == hash)
    };
    let parts = apple_parts(&listed).into_iter().filter(|p| !whole(p.0, p.1, p.2));
    Some(parts.map(|p| (p.0.to_owned(), p.1.parse().unwrap_or(0))).collect())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android", target_vendor = "apple")))]
pub fn pending() -> Option<Vec<(String, u64)>> {
    None
}

/// Removes the models the app no longer runs, quietly.
pub fn ready() {
    std::thread::spawn(forget_retired);
}

/// Removes models the app no longer runs ([`retired`]), in the models folder and the NPU's and desktop's folders in
/// it: gigabytes otherwise left behind.
fn forget_retired() {
    let Some(dir) = djsugar_engine::separation::models_dir() else { return };
    let Ok(read) = std::fs::read_dir(&dir) else { return };
    for e in read.flatten() {
        let path = e.path();
        if path.is_dir() {
            let inner = std::fs::read_dir(&path).into_iter().flatten().flatten();
            inner.filter(|f| retired(&f.file_name().to_string_lossy())).for_each(|f| {
                let _ = std::fs::remove_file(f.path());
            });
        } else if retired(&e.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Whether a file among the models is one the app no longer runs: SCNet, the Qwen3-ASR recognizers,
/// Qwen3-ForcedAligner (737 MB for the CPU, with the mark kept while it loaded), every Whisper part, Spleeter's
/// weights and HTDemucs's (m8w and the CTC aligner do their work everywhere).
fn retired(name: &str) -> bool {
    name.starts_with("scnet")
        || name.starts_with("stems.")
        || name.starts_with("qwen3-asr")
        || name.starts_with("qwen3-forced-aligner")
        || name.starts_with("whisper-base-")
        || name.starts_with("spleeter-")
        || name.starts_with("htdemucs")
        || name == "aligner.loading"
}

/// The model being downloaded, what it is for, and its bytes so far of all: shown as a bar while it comes.
static GETTING: std::sync::Mutex<Option<(&'static str, u64, u64)>> = std::sync::Mutex::new(None);

/// The download under way, if any: what for, bytes so far and in all (0 while unknown).
pub fn getting() -> Option<(&'static str, u64, u64)> {
    *GETTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn set_getting(v: Option<(&'static str, u64, u64)>) {
    *GETTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = v;
}

/// The parts this phone's chip gets: its Hexagon NPU generation's on Snapdragons the NPU parts are built for, the
/// GPU's with LiteRT's NPU runtime on Google Tensor G3 and later (their TPU), else those for LiteRT's GPU delegate.
#[cfg(any(target_os = "android", test))]
fn parts(soc: &str) -> &'static str {
    match soc {
        "SM8450" | "SM8475" | "SM7450" | "SM7475" => "v69",
        "SM8550" | "SM8635" | "QCS8550" => "v73",
        "SM8650" => "v75",
        "SM8750" => "v79",
        "SM8850" => "v81",
        _ if soc.strip_prefix("Tensor G").and_then(|g| g.parse::<u32>().ok()).is_some_and(|g| g >= 3) => "tensor",
        _ => "gpu",
    }
}

/// This phone's chip, as Android names it.
#[cfg(target_os = "android")]
fn soc() -> String {
    let out = std::process::Command::new("getprop").arg("ro.soc.model").output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

/// The NPU list's lines in the order they are fetched, with how many come before Beat This! can run (its runtime and
/// part first: beat finding is the busiest CPU work) and before stems can (all but DJ Sugar's own aligner's, last).
/// Qwen's audio and text parts are left out: the CTC aligner places all of Qwen's languages at least as well.
#[cfg(any(target_os = "android", test))]
fn fetch_order(listed: &str) -> (Vec<&str>, usize, usize) {
    let ctc = |l: &&str| l.starts_with(djsugar_engine::aligner::CTC_PARTS);
    let mut lines: Vec<&str> = listed.lines().filter(|l| !qwen(l) && !ctc(l) && !retired(l)).collect();
    let beats = |l: &&str| l.starts_with("lib") || l.starts_with("beatthis");
    lines.sort_by_key(|l| !beats(l));
    let first = lines.iter().filter(|l| beats(l)).count();
    let small = lines.len();
    lines.extend(listed.lines().filter(ctc));
    (lines, first, small)
}

/// Whether a listed part, or the hash kept beside it, is one of Qwen3-ForcedAligner's NPU parts, no longer fetched.
#[cfg(any(target_os = "android", test))]
fn qwen(name: &&str) -> bool {
    name.starts_with("audio") || name.starts_with("text")
}

/// Removes Qwen3-ForcedAligner's NPU parts (a gigabyte and more) from a folder of NPU parts, before and without the
/// network: a phone that fetched them before keeps none of them.
#[cfg(any(target_os = "android", test))]
fn forget_qwen(dir: &std::path::Path) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for e in read.flatten() {
        if qwen(&&*e.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Whether a listed part on the phone is the one the line names: its size, and the hash it was checked against when
/// it came (kept beside it as `<name>.sha256`). The size alone cannot tell a model's new weights from its old: DJ
/// Sugar's own aligner retrained is the very same 113885321 bytes for the CPU.
#[cfg(any(target_os = "android", test))]
fn current(line: &str, size: impl Fn(&str) -> Option<u64>, hash: impl Fn(&str) -> Option<String>) -> bool {
    match line.split(' ').collect::<Vec<_>>()[..] {
        [name, listed, want] => {
            size(name).is_some_and(|got| listed.parse() == Ok(got)) && hash(name).is_some_and(|got| got == want)
        }
        _ => true,
    }
}

/// Where the hash a part was checked against is kept.
#[cfg(target_os = "android")]
fn stamp(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    dir.join(format!("{name}.sha256"))
}

/// Which of the kept list's stages can run now from the parts already on the phone, before any network: Beat
/// This!, stems, DJ Sugar's own aligner, each once every part it needs is whole and the one listed.
#[cfg(any(target_os = "android", test))]
fn on_hand(listed: &str, size: impl Fn(&str) -> Option<u64>, hash: impl Fn(&str) -> Option<String>) -> [bool; 3] {
    let (lines, first, small) = fetch_order(listed);
    let whole = |l: &&str| l.starts_with("scnet") || l.starts_with("stems.") || current(l, &size, &hash);
    let upto = |n: usize| !lines.is_empty() && lines[..n].iter().all(whole);
    [first > 0 && upto(first), upto(small), lines.len() > small && upto(lines.len())]
}

/// Better sound's own restoring model's CPU part, as the list names it.
#[cfg(any(target_os = "android", test))]
const RESTORER: &str = "restorer.rten";

#[cfg(any(target_os = "android", test))]
fn restorer_listed(listed: &str) -> bool {
    listed.lines().any(|l| l.starts_with(RESTORER))
}

/// Whether the list has the restoring model and it is whole on the phone.
#[cfg(any(target_os = "android", test))]
fn restorer_on_hand(listed: &str, size: impl Fn(&str) -> Option<u64>, hash: impl Fn(&str) -> Option<String>) -> bool {
    listed.lines().find(|l| l.starts_with(RESTORER)).is_some_and(|l| current(l, size, hash))
}

/// Hands Better sound the restoring model in `dir`, once.
fn set_restorer(dir: &std::path::Path) {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| match djsugar_engine::restore::net::open_when_needed(dir) {
        Ok(net) => djsugar_engine::restore::set_restorer(Some(std::sync::Arc::new(net))),
        Err(why) => crate::log::note(&format!("better sound: the restoring model did not open: {why}")),
    });
}

/// Has the aligner's NPU parts and their runtime for this phone on hand, quietly, and hands them to the engine.
/// Each file comes once, checked against the list's hash; a phone without a supported NPU gets the GPU's parts.
#[cfg(target_os = "android")]
pub fn npu() {
    if FETCHING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        let got = (|| -> Result<std::path::PathBuf, String> {
            let v = parts(&soc());
            crate::log::note(&format!("the NPU: getting the parts for {v}"));
            let dir = djsugar_engine::cache::models_dir().ok_or("no folder")?.join(format!("npu-{v}"));
            // A Tensor that had the GPU's parts keeps them: its set is those and LiteRT's NPU runtime.
            if v == "tensor" && !dir.exists() {
                let _ = std::fs::rename(dir.with_file_name("npu-gpu"), &dir);
            }
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let list = dir.join("list.txt");
            forget_qwen(&dir);
            if crate::trial::marked() {
                take_pushed(v, &dir);
            }
            // The parts kept from an earlier run go to work at once, before and without the network.
            let size = |name: &str| std::fs::metadata(dir.join(name)).ok().map(|m| m.len());
            let hash = |name: &str| std::fs::read_to_string(stamp(&dir, name)).ok();
            if let Ok(kept) = std::fs::read_to_string(&list) {
                // Parts fetched before their hashes were kept beside them were checked against the kept list's.
                for line in kept.lines() {
                    if let [name, listed, h] = line.split(' ').collect::<Vec<_>>()[..]
                        && hash(name).is_none()
                        && size(name).is_some_and(|got| listed.parse() == Ok(got))
                    {
                        let _ = std::fs::write(stamp(&dir, name), h);
                    }
                }
                let [beats, stems, own] = on_hand(&kept, size, hash);
                if beats {
                    djsugar_engine::beatthis::set_npu(dir.clone());
                }
                if stems {
                    djsugar_engine::separation::set_npu(dir.clone());
                }
                if own {
                    djsugar_engine::aligner::set_ctc(dir.clone());
                }
                if restorer_on_hand(&kept, size, hash) {
                    set_restorer(&dir);
                }
                crate::log::note(&format!(
                    "the NPU: parts on hand before the network: beats {beats}, stems {stems}, own aligner {own}"
                ));
            }
            let fresh = list.with_extension("part");
            let got = sugar_net::http::download(&format!("{NPU}/npu-{v}.txt"), &[], &fresh, None, 1, &|_, _| true);
            if let Err(e) = got {
                let _ = std::fs::remove_file(&fresh);
                return Err(format!("network: {e}; the parts on hand stay in use"));
            }
            std::fs::rename(&fresh, &list).map_err(|e| e.to_string())?;
            if let Ok(listed) = std::fs::read_to_string(&list) {
                let settled = crate::update::keep::settle(&listed, &dir, str::to_owned, |n| stamp(&dir, n));
                std::fs::write(&list, settled).map_err(|e| e.to_string())?;
            }
            // The runtime and m8w for stems (tens of megabytes) come before the aligner's hundreds, and run as
            // soon as they are here.
            let listed = std::fs::read_to_string(&list).map_err(|e| e.to_string())?;
            let (lines, first, small) = fetch_order(&listed);
            let own = lines.len() > small;
            for (k, line) in lines.into_iter().enumerate() {
                if k == first {
                    djsugar_engine::beatthis::set_npu(dir.clone());
                }
                if k == small {
                    djsugar_engine::separation::set_npu(dir.clone());
                }
                let [name, _, hash] = line.split(' ').collect::<Vec<_>>()[..] else { continue };
                // Parts of models the app no longer runs stay listed in the release; they are not fetched.
                if name.starts_with("scnet") || name.starts_with("stems.") {
                    let _ = std::fs::remove_file(dir.join(name));
                    continue;
                }
                let to = dir.join(name);
                let have = |n: &str| std::fs::metadata(dir.join(n)).ok().map(|m| m.len());
                let had = |n: &str| std::fs::read_to_string(stamp(&dir, n)).ok();
                if current(line, have, had) {
                    continue;
                }
                let part = to.with_extension("part");
                set_getting(Some(("the NPU", 0, 0)));
                let began = std::time::Instant::now();
                let got = sugar_net::http::download(&format!("{NPU}/npu-{v}-{name}"), &[], &part, None, 4, &|d, a| {
                    set_getting(Some(("the NPU", d, a)));
                    true
                });
                set_getting(None);
                got.map_err(|e| e.to_string())?;
                if sugar_net::http::sha256(&part).map_err(|e| e.to_string())? != hash {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{name} came damaged"));
                }
                crate::update::keep::land(&to, &part, &stamp(&dir, name), hash)?;
                crate::log::note(&format!("the NPU: {name} downloaded in {} s", began.elapsed().as_secs()));
            }
            djsugar_engine::beatthis::set_npu(dir.clone());
            if own {
                djsugar_engine::aligner::set_ctc(dir.clone());
            }
            if restorer_listed(&listed) {
                set_restorer(&dir);
            }
            Ok(dir)
        })();
        match got {
            Ok(_) => crate::log::note("the NPU parts are on hand"),
            Err(why) => crate::log::note(&format!("the NPU: {why}")),
        }
        FETCHING.store(false, std::sync::atomic::Ordering::Release);
    });
}

/// A test loop's parts put on the phone beforehand, in `npu-<v>` beside the log (the network on a test phone is too
/// slow to bring them within a run), are copied in once, so the NPU runs from the start.
#[cfg(target_os = "android")]
fn take_pushed(v: &str, to: &std::path::Path) {
    let Some(from) = crate::android::app().and_then(|a| a.external_data_path()).map(|d| d.join(format!("npu-{v}")))
    else {
        return;
    };
    let Ok(read) = std::fs::read_dir(&from) else { return };
    let began = std::time::Instant::now();
    let mut n = 0;
    for e in read.flatten() {
        let into = to.join(e.file_name());
        let same = |m: std::fs::Metadata| std::fs::metadata(&into).is_ok_and(|h| h.len() == m.len());
        if e.metadata().is_ok_and(same) {
            continue;
        }
        match std::fs::copy(e.path(), &into) {
            Ok(_) => n += 1,
            Err(why) => crate::log::note(&format!("the NPU: a pushed part could not be copied: {why}")),
        }
    }
    crate::log::note(&format!("the NPU: {n} pushed parts copied in {} ms", began.elapsed().as_millis()));
}

/// The release a desktop's parts come from: `xplat.txt` lists `name size sha256`, each file `xplat-<name>`.
#[cfg(any(windows, target_os = "linux"))]
const XPLAT: &str = "https://github.com/winnerspiros/djsugar/releases/download/xplat";

/// The prefix of the parts listed for this desktop only (ONNX Runtime's library): the rest are for every desktop.
#[cfg(any(windows, target_os = "linux", test))]
fn platform(windows: bool, arch: &str) -> String {
    format!("{}-{arch}-", if windows { "windows" } else { "linux" })
}

/// The listed parts this desktop takes, each as `(listed name, name on disk, size, sha256)`: its own platform's
/// with the prefix dropped, and those for every desktop.
#[cfg(any(windows, target_os = "linux", test))]
fn desktop_parts<'a>(listed: &'a str, own: &str) -> Vec<(&'a str, &'a str, &'a str, &'a str)> {
    let platforms = ["windows-", "linux-"];
    listed
        .lines()
        .filter_map(|l| {
            let [name, size, hash] = l.split(' ').collect::<Vec<_>>()[..] else { return None };
            if retired(name) {
                return None;
            }
            match name.strip_prefix(own) {
                Some(local) => Some((name, local, size, hash)),
                None if platforms.iter().any(|p| name.starts_with(p)) => None,
                None => Some((name, name, size, hash)),
            }
        })
        .collect()
}

/// Which of m8w, the CTC aligner, Beat This!'s GPU part and the restorer can run from the parts whole on disk:
/// the runtime with m8w's file or Beat This!'s, the aligner's letters with its CPU part, the restorer's CPU part.
#[cfg(any(windows, target_os = "linux", test))]
fn desktop_on_hand(parts: &[(&str, &str, &str, &str)], whole: impl Fn(&str, &str, &str) -> bool) -> [bool; 4] {
    let has = |n: &str| parts.iter().any(|&(_, local, size, hash)| local == n && whole(local, size, hash));
    let runtime = ["onnxruntime.dll", "libonnxruntime.so"].iter().any(|n| has(n));
    [
        runtime && has(djsugar_engine::separation::DESKTOP_PART),
        has("ctc.json") && has("ctc.rten"),
        runtime && has(BEATS_GPU),
        has("restorer.rten"),
    ]
}

/// Beat This! for ONNX Runtime's GPU providers on a desktop.
#[cfg(any(windows, target_os = "linux", test))]
const BEATS_GPU: &str = "beatthis.gpu.onnx";

/// Whether this desktop's GPU parts are worth fetching: DirectML comes with the runtime on Windows x64, CUDA and
/// TensorRT only where their owner put them in `dir`.
#[cfg(any(windows, target_os = "linux", test))]
fn takes_gpu_parts(parts: &[(&str, &str, &str, &str)], dir: &std::path::Path) -> bool {
    let gpu = ["DirectML.dll", "onnxruntime_providers_cuda.dll", "onnxruntime_providers_tensorrt.dll"];
    let gpu_so = ["libonnxruntime_providers_cuda.so", "libonnxruntime_providers_tensorrt.so"];
    parts.iter().any(|p| p.1 == gpu[0]) || gpu.iter().chain(&gpu_so).any(|n| dir.join(n).is_file())
}

/// Has m8w, ONNX Runtime and the CTC aligner on hand for this desktop, quietly, and hands them to the engine:
/// those whole from an earlier run at once, the rest as they come. A GPU's own runtime libraries (CUDA, TensorRT)
/// are never fetched; ONNX Runtime uses them where their owner put them in the folder.
#[cfg(any(windows, target_os = "linux"))]
pub fn desktop() {
    if FETCHING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        let got = (|| -> Result<(), String> {
            let dir = djsugar_engine::cache::models_dir().ok_or("no folder")?.join("xplat");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let own = platform(cfg!(windows), std::env::consts::ARCH);
            let list = dir.join("list.txt");
            let stamp = |n: &str| dir.join(format!("{n}.sha256"));
            let whole = |n: &str, size: &str, hash: &str| {
                std::fs::metadata(dir.join(n)).is_ok_and(|m| size.parse() == Ok(m.len()))
                    && std::fs::read_to_string(stamp(n)).is_ok_and(|h| h == hash)
            };
            let hand = |listed: &str| {
                let [stems, words, beats, restorer] = desktop_on_hand(&desktop_parts(listed, &own), whole);
                if stems {
                    djsugar_engine::separation::set_desktop(dir.clone());
                }
                if words {
                    djsugar_engine::aligner::set_ctc(dir.clone());
                }
                if beats {
                    djsugar_engine::beatthis::set_accel(dir.clone());
                }
                if restorer {
                    set_restorer(&dir);
                }
                [stems, words, beats, restorer]
            };
            if let Ok(kept) = std::fs::read_to_string(&list) {
                let [stems, words, beats, restorer] = hand(&kept);
                crate::log::note(&format!(
                    "desktop parts on hand before the network: stems {stems}, aligner {words}, beats on the GPU \
                     {beats}, restorer {restorer}"
                ));
            }
            let fresh = list.with_extension("part");
            if let Err(e) = sugar_net::http::download(&format!("{XPLAT}/xplat.txt"), &[], &fresh, None, 1, &|_, _| true)
            {
                let _ = std::fs::remove_file(&fresh);
                return Err(format!("network: {e}; the parts on hand stay in use"));
            }
            std::fs::rename(&fresh, &list).map_err(|e| e.to_string())?;
            let local = |n: &str| n.strip_prefix(own.as_str()).unwrap_or(n).to_owned();
            let listed = std::fs::read_to_string(&list).map_err(|e| e.to_string())?;
            let listed = crate::update::keep::settle(&listed, &dir, local, stamp);
            std::fs::write(&list, &listed).map_err(|e| e.to_string())?;
            // The runtime and Beat This! first, then m8w, so beats and stems run before the aligner's hundreds of
            // megabytes come. A GPU's parts only where there is a GPU runtime to take them.
            let mut parts = desktop_parts(&listed, &own);
            let gpu = takes_gpu_parts(&parts, &dir);
            parts.retain(|p| gpu || !p.1.ends_with(".gpu.onnx"));
            parts.sort_by_key(|p| (p.1 != BEATS_GPU, p.1.starts_with("ctc")));
            for (name, local, size, hash) in parts {
                if whole(local, size, hash) {
                    continue;
                }
                let (to, part) = (dir.join(local), dir.join(local).with_extension("part"));
                set_getting(Some(("the stems and lyrics models", 0, 0)));
                let began = std::time::Instant::now();
                let got = sugar_net::http::download(&format!("{XPLAT}/xplat-{name}"), &[], &part, None, 4, &|d, a| {
                    set_getting(Some(("the stems and lyrics models", d, a)));
                    true
                });
                set_getting(None);
                got.map_err(|e| e.to_string())?;
                if sugar_net::http::sha256(&part).map_err(|e| e.to_string())? != hash {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{name} came damaged"));
                }
                crate::update::keep::land(&to, &part, &stamp(local), hash)?;
                crate::log::note(&format!("desktop: {name} downloaded in {} s", began.elapsed().as_secs()));
                hand(&listed);
            }
            Ok(())
        })();
        match got {
            Ok(()) => crate::log::note("the desktop parts are on hand"),
            Err(why) => crate::log::note(&format!("the desktop parts: {why}")),
        }
        FETCHING.store(false, std::sync::atomic::Ordering::Release);
    });
}

/// The release Apple's parts come from: `apple.txt` lists `path size sha256`, a path inside a compiled model's
/// folder each, and each file is `apple-<path with its slashes as dots>`.
#[cfg(target_vendor = "apple")]
const APPLE: &str = "https://github.com/winnerspiros/djsugar/releases/download/apple";

/// The release's lists: m8w's, and the other models'.
#[cfg(target_vendor = "apple")]
const APPLE_LISTS: [&str; 2] = ["apple.txt", "apple-models.txt"];

/// The release's file for a listed path.
#[cfg(any(target_vendor = "apple", test))]
fn apple_asset(path: &str) -> String {
    format!("apple-{}", path.replace('/', "."))
}

/// The listed parts, each as `(path, size, sha256)`, with any path that would leave the folder dropped.
#[cfg(any(target_vendor = "apple", test))]
fn apple_parts(listed: &str) -> Vec<(&str, &str, &str)> {
    listed
        .lines()
        .filter_map(|l| match l.split(' ').collect::<Vec<_>>()[..] {
            [path, size, hash] if !path.split('/').any(|c| c.is_empty() || c == "..") => Some((path, size, hash)),
            _ => None,
        })
        .collect()
}

/// Which of m8w, Beat This!, the CTC aligner and the restorer can run from the listed parts whole on disk: each
/// compiled model's folder whole, the aligner's letters and CPU part, the restorer's CPU part.
#[cfg(any(target_vendor = "apple", test))]
fn apple_on_hand(parts: &[(&str, &str, &str)], whole: impl Fn(&str, &str, &str) -> bool) -> [bool; 4] {
    let all = |of: &str| {
        let mut mine = parts.iter().filter(|p| p.0 == of || p.0.starts_with(&format!("{of}/"))).peekable();
        mine.peek().is_some() && mine.all(|&(n, size, hash)| whole(n, size, hash))
    };
    [all("m8w.mlmodelc"), all("beatthis.mlmodelc"), all("ctc.json") && all("ctc.rten"), all("restorer.rten")]
}

/// The order Apple's parts come in: Beat This! first, as every song wants beats, then m8w, the restorer and the
/// aligner's hundreds of megabytes.
#[cfg(any(target_vendor = "apple", test))]
fn apple_order(path: &str) -> u8 {
    ["beatthis.", "m8w.", "restorer."].iter().position(|p| path.starts_with(p)).map_or(3, |at| at as u8)
}

/// Has the models compiled for Core ML (m8w, Beat This!, the CTC aligner) and the restorer on hand, quietly, and
/// hands each to the engine once every file of it is whole.
#[cfg(target_vendor = "apple")]
pub fn apple() {
    if FETCHING.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        let got = (|| -> Result<(), String> {
            let dir = djsugar_engine::cache::models_dir().ok_or("no folder")?.join("apple");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let list = dir.join("list.txt");
            let stamp = |n: &str| dir.join(format!("{}.sha256", n.replace('/', ".")));
            let whole = |n: &str, size: &str, hash: &str| {
                std::fs::metadata(dir.join(n)).is_ok_and(|m| size.parse() == Ok(m.len()))
                    && std::fs::read_to_string(stamp(n)).is_ok_and(|h| h == hash)
            };
            let hand = |listed: &str| {
                let got = apple_on_hand(&apple_parts(listed), whole);
                let [stems, beats, words, restorer] = got;
                if stems {
                    djsugar_engine::separation::set_apple(dir.clone());
                }
                if beats {
                    djsugar_engine::beatthis::set_accel(dir.clone());
                }
                if words {
                    djsugar_engine::aligner::set_ctc(dir.clone());
                }
                if restorer {
                    set_restorer(&dir);
                }
                got
            };
            if let Ok(kept) = std::fs::read_to_string(&list) {
                let [stems, beats, words, restorer] = hand(&kept);
                crate::log::note(&format!(
                    "Apple parts on hand before the network: stems {stems}, beats {beats}, aligner {words}, \
                     restorer {restorer}"
                ));
            }
            // m8w's list, then the other models' (Beat This!, the aligner, the restorer): one list on disk.
            let fresh = list.with_extension("part");
            let mut listed = String::new();
            for (at, name) in APPLE_LISTS.iter().enumerate() {
                let _ = std::fs::remove_file(&fresh);
                let got = sugar_net::http::download(&format!("{APPLE}/{name}"), &[], &fresh, None, 1, &|_, _| true)
                    .map_err(|e| e.to_string())
                    .and_then(|_| std::fs::read_to_string(&fresh).map_err(|e| e.to_string()));
                match got {
                    Ok(text) => listed += &text,
                    // A list not published yet leaves the others' models to come.
                    Err(e) if at > 0 => crate::log::note(&format!("the Apple parts: no {name} yet: {e}")),
                    Err(e) => {
                        let _ = std::fs::remove_file(&fresh);
                        return Err(format!("network: {e}; the parts on hand stay in use"));
                    }
                }
            }
            let _ = std::fs::remove_file(&fresh);
            let listed = crate::update::keep::settle(&listed, &dir, str::to_owned, stamp);
            std::fs::write(&list, &listed).map_err(|e| e.to_string())?;
            let mut parts = apple_parts(&listed);
            parts.sort_by_key(|p| apple_order(p.0));
            for (name, size, hash) in parts {
                if whole(name, size, hash) {
                    continue;
                }
                let (to, part) = (dir.join(name), dir.join(format!("{name}.part")));
                if let Some(up) = to.parent() {
                    std::fs::create_dir_all(up).map_err(|e| e.to_string())?;
                }
                set_getting(Some(("the models", 0, 0)));
                let url = format!("{APPLE}/{}", apple_asset(name));
                let got = sugar_net::http::download(&url, &[], &part, None, 4, &|d, a| {
                    set_getting(Some(("the models", d, a)));
                    true
                });
                set_getting(None);
                got.map_err(|e| e.to_string())?;
                if sugar_net::http::sha256(&part).map_err(|e| e.to_string())? != hash {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{name} came damaged"));
                }
                crate::update::keep::land(&to, &part, &stamp(name), hash)?;
                hand(&listed);
            }
            match hand(&listed) {
                [true, true, true, true] => Ok(()),
                got => Err(format!(
                    "not every model is whole after its download (stems, beats, aligner, restorer: {got:?})"
                )),
            }
        })();
        match got {
            Ok(()) => crate::log::note("the Apple parts are on hand"),
            Err(why) => crate::log::note(&format!("the Apple parts: {why}")),
        }
        FETCHING.store(false, std::sync::atomic::Ordering::Release);
    });
}

pub fn install() {
    djsugar_engine::separation::set_fetch(Box::new(|name, hash, to| {
        let what = "the beats model";
        set_getting(Some((what, 0, 0)));
        let began = std::time::Instant::now();
        let got = sugar_net::http::download(&format!("{URL}/{name}"), &[], to, None, 4, &|done, all| {
            set_getting(Some((what, done, all)));
            true
        });
        set_getting(None);
        crate::log::note(&format!("{name} downloaded in {} s", began.elapsed().as_secs()));
        got.map_err(|e| e.to_string())?;
        let got = sugar_net::http::sha256(to).map_err(|e| e.to_string())?;
        if got == hash { Ok(()) } else { Err("the download is damaged".into()) }
    }));
}

#[cfg(test)]
mod tests {
    /// Apple's listed paths stay in the folder, and name their release files with dots for slashes.
    #[test]
    fn apple_parts_stay_in_their_folder() {
        let listed = "m8w.mlmodelc/model.mil 3 a\nm8w.mlmodelc/weights/weight.bin 9 b\n../x 1 c\n/abs 1 d\nbad\n";
        let parts = super::apple_parts(listed);
        assert_eq!(
            parts.iter().map(|p| p.0).collect::<Vec<_>>(),
            ["m8w.mlmodelc/model.mil", "m8w.mlmodelc/weights/weight.bin"]
        );
        assert_eq!(super::apple_asset(parts[1].0), "apple-m8w.mlmodelc.weights.weight.bin");
    }

    /// Each of Apple's models is handed over once its own files are whole, Beat This! fetched first.
    #[test]
    fn apples_models_are_whole_each_on_its_own() {
        let listed = "m8w.mlmodelc/model.mil 3 a\nbeatthis.mlmodelc/model.mil 2 b\nctc.json 1 c\nctc.rten 4 d\n\
                      ctc.mlmodelc/model.mil 5 e\nrestorer.rten 6 f\n";
        let parts = super::apple_parts(listed);
        assert_eq!(super::apple_on_hand(&parts, |_, _, _| true), [true, true, true, true]);
        assert_eq!(super::apple_on_hand(&parts, |n, _, _| !n.starts_with("m8w")), [false, true, true, true]);
        assert_eq!(super::apple_on_hand(&parts[..1], |_, _, _| true), [true, false, false, false]);
        let mut order: Vec<&str> = parts.iter().map(|p| p.0).collect();
        order.sort_by_key(|p| super::apple_order(p));
        assert_eq!(order[..3], ["beatthis.mlmodelc/model.mil", "m8w.mlmodelc/model.mil", "restorer.rten"]);
    }

    /// A desktop takes its own platform's runtime, named as ONNX Runtime looks for it, and every shared part;
    /// stems wait for the runtime and m8w, the aligner for its letters and CPU part.
    #[test]
    fn a_desktop_takes_its_own_runtime_and_the_shared_parts() {
        let listed = "windows-x86_64-onnxruntime.dll 4 a\nlinux-x86_64-libonnxruntime.so 4 b\nm8w.onnx 5 c\n\
                      ctc.json 2 e\nctc.rten 6 f\n";
        let own = super::platform(false, "x86_64");
        let parts = super::desktop_parts(listed, &own);
        let names: Vec<&str> = parts.iter().map(|p| p.1).collect();
        assert_eq!(names, ["libonnxruntime.so", "m8w.onnx", "ctc.json", "ctc.rten"]);
        assert_eq!(parts[0].0, "linux-x86_64-libonnxruntime.so");
        assert_eq!(super::desktop_on_hand(&parts, |_, _, _| true), [true, true, false, false]);
        assert_eq!(super::desktop_on_hand(&parts, |n, _, _| n != "libonnxruntime.so"), [false, true, false, false]);
        assert_eq!(super::desktop_on_hand(&parts, |n, _, _| n != "ctc.rten"), [true, false, false, false]);
        let more = format!("{listed}beatthis.gpu.onnx 3 g\nrestorer.rten 7 h\n");
        let parts = super::desktop_parts(&more, &own);
        assert_eq!(super::desktop_on_hand(&parts, |_, _, _| true), [true, true, true, true]);
        let none = std::path::Path::new("/nonexistent");
        assert!(!super::takes_gpu_parts(&parts, none));
        let windows = super::desktop_parts("windows-x86_64-DirectML.dll 1 a\n", &super::platform(true, "x86_64"));
        assert!(super::takes_gpu_parts(&windows, none));
    }

    /// The hashes the parts on the phone were checked against: those of the list itself.
    fn sums(listed: &str) -> impl Fn(&str) -> Option<String> + '_ {
        move |n| Some(listed.lines().find(|l| l.starts_with(n))?.split(' ').nth(2)?.to_owned())
    }

    /// Qwen3-ForcedAligner's model for the CPU, fetched by earlier versions, goes with the other retired models;
    /// the models the app runs stay.
    #[test]
    fn the_restorer_is_found_in_the_list_and_on_hand_only_when_whole() {
        let listed = "libQnnHtp.so 4 aa\nrestorer.rten 28032973 bb\n";
        assert!(super::restorer_listed(listed));
        assert!(!super::restorer_listed("libQnnHtp.so 4 aa\n"));
        let size = |n: &str| (n == "restorer.rten").then_some(28032973);
        assert!(super::restorer_on_hand(listed, size, sums(listed)));
        assert!(!super::restorer_on_hand(listed, |_| Some(1), sums(listed)));
    }

    #[test]
    fn qwens_aligner_for_the_cpu_is_retired() {
        assert!(super::retired("qwen3-forced-aligner-0.6b.bin"));
        assert!(super::retired("qwen3-forced-aligner-0.6b.part"));
        assert!(super::retired("aligner.loading"));
        assert!(super::retired("qwen3-asr-0.6b.bin"));
        assert!(super::retired("whisper-base-encoder-int8.onnx"));
        assert!(super::retired("spleeter-4stems.safetensors"));
        assert!(super::retired("htdemucs.onnx"));
        assert!(!super::retired("npu-v75"));
        assert!(!super::retired("xplat"));
    }

    #[test]
    fn snapdragons_get_their_npus_parts_and_other_chips_the_gpus() {
        assert_eq!(super::parts("SM8550"), "v73");
        assert_eq!(super::parts("SM8650"), "v75");
        assert_eq!(super::parts("Tensor G3"), "tensor");
        assert_eq!(super::parts("Tensor G5"), "tensor");
        assert_eq!(super::parts("Tensor G2"), "gpu");
        assert_eq!(super::parts("s5e9945"), "gpu");
        assert_eq!(super::parts(""), "gpu");
    }

    /// A list naming Beat This!'s part and its binary has both fetched, with the runtime, before anything bigger,
    /// and the engine told of the folder once they are in.
    #[test]
    fn beat_part_comes_first() {
        let listed = "m8w.onnx 5 b\nlibQnnHtp.so 3 c\nbeatthis.bin 2 d\nbeatthis.onnx 1 e\nctc.bin 7 g\n";
        let (lines, first, small) = super::fetch_order(listed);
        let names: Vec<&str> = lines.iter().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(names, ["libQnnHtp.so", "beatthis.bin", "beatthis.onnx", "m8w.onnx", "ctc.bin"]);
        assert_eq!((first, small), (3, 4));
        assert!(names[..first].contains(&djsugar_engine::beatthis::PART));
    }

    /// HTDemucs's parts, retired for m8w, are never fetched.
    #[test]
    fn htdemucs_is_never_fetched() {
        let listed = "htdemucs.onnx 5 b\nhtdemucs.bin 5 c\nm8w.onnx 4 d\nm8w.bin 4 e\nbeatthis.bin 2 f\n";
        let (lines, _, _) = super::fetch_order(listed);
        assert!(lines.iter().all(|l| !l.starts_with("htdemucs")));
        assert_eq!(lines.len(), 3);
    }

    /// Parts kept whole on the phone are put to work from the kept list alone; a part of the wrong size (a cut
    /// download) or missing holds back only the stages that need it.
    #[test]
    fn kept_parts_work_without_the_network() {
        let listed = "libQnnHtp.so 3 c\nbeatthis.bin 2 d\nm8w.onnx 5 b\nctc.json 2 h\nctc.rten 6 i\n";
        let all = |n: &str| listed.lines().find(|l| l.starts_with(n))?.split(' ').nth(1)?.parse().ok();
        assert_eq!(super::on_hand(listed, all, sums(listed)), [true, true, true]);
        let no_ctc = |n: &str| if n == "ctc.rten" { Some(4) } else { all(n) };
        assert_eq!(super::on_hand(listed, no_ctc, sums(listed)), [true, true, false]);
        let no_stems = |n: &str| if n == "m8w.onnx" { None } else { all(n) };
        assert_eq!(super::on_hand(listed, no_stems, sums(listed)), [true, false, false]);
        let cut = |n: &str| if n == "beatthis.bin" { Some(1) } else { all(n) };
        assert_eq!(super::on_hand(listed, cut, sums(listed)), [false, false, false]);
        assert_eq!(super::on_hand("", all, sums("")), [false, false, false]);
        // A list for phones without an NPU: the GPU's parts and the aligner's CPU part.
        let gpu = "m8w.tflite 5 b\nctc.json 2 h\nctc.rten 6 i\n";
        let size = |n: &str| gpu.lines().find(|l| l.starts_with(n))?.split(' ').nth(1)?.parse().ok();
        assert_eq!(super::on_hand(gpu, size, sums(gpu)), [false, true, true]);
    }

    /// Qwen3-ForcedAligner's NPU parts, a gigabyte and more, are never fetched, and nothing waits for them: the CTC
    /// aligner runs once its own parts are in.
    #[test]
    fn qwens_parts_are_not_fetched() {
        let listed = "audio.onnx 9 a\nctc.bin 7 g\nm8w.onnx 5 b\nlibQnnHtp.so 3 c\nctc.json 2 h\naudio.bin 8 j\n\
                      text.onnx 9 f\ntext.bin 9 k\n";
        let (lines, first, small) = super::fetch_order(listed);
        let names: Vec<&str> = lines.iter().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(names, ["libQnnHtp.so", "m8w.onnx", "ctc.bin", "ctc.json"]);
        assert_eq!((first, small), (1, 2));
        let no_qwen = |n: &str| {
            if super::qwen(&n) {
                None
            } else {
                listed.lines().find(|l| l.starts_with(n))?.split(' ').nth(1)?.parse().ok()
            }
        };
        assert_eq!(super::on_hand(listed, no_qwen, sums(listed)), [true, true, true]);
    }

    /// Qwen's parts a phone fetched before, and the hashes kept beside them, are gone on the next launch, network or
    /// not; every other part stays.
    #[test]
    fn qwens_parts_already_fetched_are_removed() {
        let dir = std::env::temp_dir().join(format!("djsugar-forget-qwen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let qwens = ["audio.onnx", "audio.bin", "text.onnx", "text.bin", "audio.onnx.sha256", "text.bin.sha256"];
        let kept = ["list.txt", "libQnnHtp.so", "m8w.onnx", "ctc.rten", "ctc.rten.sha256"];
        for n in qwens.iter().chain(&kept) {
            std::fs::write(dir.join(n), n).unwrap();
        }
        super::forget_qwen(&dir);
        let mut left: Vec<String> =
            std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        let mut want = kept.map(String::from);
        want.sort();
        assert_eq!(left, want);
    }

    /// A model retrained to the very same size (DJ Sugar's own aligner: 113885321 bytes of int8 weights before and
    /// after) is fetched again when its list names a new hash, and is not taken as on hand meanwhile.
    #[test]
    fn a_part_of_the_same_size_with_a_new_hash_is_fetched_again() {
        let was = "libQnnHtp.so 3 c\nm8w.onnx 5 b\nctc.json 2 h\nctc.rten 6 old\n";
        let now = "libQnnHtp.so 3 c\nm8w.onnx 5 b\nctc.json 2 h\nctc.rten 6 new\n";
        let size = |n: &str| was.lines().find(|l| l.starts_with(n))?.split(' ').nth(1)?.parse().ok();
        assert!(super::current("ctc.rten 6 old", size, sums(was)));
        assert!(!super::current("ctc.rten 6 new", size, sums(was)));
        assert!(super::current("ctc.json 2 h", size, sums(was)));
        assert_eq!(super::on_hand(now, size, sums(was)), [true, true, false]);
        assert_eq!(super::on_hand(now, size, sums(now)), [true, true, true]);
        // A part with no hash kept for it is not taken on its size alone.
        assert!(!super::current("ctc.rten 6 old", size, |_: &str| None));
    }
}
