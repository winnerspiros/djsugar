//! What an update needs and which file this device takes: no I/O here, so it is tested on its own.

/// What putting an update in takes: nothing (it goes in while the music plays), a restart, or a new build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Live,
    Restart,
    Reinstall,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Live, Tier::Restart, Tier::Reinstall];

    /// The tier's heading and what it means, as the About page shows them.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Tier::Live => ("GOES IN NOW", "No stop: a model swaps at the next song"),
            Tier::Restart => ("ON THE NEXT START", "Finishes when the app opens again"),
            Tier::Reinstall => ("NEW BUILD", "Installs over this one"),
        }
    }
}

/// How this copy of the app takes a new build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The installer is run and the app closes for it (Windows).
    Run,
    /// The system's package installer is handed the APK (Android).
    Apk,
    /// The AppImage is written over where it lies, then a restart (Linux).
    Swap,
    /// The disk image is opened to drag the app over (macOS).
    Image,
    /// The release page opens: this system lets no app install itself, or no build is made for it.
    Page,
    /// A package manager put it there, and updates it.
    Manager(&'static str),
}

/// The release file of this system's build among `names`: `os` and `arch` as Rust names them. A Windows on Arm
/// runs the x86_64 build where none is made for it; a Mac only its own chip's.
pub fn asset(os: &str, arch: &str, names: &[&str]) -> Option<usize> {
    let find = |f: &dyn Fn(&str) -> bool| names.iter().position(|n| f(n));
    match os {
        "android" => {
            let abi = match arch {
                "aarch64" => "arm64-v8a",
                "arm" => "armeabi-v7a",
                "x86" => "x86",
                _ => "x86_64",
            };
            // The one APK without an ABI in its name is the arm64 build.
            find(&|n| n.ends_with(".apk") && n.contains(abi))
                .or_else(|| find(&|n| n == "djsugar-android.apk").filter(|_| arch == "aarch64"))
        }
        "windows" => find(&|n| n.ends_with("-setup.exe") && n.contains(&format!("windows-{arch}"))).or_else(|| {
            find(&|n| n.ends_with("-setup.exe") && n.contains("windows-x86_64")).filter(|_| arch == "aarch64")
        }),
        "linux" => find(&|n| n.ends_with(".AppImage") && n.contains(&format!("linux-{arch}"))),
        "macos" => {
            let chip = if arch == "aarch64" { "arm64" } else { arch };
            find(&|n| n.ends_with(".dmg") && n.contains(&format!("macos-{chip}")))
        }
        _ => None,
    }
}

/// How a build is put in here: `appimage` when run from one, `managed` when a package manager owns the files,
/// `found` whether the release has a build for this system.
pub fn how(os: &str, appimage: bool, managed: Option<&'static str>, found: bool) -> How {
    match (os, managed) {
        (_, Some(by)) => How::Manager(by),
        _ if !found => How::Page,
        ("windows", _) => How::Run,
        ("android", _) => How::Apk,
        ("linux", _) if appimage => How::Swap,
        ("macos", _) => How::Image,
        _ => How::Page,
    }
}

/// The tier a new build takes when put in `how`: an AppImage written over only needs the app opened again.
pub fn build_tier(how: How) -> Tier {
    if how == How::Swap { Tier::Restart } else { Tier::Reinstall }
}

/// A model's part by name: a runtime library is loaded into the app for good and swaps only on a restart; a
/// model's weights are loaded for each song and go in at the next.
pub fn part_tier(name: &str) -> Tier {
    let lib = name.starts_with("lib")
        || name.contains("onnxruntime")
        || [".so", ".dll", ".dylib"].iter().any(|e| name.ends_with(e));
    if lib { Tier::Restart } else { Tier::Live }
}

/// Seconds between looks for updates by themselves.
pub const EVERY: u64 = 6 * 3600;

/// Whether to look now: asked for, or by itself and [`EVERY`] has passed since `last` (a clock put back counts too).
pub fn due(now: u64, last: Option<u64>, asked: bool) -> bool {
    asked || last.is_none_or(|t| now < t || now - t >= EVERY)
}

/// Whether the release's commit `theirs` is another build than this one's `own`: a build made on a desk has no
/// commit and is never replaced.
pub fn newer(own: Option<&str>, theirs: &str) -> bool {
    own.is_some_and(|o| !o.is_empty() && !theirs.is_empty() && !theirs.starts_with(o) && !o.starts_with(theirs))
}

/// Above this many bytes a download waits for Wi-Fi when mobile data is kept for small ones.
pub const SMALL: u64 = 8 << 20;

/// Whether a download of `size` may go now: `metered` on mobile data, `data` whether big ones may use it, `hot` or
/// `low` on battery leave the big ones for later.
pub fn may_fetch(size: u64, metered: bool, data: bool, hot: bool, low: bool) -> Result<(), &'static str> {
    let big = size > SMALL;
    if big && metered && !data {
        Err("Waits for Wi-Fi")
    } else if big && hot {
        Err("Waits for the device to cool")
    } else if big && low {
        Err("Waits for the charger")
    } else {
        Ok(())
    }
}

/// Bytes as the DJ reads them.
pub fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / f64::from(1u32 << 30)),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1u32 << 20)),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{b} B"),
    }
}

/// How long ago `then` was, at `now`, in seconds since 1970.
pub fn ago(now: u64, then: u64) -> String {
    match now.saturating_sub(then) {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    }
}

/// The first lines of release notes worth showing: the changes, each as one line, at most `n`.
pub fn changes(notes: &str, n: usize) -> Vec<String> {
    let lines = notes.lines().map(|l| l.trim().trim_start_matches(['-', '*', '•']).trim());
    lines.filter(|l| !l.is_empty() && !l.starts_with('#')).take(n).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NIGHTLY: [&str; 5] = [
        "djsugar-android.apk",
        "djsugar-ios.ipa",
        "djsugar-linux-x86_64.AppImage",
        "djsugar-macos-arm64.dmg",
        "djsugar-windows-x86_64-setup.exe",
    ];

    #[test]
    fn each_system_takes_its_own_build() {
        assert_eq!(asset("android", "aarch64", &NIGHTLY), Some(0));
        assert_eq!(asset("android", "x86_64", &NIGHTLY), None, "the APK is arm64 only");
        assert_eq!(asset("linux", "x86_64", &NIGHTLY), Some(2));
        assert_eq!(asset("linux", "aarch64", &NIGHTLY), None);
        assert_eq!(asset("macos", "aarch64", &NIGHTLY), Some(3));
        assert_eq!(asset("macos", "x86_64", &NIGHTLY), None, "an Intel Mac cannot run the arm64 build");
        assert_eq!(asset("windows", "x86_64", &NIGHTLY), Some(4));
        assert_eq!(asset("windows", "aarch64", &NIGHTLY), Some(4), "Windows on Arm runs x86_64");
        assert_eq!(asset("ios", "aarch64", &NIGHTLY), None);
        let more = ["djsugar-android-x86_64.apk", "djsugar-windows-aarch64-setup.exe", "djsugar-android.apk"];
        assert_eq!(asset("android", "x86_64", &more), Some(0));
        assert_eq!(asset("windows", "aarch64", &more), Some(1));
    }

    #[test]
    fn the_way_in_follows_the_system() {
        assert_eq!(how("windows", false, None, true), How::Run);
        assert_eq!(how("android", false, None, true), How::Apk);
        assert_eq!(how("linux", true, None, true), How::Swap);
        assert_eq!(how("linux", false, None, true), How::Page);
        assert_eq!(how("linux", false, Some("Flatpak"), true), How::Manager("Flatpak"));
        assert_eq!(how("macos", false, None, true), How::Image);
        assert_eq!(how("ios", false, None, false), How::Page);
        assert_eq!(build_tier(How::Swap), Tier::Restart);
        assert_eq!(build_tier(How::Apk), Tier::Reinstall);
    }

    #[test]
    fn runtimes_wait_for_a_restart_and_weights_do_not() {
        assert_eq!(part_tier("libQnnHtp.so"), Tier::Restart);
        assert_eq!(part_tier("onnxruntime.dll"), Tier::Restart);
        assert_eq!(part_tier("m8w.onnx"), Tier::Live);
        assert_eq!(part_tier("ctc.rten"), Tier::Live);
    }

    #[test]
    fn looks_come_six_hours_apart_or_when_asked() {
        assert!(due(100, None, false));
        assert!(!due(EVERY, Some(1), false));
        assert!(due(EVERY + 1, Some(1), false));
        assert!(due(5, Some(1), true));
        assert!(due(5, Some(10), false), "a clock put back");
    }

    #[test]
    fn a_desk_build_is_never_replaced() {
        assert!(!newer(None, "80b0df6"));
        assert!(!newer(Some("80b0df6fe0a9"), "80b0df6"));
        assert!(newer(Some("1234567"), "80b0df6fe0a9"));
    }

    #[test]
    fn big_downloads_wait_for_wifi_cool_and_charge() {
        assert!(may_fetch(1000, true, false, true, true).is_ok(), "small lists come anyway");
        assert_eq!(may_fetch(SMALL + 1, true, false, false, false), Err("Waits for Wi-Fi"));
        assert!(may_fetch(SMALL + 1, true, true, false, false).is_ok());
        assert!(may_fetch(SMALL + 1, false, false, true, false).is_err());
    }

    #[test]
    fn sizes_times_and_notes_read_well() {
        assert_eq!(size(33_147_292), "31.6 MB");
        assert_eq!(size(2048), "2 KB");
        assert_eq!(ago(1000, 1000 - 125), "2 min ago");
        assert_eq!(changes("# Head\n- One\n\n* Two\nThree", 2), ["One", "Two"]);
    }
}
