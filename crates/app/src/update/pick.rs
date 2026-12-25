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
    /// A package manager put it there, and updates it: its name and the command.
    Manager(&'static str, &'static str),
}

/// The release file of this system's build among `names`: `os` and `arch` as Rust names them, `abis` the ABIs an
/// Android device runs, its own first. The native build wins; an emulated one only where none is made: x86_64 on
/// Windows on Arm, an arm64 APK on an x86_64 Android that translates it, a universal disk image on either Mac.
pub fn asset(os: &str, arch: &str, abis: &[&str], names: &[&str]) -> Option<usize> {
    let find = |f: &dyn Fn(&str) -> bool| names.iter().position(|n| f(n));
    match os {
        "android" => {
            let own = match arch {
                "aarch64" => "arm64-v8a",
                "arm" => "armeabi-v7a",
                "x86" => "x86",
                _ => "x86_64",
            };
            let list: Vec<&str> = if abis.is_empty() { vec![own] } else { abis.to_vec() };
            // The one APK without an ABI in its name is the arm64 build.
            list.iter().find_map(|abi| {
                find(&|n| n.ends_with(&format!("android-{abi}.apk")))
                    .or_else(|| find(&|n| n == "djsugar-android.apk").filter(|_| *abi == "arm64-v8a"))
            })
        }
        "windows" => find(&|n| n.ends_with(&format!("windows-{arch}-setup.exe")))
            .or_else(|| find(&|n| n.ends_with("windows-x86_64-setup.exe")).filter(|_| arch == "aarch64")),
        "linux" => find(&|n| n.ends_with(&format!("linux-{arch}.AppImage"))),
        "macos" => {
            let chip = if arch == "aarch64" { "arm64" } else { arch };
            find(&|n| n.ends_with(&format!("macos-{chip}.dmg")))
                .or_else(|| find(&|n| n.ends_with("macos-universal.dmg")))
        }
        _ => None,
    }
}

/// The package manager that owns this copy, and the command that updates it: from `os`, the running file's path
/// `exe`, whether it runs in a Flatpak or a Snap, and `has`, whether a file exists (the managers' own records).
pub fn manager(
    os: &str,
    exe: &str,
    flatpak: bool,
    snap: bool,
    has: &dyn Fn(&str) -> bool,
) -> Option<(&'static str, &'static str)> {
    let exe = exe.replace('\\', "/").to_lowercase();
    match os {
        _ if flatpak => Some(("Flatpak", "flatpak update io.github.winnerspiros.djsugar")),
        _ if snap => Some(("Snap", "snap refresh djsugar")),
        "linux" if exe.starts_with("/nix/") => Some(("Nix", "nix profile upgrade djsugar")),
        "linux" if ["/usr/", "/opt/"].iter().any(|p| exe.starts_with(p)) => {
            Some(if has("/var/lib/dpkg/info/djsugar.list") {
                ("apt", "sudo apt update && sudo apt upgrade djsugar")
            } else if has("/usr/bin/dnf") {
                ("dnf", "sudo dnf upgrade djsugar")
            } else if has("/usr/bin/zypper") {
                ("zypper", "sudo zypper update djsugar")
            } else if has("/usr/bin/pacman") {
                ("pacman", "sudo pacman -Syu djsugar")
            } else {
                ("your package manager", "")
            })
        }
        "macos" if ["/cellar/", "/caskroom/", "/homebrew/"].iter().any(|p| exe.contains(p)) => {
            Some(("Homebrew", "brew upgrade --cask djsugar"))
        }
        "windows" if exe.contains("/winget/") => Some(("winget", "winget upgrade djsugar")),
        "windows" if exe.contains("/scoop/apps/") => Some(("Scoop", "scoop update djsugar")),
        _ => None,
    }
}

/// How a build is put in here: `appimage` when run from one, `managed` when a package manager owns the files,
/// `found` whether the release has a build for this system.
pub fn how(os: &str, appimage: bool, managed: Option<(&'static str, &'static str)>, found: bool) -> How {
    match (os, managed) {
        (_, Some((by, command))) => How::Manager(by, command),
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

/// Seconds since 1970 of an ISO 8601 time (`2026-12-25T15:18:51Z` or with a `+01:00` offset).
pub fn iso_secs(t: &str) -> Option<i64> {
    let num = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, s) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let rest = t.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let off = match rest.as_bytes().first() {
        None | Some(b'Z') => 0,
        Some(&sign) => {
            let k = if sign == b'-' { -1 } else { 1 };
            k * (rest.get(1..3)?.parse::<i64>().ok()? * 3600 + rest.get(4..6)?.parse::<i64>().ok()? * 60)
        }
    };
    // Days from the civil date, after Howard Hinnant's days_from_civil.
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (mo + if mo > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + s - off)
}

/// Whether the release is worth taking: another commit than this build's, and, where both dates are known, a
/// later one, so a nightly put back to an older commit is never installed over a newer build.
pub fn worth(own: Option<&str>, own_date: Option<&str>, theirs: &str, their_date: Option<&str>) -> bool {
    let later = match (own_date.and_then(iso_secs), their_date.and_then(iso_secs)) {
        (Some(o), Some(t)) => t > o,
        _ => true,
    };
    newer(own, theirs) && later
}

/// Whether a download of `size` bytes fits in `free`: twice its size, room for the file and what it is put in as.
pub fn room(free: Option<u64>, size: u64) -> bool {
    free.is_none_or(|f| f >= size.saturating_mul(2))
}

/// The free bytes `df -Pk` reports for its one folder.
pub fn df_free(out: &str) -> Option<u64> {
    let line = out.lines().nth(1)?;
    line.split_whitespace().nth(3)?.parse::<u64>().ok().map(|k| k * 1024)
}

/// When GitHub may be asked again after a limit at `now`: its `retry-after` seconds, else its reset time, kept
/// within a minute and an hour of now so a clock set wrong on either side cannot stop the looks for long.
pub fn wait_until(now: u64, retry_after: Option<u64>, reset: Option<u64>) -> u64 {
    let wait = retry_after.or_else(|| reset.map(|r| r.saturating_sub(now))).unwrap_or(3600);
    now + wait.clamp(60, 3600)
}

/// Whether a file in the updates folder is a stage no longer wanted: a build's file or a download of one, other
/// than `keep`'s (the one this release brings; None when it brings none).
pub fn stale(file: &str, keep: Option<&str>) -> bool {
    let staged = [".apk", ".exe", ".dmg", ".AppImage", ".part"].iter().any(|e| file.ends_with(e));
    staged && keep.is_none_or(|k| file != k && file != format!("{k}.part"))
}

/// What a Windows installer's exit code says, by Inno Setup's codes; None when it went in.
pub fn installer_said(code: i32) -> Option<String> {
    match code {
        0 => None,
        2 | 5 => Some("The install was cancelled; tap to try again".into()),
        _ => Some(format!("The installer stopped (code {code}); this build is unchanged")),
    }
}

/// What Android's package installer status says, by PackageInstaller's codes; None when it went in.
pub fn android_said(status: i32) -> Option<String> {
    match status {
        0 => None,
        3 => Some("The install was cancelled; tap to try again".into()),
        -100 => Some("Allow DJ Sugar to install apps (once) so its updates go in by themselves; tap to allow".into()),
        -101 => Some("This build is signed by another key than the app; not installed".into()),
        -102 => Some("This build is not newer than the one installed; not installed".into()),
        -103 => Some("Android wants a tap for this install; tap Install".into()),
        -104 => Some("The downloaded build could not be read; tap to try again".into()),
        -106 => Some("The install helper did not put it in (see the log); tap to try again".into()),
        2 => Some("Android blocked the install (Samsung Auto Blocker?): turn on Silent updates in Settings".into()),
        6 => Some("Not enough room for the install".into()),
        4 | 5 | 7 => Some(format!("Android refused the install ({status}); tap to try again")),
        _ => Some(format!("The install did not finish ({status}); tap to try again")),
    }
}

/// The card's line while silent updates are off.
pub const SILENT_OFF: &str = "To install updates with no tap (where the phone blocks app installs), turn on Silent \
                              updates in Settings";

/// The card's line when silent updates cannot come back on by themselves, with every way that works.
pub const SILENT_NEEDS: &str = "Silent updates need wireless debugging once after a restart: join any Wi-Fi or hotspot \
                                (no internet needed), or plug into a computer, or another phone with an adb app over \
                                a USB cable";

/// The card's line when adb is off, as Samsung Auto Blocker's maximum restrictions leave it.
pub const NO_ADB: &str = "Silent updates cannot work while Samsung Auto Blocker is on Maximum restrictions (it turns \
                          off USB debugging); installs ask Android instead";

/// Seconds with nothing playing or recording before auto update installs while the app is in front.
#[cfg(any(target_os = "android", test))]
pub const QUIET: u64 = 180;

/// Whether auto update may install now: never over music or a recording (the install ends the app), at once in
/// the background, and in front only after [`QUIET`] seconds of quiet.
#[cfg(any(target_os = "android", test))]
pub fn may_install(auto: bool, busy: bool, fore: bool, quiet: u64) -> bool {
    auto && !busy && (!fore || quiet >= QUIET)
}

/// Above this many bytes a download waits while the device is hot or low on battery.
pub const SMALL: u64 = 8 << 20;

/// Whether a download of `size` may go now, on any network: `hot`, or `low` on battery, leave big ones for later.
pub fn may_fetch(size: u64, hot: bool, low: bool) -> Result<(), &'static str> {
    let big = size > SMALL;
    if big && hot {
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
        let none: [&str; 0] = [];
        assert_eq!(asset("android", "aarch64", &none, &NIGHTLY), Some(0));
        assert_eq!(asset("android", "x86_64", &none, &NIGHTLY), None, "the APK is arm64 only");
        assert_eq!(asset("android", "x86_64", &["x86_64", "arm64-v8a"], &NIGHTLY), Some(0), "translated arm64");
        assert_eq!(asset("linux", "x86_64", &none, &NIGHTLY), Some(2));
        assert_eq!(asset("linux", "aarch64", &none, &NIGHTLY), None);
        assert_eq!(asset("macos", "aarch64", &none, &NIGHTLY), Some(3));
        assert_eq!(asset("macos", "x86_64", &none, &NIGHTLY), None, "an Intel Mac cannot run the arm64 build");
        assert_eq!(asset("windows", "x86_64", &none, &NIGHTLY), Some(4));
        assert_eq!(asset("windows", "aarch64", &none, &NIGHTLY), Some(4), "Windows on Arm runs x86_64");
        assert_eq!(asset("ios", "aarch64", &none, &NIGHTLY), None);
        let all = [
            "djsugar-android-x86_64.apk",
            "djsugar-windows-aarch64-setup.exe",
            "djsugar-android.apk",
            "djsugar-android-armeabi-v7a.apk",
            "djsugar-macos-universal.dmg",
            "djsugar-linux-aarch64.AppImage",
            "djsugar-windows-x86_64-setup.exe",
        ];
        assert_eq!(asset("android", "x86_64", &["x86_64", "arm64-v8a"], &all), Some(0), "native first");
        assert_eq!(asset("android", "arm", &["armeabi-v7a"], &all), Some(3));
        assert_eq!(asset("android", "aarch64", &["arm64-v8a", "armeabi-v7a"], &all), Some(2));
        assert_eq!(asset("windows", "aarch64", &none, &all), Some(1));
        assert_eq!(asset("windows", "x86_64", &none, &all), Some(6));
        assert_eq!(asset("macos", "x86_64", &none, &all), Some(4));
        assert_eq!(asset("macos", "aarch64", &none, &all), Some(4));
        assert_eq!(asset("linux", "aarch64", &none, &all), Some(5));
    }

    #[test]
    fn a_package_manager_is_named_with_its_command() {
        let no = |_: &str| false;
        assert_eq!(manager("linux", "/app/bin/djsugar", true, false, &no).map(|m| m.0), Some("Flatpak"));
        assert_eq!(manager("linux", "/home/a/DJ.AppImage", false, false, &no), None);
        let deb = |p: &str| p == "/var/lib/dpkg/info/djsugar.list";
        assert_eq!(manager("linux", "/usr/bin/djsugar", false, false, &deb).map(|m| m.0), Some("apt"));
        assert_eq!(manager("linux", "/usr/bin/djsugar", false, false, &no).map(|m| m.1), Some(""));
        let brew = "/opt/homebrew/Caskroom/djsugar/1/DJ Sugar.app/Contents/MacOS/djsugar";
        assert_eq!(manager("macos", brew, false, false, &no).map(|m| m.1), Some("brew upgrade --cask djsugar"));
        let scoop = r"C:\Users\a\scoop\apps\djsugar\current\djsugar.exe";
        assert_eq!(manager("windows", scoop, false, false, &no).map(|m| m.0), Some("Scoop"));
        assert_eq!(manager("windows", r"C:\Program Files\DJ Sugar\djsugar.exe", false, false, &no), None);
    }

    #[test]
    fn only_a_later_build_is_taken() {
        assert_eq!(iso_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_secs("2026-12-25T15:18:51Z"), iso_secs("2026-12-25T16:18:51+01:00"));
        assert_eq!(iso_secs("2000-03-01T00:00:00Z"), Some(951_868_800));
        let (a, b) = (Some("2026-12-25T10:00:00Z"), Some("2026-12-24T10:00:00Z"));
        assert!(worth(Some("aaaaaaa"), b, "bbbbbbb", a));
        assert!(!worth(Some("aaaaaaa"), a, "bbbbbbb", b), "an older nightly is not put over a newer build");
        assert!(worth(Some("aaaaaaa"), None, "bbbbbbb", a), "no date: another commit is enough");
    }

    #[test]
    fn room_limits_and_stale_stages() {
        assert!(room(Some(200), 100) && !room(Some(199), 100) && room(None, 100));
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 100 50 42 55% /\n";
        assert_eq!(df_free(df), Some(42 * 1024));
        assert_eq!(wait_until(1000, Some(30), None), 1060, "at least a minute");
        assert_eq!(wait_until(1000, None, Some(1600)), 1600);
        assert_eq!(wait_until(1000, None, Some(999_999)), 4600, "a far clock waits an hour at most");
        assert!(stale("ab-djsugar.apk.part", Some("cd-djsugar.apk")));
        assert!(!stale("cd-djsugar.apk.part", Some("cd-djsugar.apk")));
        assert!(stale("cd-djsugar.apk", None) && !stale("release.json", None));
        assert_eq!(installer_said(0), None);
        assert!(installer_said(2).is_some_and(|m| m.contains("cancelled")));
        assert!(android_said(3).is_some() && android_said(0).is_none());
        assert!(android_said(-101).is_some_and(|m| m.contains("key")));
    }

    #[test]
    fn auto_install_waits_for_quiet() {
        assert!(!may_install(false, false, false, 999));
        assert!(!may_install(true, true, false, 999));
        assert!(may_install(true, false, false, 0));
        assert!(!may_install(true, false, true, QUIET - 1));
        assert!(may_install(true, false, true, QUIET));
    }

    #[test]
    fn the_way_in_follows_the_system() {
        assert_eq!(how("windows", false, None, true), How::Run);
        assert_eq!(how("android", false, None, true), How::Apk);
        assert_eq!(how("linux", true, None, true), How::Swap);
        assert_eq!(how("linux", false, None, true), How::Page);
        assert_eq!(how("linux", false, Some(("Flatpak", "f")), true), How::Manager("Flatpak", "f"));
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
        assert!(may_fetch(1000, true, true).is_ok(), "small lists come anyway");
        assert!(may_fetch(SMALL + 1, false, false).is_ok(), "mobile data holds nothing back");
        assert!(may_fetch(SMALL + 1, true, false).is_err());
        assert!(may_fetch(SMALL + 1, false, true).is_err());
    }

    #[test]
    fn sizes_times_and_notes_read_well() {
        assert_eq!(size(33_147_292), "31.6 MB");
        assert_eq!(size(2048), "2 KB");
        assert_eq!(ago(1000, 1000 - 125), "2 min ago");
        assert_eq!(changes("# Head\n- One\n\n* Two\nThree", 2), ["One", "Two"]);
    }
}
