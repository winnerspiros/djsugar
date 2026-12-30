//! Opening the app when a controller is plugged in, while its setting is on. Android and a Mac start the app
//! themselves for the devices they are told of; Windows and Linux start a small watcher at login, this same program
//! run with `--watch`, which opens the app. Only devices a mapping is for, or class-compliant MIDI ones, count.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::path::{Path, PathBuf};

/// What the watcher is started with.
#[cfg(any(target_os = "linux", windows, all(test, not(any(target_os = "android", target_os = "ios")))))]
const WATCH: &str = "--watch";
/// What a Mac's launch agent starts the app with, for it to take the system's event.
#[cfg(any(target_os = "macos", all(test, not(any(target_os = "android", target_os = "ios")))))]
const WOKEN: &str = "--woken";
#[cfg(any(target_os = "macos", all(test, not(any(target_os = "android", target_os = "ios")))))]
const LABEL: &str = "app.djsugar.plugged";

/// What tells the system to start the watcher, or the app, at a plug.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Debug, PartialEq, Eq)]
enum Entry {
    /// A file put in place: an autostart entry or a launch agent.
    #[cfg(any(not(windows), all(test, not(any(target_os = "android", target_os = "ios")))))]
    File(PathBuf, String),
    /// A value under the user's Run key: its name and command.
    #[cfg(any(windows, all(test, not(any(target_os = "android", target_os = "ios")))))]
    RunKey(&'static str, String),
}

#[cfg(any(target_os = "linux", all(test, not(any(target_os = "android", target_os = "ios")))))]
fn linux_entry(config: &Path, exe: &Path) -> Entry {
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=DJ Sugar controller watch\nExec=\"{}\" {WATCH}\nNoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        exe.display()
    );
    Entry::File(config.join("autostart/djsugar-watch.desktop"), text)
}

#[cfg(any(windows, all(test, not(any(target_os = "android", target_os = "ios")))))]
fn windows_entry(exe: &Path) -> Entry {
    Entry::RunKey("DJ Sugar controller watch", format!("\"{}\" {WATCH}", exe.display()))
}

/// A launch agent started by IOKit for each USB device the mappings are for, and any USB MIDI interface.
#[cfg(any(target_os = "macos", all(test, not(any(target_os = "android", target_os = "ios")))))]
fn mac_entry(home: &Path, exe: &Path, known: &[(u16, u16)]) -> Entry {
    use djsugar_controllers::usb::MIDI;
    let int = |key: &str, v: u32| format!("        <key>{key}</key><integer>{v}</integer>\n");
    let class = |c: &str| format!("        <key>IOProviderClass</key><string>{c}</string>\n");
    let mut events = String::new();
    let mut add = |name: String, keys: String| {
        events += &format!(
            "      <key>{name}</key>\n      <dict>\n{keys}        <key>IOMatchLaunchStream</key><true/>\n      </dict>\n"
        );
    };
    for &(v, p) in known {
        let keys = class("IOUSBHostDevice") + &int("idVendor", v.into()) + &int("idProduct", p.into());
        add(format!("usb-{v:04x}-{p:04x}"), keys);
    }
    let midi = int("bInterfaceClass", MIDI.0.into()) + &int("bInterfaceSubClass", MIDI.1.into());
    add("usb-midi".into(), class("IOUSBHostInterface") + &midi);
    let exe = exe.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key>\n  \
         <array><string>{exe}</string><string>{WOKEN}</string></array>\n  <key>LaunchEvents</key>\n  <dict>\n    \
         <key>com.apple.iokit.matching</key>\n    <dict>\n{events}    </dict>\n  </dict>\n</dict>\n</plist>\n"
    );
    Entry::File(home.join(format!("Library/LaunchAgents/{LABEL}.plist")), text)
}

/// Puts the entry in place, or takes it away.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn apply(entry: &Entry, on: bool) -> std::io::Result<()> {
    match entry {
        #[cfg(any(not(windows), all(test, not(any(target_os = "android", target_os = "ios")))))]
        Entry::File(path, text) if on => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, text)
        }
        #[cfg(any(not(windows), all(test, not(any(target_os = "android", target_os = "ios")))))]
        Entry::File(path, _) => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
        #[cfg(any(windows, all(test, not(any(target_os = "android", target_os = "ios")))))]
        Entry::RunKey(name, command) => run_key(name, command, on),
    }
}

/// Sets or deletes the value under the user's Run key with the system's own `reg`.
#[cfg(any(windows, all(test, not(any(target_os = "android", target_os = "ios")))))]
fn run_key(name: &str, command: &str, on: bool) -> std::io::Result<()> {
    const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut reg = std::process::Command::new("reg");
    if on {
        reg.args(["add", RUN, "/v", name, "/t", "REG_SZ", "/d", command, "/f"]);
    } else {
        reg.args(["delete", RUN, "/v", name, "/f"]);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut reg, 0x0800_0000);
    let done = reg.status()?;
    // Deleting a value that is not there fails, and leaves it as wanted.
    if on && !done.success() { Err(std::io::Error::other("reg add failed")) } else { Ok(()) }
}

/// This system's entry for the program running now.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn entry() -> Option<Entry> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(windows)]
    return Some(windows_entry(&exe));
    #[cfg(not(windows))]
    let home = PathBuf::from(std::env::var_os("HOME")?);
    #[cfg(target_os = "macos")]
    return Some(mac_entry(&home, &exe, &known()));
    #[cfg(target_os = "linux")]
    {
        let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        Some(linux_entry(&config, &exe))
    }
}

/// The vendor and product ids the bundled mappings are for.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn known() -> Vec<(u16, u16)> {
    crate::controllers::mappings_dir().map(|d| djsugar_controllers::usb::known(&d)).unwrap_or_default()
}

/// Has the system open the app at a plug, or stop doing so.
pub(crate) fn set(on: bool) -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    #[cfg(target_os = "android")]
    crate::android::open_on_plug(on);
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let entry = entry().ok_or("No home folder to register in")?;
        apply(&entry, on).map_err(|e| format!("Could not register: {e}"))?;
        #[cfg(target_os = "macos")]
        #[cfg_attr(not(test), allow(irrefutable_let_patterns, reason = "only tests add the run key here"))]
        if let Entry::File(plist, _) = &entry {
            launchd(plist, on);
        }
    }
    let _ = on;
    Ok(())
}

/// Loads the launch agent now, not only at the next login, or unloads it.
#[cfg(target_os = "macos")]
fn launchd(plist: &Path, on: bool) {
    #[allow(unsafe_code, reason = "getuid only reads the process's user")]
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    let launchctl = |verb: &str| std::process::Command::new("launchctl").args([verb, &domain]).arg(plist).status();
    let _ = launchctl("bootout");
    if on {
        let _ = launchctl("bootstrap");
    }
}

/// The file the open app holds locked, which tells the watcher it is open.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn lock_path() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("open.lock"))
}

/// Marks the app open for as long as it runs.
pub fn hold() {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        static HELD: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
        let Some(path) = lock_path() else { return };
        let _ = path.parent().map(std::fs::create_dir_all);
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path);
        if let Ok(f) = file
            && f.try_lock().is_ok()
        {
            let _ = HELD.set(f);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn app_open() -> bool {
    lock_path().and_then(|p| std::fs::File::open(p).ok()).is_some_and(|f| f.try_lock().is_err())
}

/// Runs the watcher, or takes a Mac's launch event, when the program was started for one; whether it was.
pub fn watched() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(any(target_os = "linux", windows))]
    if args.iter().any(|a| a == WATCH) {
        watch();
        return true;
    }
    #[cfg(target_os = "macos")]
    if args.iter().any(|a| a == WOKEN) {
        woken();
        return true;
    }
    let _ = args;
    false
}

/// Opens the app, or brings it to the front when it is open; once for the many arrivals one plug makes.
#[cfg(any(target_os = "linux", windows))]
struct Opener {
    exe: PathBuf,
    last: Option<std::time::Instant>,
    started: Vec<std::process::Child>,
}

#[cfg(any(target_os = "linux", windows))]
impl Opener {
    fn open(&mut self) {
        self.started.retain_mut(|c| c.try_wait().ok().flatten().is_none());
        if self.last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(10)) {
            return;
        }
        self.last = Some(std::time::Instant::now());
        if app_open() {
            #[cfg(windows)]
            raise();
        } else if let Ok(child) = std::process::Command::new(&self.exe).spawn() {
            self.started.push(child);
        }
    }
}

/// Looks at the USB devices every two seconds and opens the app for each new one that counts.
#[cfg(target_os = "linux")]
fn watch() {
    use djsugar_controllers::usb::{plugged, wakes};
    let Ok(exe) = std::env::current_exe() else { return };
    let mut opener = Opener { exe, last: None, started: Vec::new() };
    let root = Path::new("/sys/bus/usb/devices");
    let mut seen: Vec<String> = plugged(root).into_iter().map(|(name, _)| name).collect();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let now = plugged(root);
        let new: Vec<_> = now.iter().filter(|(name, _)| !seen.contains(name)).map(|(_, d)| d).collect();
        if !new.is_empty() {
            let known = known();
            if new.iter().any(|d| wakes(&known, d)) {
                opener.open();
            }
        }
        seen = now.into_iter().map(|(name, _)| name).collect();
    }
}

/// Waits, with no window, for the system to say a device arrived, and opens the app for one that counts.
#[cfg(windows)]
#[allow(unsafe_code, reason = "the system's device notifications are a C API")]
fn watch() {
    use djsugar_controllers::usb::{Device, MIDI, ids_in_path, midi_ports, wakes};
    use std::sync::mpsc::{Sender, channel};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
        CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification,
        CR_SUCCESS, HCMNOTIFICATION,
    };
    static TOLD: std::sync::OnceLock<std::sync::Mutex<Sender<String>>> = std::sync::OnceLock::new();

    unsafe extern "system" fn arrived(
        _: HCMNOTIFICATION,
        _: *const core::ffi::c_void,
        action: CM_NOTIFY_ACTION,
        data: *const CM_NOTIFY_EVENT_DATA,
        _: u32,
    ) -> u32 {
        if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL && !data.is_null() {
            // SAFETY: an arrival's data holds the interface's path, ended by a nul.
            let path = unsafe {
                windows::core::PCWSTR((*data).u.DeviceInterface.SymbolicLink.as_ptr()).to_string().unwrap_or_default()
            };
            if let Some(told) = TOLD.get().and_then(|t| t.lock().ok()) {
                let _ = told.send(path);
            }
        }
        0
    }

    // SAFETY: the console the program was started with is let go of; it has none of its own to show.
    unsafe {
        let _ = windows::Win32::System::Console::FreeConsole();
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut opener = Opener { exe, last: None, started: Vec::new() };
    let (tx, rx) = channel();
    let _ = TOLD.set(std::sync::Mutex::new(tx));
    let filter = CM_NOTIFY_FILTER {
        cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
        Flags: CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES,
        FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
        ..Default::default()
    };
    let mut handle = HCMNOTIFICATION::default();
    // SAFETY: the filter outlives the call, and the callback only sends the path on.
    if unsafe { CM_Register_Notification(&filter, None, Some(arrived), &mut handle) } != CR_SUCCESS {
        return;
    }
    let mut ports = midi_ports();
    for path in rx {
        let now = midi_ports();
        let more_midi = now > ports;
        ports = now;
        let (vendor, product) = ids_in_path(&path).unwrap_or_default();
        let interfaces = if more_midi { vec![MIDI] } else { Vec::new() };
        if wakes(&known(), &Device { vendor, product, interfaces }) {
            opener.open();
        }
    }
}

/// Brings the open app's window to the front.
#[cfg(windows)]
#[allow(unsafe_code, reason = "finding and showing a window is a C API")]
fn raise() {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow};
    // SAFETY: the window is only looked up by its title and shown.
    unsafe {
        if let Ok(w) = FindWindowW(None, windows::core::w!("DJ Sugar")) {
            let _ = ShowWindow(w, SW_RESTORE);
            let _ = SetForegroundWindow(w);
        }
    }
}

/// Takes the launch event IOKit started the app for, which launchd would otherwise start it for again and again,
/// then opens the app or brings it to the front.
#[cfg(target_os = "macos")]
#[allow(unsafe_code, reason = "launchd's event stream is a C API")]
fn woken() {
    unsafe extern "C" {
        fn xpc_set_event_stream_handler(
            stream: *const std::ffi::c_char,
            queue: *mut std::ffi::c_void,
            handler: &block2::Block<dyn Fn(*mut std::ffi::c_void)>,
        );
    }
    let taken = block2::RcBlock::new(|_: *mut std::ffi::c_void| {});
    // SAFETY: the stream's name is a C string and the system copies the block.
    unsafe { xpc_set_event_stream_handler(c"com.apple.iokit.matching".as_ptr(), std::ptr::null_mut(), &taken) };
    std::thread::sleep(std::time::Duration::from_secs(1));
    let Ok(exe) = std::env::current_exe() else { return };
    // The bundle opened again only comes to the front when it is open.
    match exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
        Some(bundle) => drop(std::process::Command::new("open").arg(bundle).status()),
        None if !app_open() => drop(std::process::Command::new(&exe).spawn()),
        None => {}
    }
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("djsugar-autoopen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn linux_starts_the_watcher_at_login_while_on_and_not_once_off() {
        let config = temp("linux");
        let entry = linux_entry(&config, Path::new("/opt/djsugar/djsugar"));
        let file = config.join("autostart/djsugar-watch.desktop");
        apply(&entry, true).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("Exec=\"/opt/djsugar/djsugar\" --watch\n"), "{text}");
        apply(&entry, false).unwrap();
        assert!(!file.exists());
        apply(&entry, false).unwrap();
        let _ = std::fs::remove_dir_all(&config);
    }

    #[test]
    fn a_mac_launch_agent_matches_each_controller_and_any_midi_device() {
        let home = temp("mac");
        let entry = mac_entry(&home, Path::new("/Applications/DJ Sugar.app/Contents/MacOS/djsugar"), &[(0x2b73, 0x35)]);
        let plist = home.join("Library/LaunchAgents/app.djsugar.plugged.plist");
        apply(&entry, true).unwrap();
        let text = std::fs::read_to_string(&plist).unwrap();
        for part in [
            "<key>com.apple.iokit.matching</key>",
            "<key>usb-2b73-0035</key>",
            "<key>idVendor</key><integer>11123</integer>",
            "<key>idProduct</key><integer>53</integer>",
            "<string>IOUSBHostInterface</string>",
            "<key>bInterfaceSubClass</key><integer>3</integer>",
            "<string>--woken</string>",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        apply(&entry, false).unwrap();
        assert!(!plist.exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn windows_runs_the_watcher_at_login_from_the_users_run_key() {
        let entry = windows_entry(Path::new(r"C:\Program Files\DJ Sugar\djsugar.exe"));
        let Entry::RunKey(name, command) = entry else { panic!("{entry:?}") };
        assert_eq!(name, "DJ Sugar controller watch");
        assert_eq!(command, r#""C:\Program Files\DJ Sugar\djsugar.exe" --watch"#);
    }
}
