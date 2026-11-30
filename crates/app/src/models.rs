//! The engine's models (stem separation, the listening for lyrics), downloaded the first time one is needed.

const URL: &str = "https://github.com/winnerspiros/djsugar/releases/download/stem-models";

/// Lets the engine fetch a model it lacks, checked against the hash it knows it by.
/// Has the models the settings call for on hand before a track needs them, quietly.
pub fn ready(stems: bool, lyrics: bool) {
    std::thread::spawn(move || {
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

/// The model being downloaded, what it is for, and its bytes so far of all: shown as a bar while it comes.
static GETTING: std::sync::Mutex<Option<(&'static str, u64, u64)>> = std::sync::Mutex::new(None);

/// What a model is for, in words.
fn purpose(name: &str) -> &'static str {
    if name.starts_with("spleeter") || name.starts_with("scnet") { "the stems model" } else { "a lyrics model" }
}

/// The download under way, if any: what for, bytes so far and in all (0 while unknown).
pub fn getting() -> Option<(&'static str, u64, u64)> {
    *GETTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn set_getting(v: Option<(&'static str, u64, u64)>) {
    *GETTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = v;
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
