//! The engine's models (stem separation, the listening for lyrics), downloaded the first time one is needed.

const URL: &str = "https://github.com/winnerspiros/djsugar/releases/download/stem-models";

/// Lets the engine fetch a model it lacks, checked against the hash it knows it by.
/// Has the models the settings call for on hand before a track needs them, quietly.
pub fn ready(stems: bool, lyrics: bool) {
    std::thread::spawn(move || {
        forget_retired();
        let got = [stems.then(djsugar_engine::separation::fetch), lyrics.then(djsugar_engine::word_timing::fetch)];
        for (what, got) in ["stems", "lyrics"].into_iter().zip(got) {
            match got {
                Some(Ok(())) => crate::log::note(&format!("the {what} model is on hand")),
                Some(Err(why)) => crate::log::note(&format!("the {what} model: {why}")),
                None => {}
            }
        }
    });
}

/// Removes models the app no longer runs (SCNet, the Qwen3-ASR recognizers, the full-precision Whisper encoder and
/// the decoder that kept what it had read): gigabytes otherwise left behind.
fn forget_retired() {
    let Some(dir) = djsugar_engine::separation::models_dir() else { return };
    let Ok(read) = std::fs::read_dir(&dir) else { return };
    for e in read.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("scnet")
            || name.starts_with("stems.")
            || name.starts_with("qwen3-asr")
            || name == "whisper-base-decoder.onnx"
            || name == "whisper-base-encoder.onnx"
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The model being downloaded, what it is for, and its bytes so far of all: shown as a bar while it comes.
static GETTING: std::sync::Mutex<Option<(&'static str, u64, u64)>> = std::sync::Mutex::new(None);

/// What a model is for, in words.
fn purpose(name: &str) -> &'static str {
    if name.starts_with("spleeter") { "the stems model" } else { "a lyrics model" }
}

/// The download under way, if any: what for, bytes so far and in all (0 while unknown).
pub fn getting() -> Option<(&'static str, u64, u64)> {
    *GETTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn set_getting(v: Option<(&'static str, u64, u64)>) {
    *GETTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = v;
}

/// The parts this phone's chip gets: its Hexagon NPU generation's on Snapdragons the NPU parts are built for, else
/// those for LiteRT's GPU delegate alone (Tensor, Exynos, Dimensity and older Snapdragons).
#[cfg(any(target_os = "android", test))]
fn parts(soc: &str) -> &'static str {
    match soc {
        "SM8450" | "SM8475" | "SM7450" | "SM7475" => "v69",
        "SM8550" | "SM8635" | "QCS8550" => "v73",
        "SM8650" => "v75",
        "SM8750" => "v79",
        "SM8850" => "v81",
        _ => "gpu",
    }
}

/// This phone's chip, as Android names it.
#[cfg(target_os = "android")]
fn soc() -> String {
    let out = std::process::Command::new("getprop").arg("ro.soc.model").output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

/// The NPU list's lines in the order they are fetched, with how many come before Beat This! can run (the runtime and
/// its part, a few megabytes, first: beat finding is the busiest CPU work), before stems can (all but the aligners),
/// and before DJ Sugar's own aligner can (its parts, a few hundred megabytes, ahead of Qwen's gigabyte and more).
#[cfg(any(target_os = "android", test))]
fn fetch_order(listed: &str) -> (Vec<&str>, usize, usize, usize) {
    let aligner = |l: &&str| l.starts_with("audio") || l.starts_with("text");
    let ctc = |l: &&str| l.starts_with(djsugar_engine::aligner::CTC_PARTS);
    let mut lines: Vec<&str> = listed.lines().filter(|l| !aligner(l) && !ctc(l)).collect();
    let beats = |l: &&str| l.starts_with("lib") || l.starts_with("beatthis");
    lines.sort_by_key(|l| !beats(l));
    let first = lines.iter().filter(|l| beats(l)).count();
    let small = lines.len();
    lines.extend(listed.lines().filter(ctc));
    let own = lines.len();
    lines.extend(listed.lines().filter(aligner));
    (lines, first, small, own)
}

/// Which of the kept list's stages can run now from the parts already on the phone, before any network: Beat
/// This!, stems, DJ Sugar's own aligner, Qwen's, each once every part it needs is whole (its size as listed).
#[cfg(any(target_os = "android", test))]
fn on_hand(listed: &str, size: impl Fn(&str) -> Option<u64>) -> [bool; 4] {
    let (lines, first, small, own) = fetch_order(listed);
    let whole = |l: &&str| match l.split(' ').collect::<Vec<_>>()[..] {
        [name, ..] if name.starts_with("scnet") || name.starts_with("stems.") => true,
        [name, listed, _] => size(name).is_some_and(|got| listed.parse() == Ok(got)),
        _ => true,
    };
    let upto = |n: usize| !lines.is_empty() && lines[..n].iter().all(whole);
    [first > 0 && upto(first), upto(small), own > small && upto(own), upto(lines.len())]
}

/// Has the aligner's NPU parts and their runtime for this phone on hand, quietly, and hands them to the engine.
/// Each file comes once, checked against the list's hash; a phone without a supported NPU gets the GPU's parts.
#[cfg(target_os = "android")]
pub fn npu() {
    const NPU: &str = "https://github.com/winnerspiros/djsugar/releases/download/npu";
    std::thread::spawn(|| {
        let got = (|| -> Result<std::path::PathBuf, String> {
            let v = parts(&soc());
            crate::log::note(&format!("the NPU: getting the parts for {v}"));
            let dir = djsugar_engine::cache::models_dir().ok_or("no folder")?.join(format!("npu-{v}"));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let list = dir.join("list.txt");
            if crate::trial::marked() {
                take_pushed(v, &dir);
            }
            // The parts kept from an earlier run go to work at once, before and without the network.
            let size = |name: &str| std::fs::metadata(dir.join(name)).ok().map(|m| m.len());
            if let Ok(kept) = std::fs::read_to_string(&list) {
                let [beats, stems, own, all] = on_hand(&kept, size);
                if beats {
                    djsugar_engine::beatthis::set_npu(dir.clone());
                }
                if stems {
                    djsugar_engine::separation::set_npu(dir.clone());
                }
                if own {
                    djsugar_engine::aligner::set_ctc(dir.clone());
                }
                if all {
                    djsugar_engine::aligner::set_npu(dir.clone());
                }
                crate::log::note(&format!(
                    "the NPU: parts on hand before the network: beats {beats}, stems {stems}, own aligner {own}, \
                     aligner {all}"
                ));
            }
            let fresh = list.with_extension("part");
            let got = sugar_net::http::download(&format!("{NPU}/npu-{v}.txt"), &[], &fresh, None, 1, &|_, _| true);
            if let Err(e) = got {
                let _ = std::fs::remove_file(&fresh);
                return Err(format!("network: {e}; the parts on hand stay in use"));
            }
            std::fs::rename(&fresh, &list).map_err(|e| e.to_string())?;
            // The runtime and HTDemucs for stems (tens of megabytes) come before the aligner's gigabyte, and run as
            // soon as they are here.
            let listed = std::fs::read_to_string(&list).map_err(|e| e.to_string())?;
            let (lines, first, small, own) = fetch_order(&listed);
            let lines_in_all = lines.len();
            for (k, line) in lines.into_iter().enumerate() {
                if k == first {
                    djsugar_engine::beatthis::set_npu(dir.clone());
                }
                if k == small {
                    djsugar_engine::separation::set_npu(dir.clone());
                }
                if k == own && own > small {
                    djsugar_engine::aligner::set_ctc(dir.clone());
                }
                let [name, size, hash] = line.split(' ').collect::<Vec<_>>()[..] else { continue };
                // Parts of models the app no longer runs stay listed in the release; they are not fetched.
                if name.starts_with("scnet") || name.starts_with("stems.") {
                    let _ = std::fs::remove_file(dir.join(name));
                    continue;
                }
                let to = dir.join(name);
                if std::fs::metadata(&to).is_ok_and(|m| m.len().to_string() == size) {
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
                std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
                crate::log::note(&format!("the NPU: {name} downloaded in {} s", began.elapsed().as_secs()));
            }
            djsugar_engine::beatthis::set_npu(dir.clone());
            if own == lines_in_all && own > small {
                djsugar_engine::aligner::set_ctc(dir.clone());
            }
            Ok(dir)
        })();
        match got {
            Ok(dir) => {
                crate::log::note("the NPU parts are on hand");
                djsugar_engine::aligner::set_npu(dir);
            }
            Err(why) => crate::log::note(&format!("the NPU: {why}")),
        }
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

pub fn install() {
    djsugar_engine::separation::set_fetch(Box::new(|name, hash, to| {
        let what = purpose(name);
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
    #[test]
    fn snapdragons_get_their_npus_parts_and_other_chips_the_gpus() {
        assert_eq!(super::parts("SM8550"), "v73");
        assert_eq!(super::parts("SM8650"), "v75");
        assert_eq!(super::parts("Tensor G3"), "gpu");
        assert_eq!(super::parts("s5e9945"), "gpu");
        assert_eq!(super::parts(""), "gpu");
    }

    /// A list naming Beat This!'s part and its binary has both fetched, with the runtime, before anything bigger,
    /// and the engine told of the folder once they are in.
    #[test]
    fn beat_part_comes_first() {
        let listed =
            "audio.onnx 9 a\nhtdemucs.onnx 5 b\nlibQnnHtp.so 3 c\nbeatthis.bin 2 d\nbeatthis.onnx 1 e\ntext.onnx 9 f\n";
        let (lines, first, small, own) = super::fetch_order(listed);
        let names: Vec<&str> = lines.iter().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(
            names,
            ["libQnnHtp.so", "beatthis.bin", "beatthis.onnx", "htdemucs.onnx", "audio.onnx", "text.onnx"]
        );
        assert_eq!((first, small, own), (3, 4, 4));
        assert!(names[..first].contains(&djsugar_engine::beatthis::PART));
    }

    /// Parts kept whole on the phone are put to work from the kept list alone; a part of the wrong size (a cut
    /// download) or missing holds back only the stages that need it.
    #[test]
    fn kept_parts_work_without_the_network() {
        let listed = "libQnnHtp.so 3 c\nbeatthis.bin 2 d\nhtdemucs.onnx 5 b\naudio.onnx 9 a\ntext.onnx 9 f\n";
        let all = |n: &str| listed.lines().find(|l| l.starts_with(n))?.split(' ').nth(1)?.parse().ok();
        assert_eq!(super::on_hand(listed, all), [true, true, false, true]);
        let no_text = |n: &str| if n == "text.onnx" { Some(4) } else { all(n) };
        assert_eq!(super::on_hand(listed, no_text), [true, true, false, false]);
        let no_stems = |n: &str| if n == "htdemucs.onnx" { None } else { all(n) };
        assert_eq!(super::on_hand(listed, no_stems), [true, false, false, false]);
        let cut = |n: &str| if n == "beatthis.bin" { Some(1) } else { all(n) };
        assert_eq!(super::on_hand(listed, cut), [false, false, false, false]);
        assert_eq!(super::on_hand("", all), [false, false, false, false]);
    }

    /// DJ Sugar's own aligner's parts come after stems and before Qwen's gigabyte, and it runs once they are in,
    /// whether Qwen's are or not.
    #[test]
    fn the_own_aligner_comes_before_qwens() {
        let listed = "audio.onnx 9 a\nctc.bin 7 g\nhtdemucs.onnx 5 b\nlibQnnHtp.so 3 c\nctc.json 2 h\nctc.rten 6 i\n\
                      text.onnx 9 f\n";
        let (lines, first, small, own) = super::fetch_order(listed);
        let names: Vec<&str> = lines.iter().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(
            names,
            ["libQnnHtp.so", "htdemucs.onnx", "ctc.bin", "ctc.json", "ctc.rten", "audio.onnx", "text.onnx"]
        );
        assert_eq!((first, small, own), (1, 2, 5));
        let all = |n: &str| listed.lines().find(|l| l.starts_with(n))?.split(' ').nth(1)?.parse().ok();
        let no_qwen = |n: &str| if n == "text.onnx" { None } else { all(n) };
        assert_eq!(super::on_hand(listed, no_qwen), [true, true, true, false]);
        let no_ctc = |n: &str| if n == "ctc.rten" { None } else { all(n) };
        assert_eq!(super::on_hand(listed, no_ctc), [true, true, false, false]);
        // A list for phones without an NPU: the GPU's parts and the aligner's CPU part.
        let gpu = "htdemucs.tflite 5 b\nctc.json 2 h\nctc.rten 6 i\n";
        let size = |n: &str| gpu.lines().find(|l| l.starts_with(n))?.split(' ').nth(1)?.parse().ok();
        assert_eq!(super::on_hand(gpu, size), [false, true, true, true]);
    }
}
