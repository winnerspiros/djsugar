//! One installable file per system from a release build: Linux AppImage, macOS disk image, Windows installer, and
//! for iOS an unsigned app archive, signed by whoever installs it until it goes out through TestFlight. The app
//! finds its samples and mappings where each layout puts them.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{copy_dir, run as tool};

const RES: [&str; 2] = ["res/samples", "res/controllers"];

fn var(key: &str, default: &str) -> String {
    std::env::var(key).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_owned())
}

fn io<T>(r: std::io::Result<T>, what: &Path) -> Result<T, String> {
    r.map_err(|e| format!("{}: {e}", what.display()))
}

fn copy(from: &str, to: &Path) -> Result<(), String> {
    io(std::fs::copy(from, to), Path::new(from)).map(|_| ())
}

fn resources(into: &Path) -> Result<(), String> {
    for r in RES {
        copy_dir(Path::new(r), &into.join(Path::new(r).file_name().unwrap_or_default()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn link(target: &str, at: &Path) -> Result<(), String> {
    io(std::os::unix::fs::symlink(target, at), at)
}

#[cfg(not(unix))]
fn link(_: &str, at: &Path) -> Result<(), String> {
    Err(format!("{}: links are made on Linux and macOS only", at.display()))
}

fn machine() -> String {
    Command::new("uname")
        .arg("-m")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|_| std::env::consts::ARCH.to_owned())
}

pub fn run(os: &str, out: &Path) -> Result<(), String> {
    if !matches!(os, "linux" | "macos" | "windows" | "ios") {
        return Err(format!("unknown system {os}: linux|macos|windows|ios"));
    }
    io(std::fs::create_dir_all(out), out)?;
    let out = io(std::path::absolute(out), out)?;
    let work = std::env::temp_dir().join(format!("djsugar-package-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    io(std::fs::create_dir_all(&work), &work)?;
    let made = match os {
        "linux" => linux(&work, &out),
        "macos" => macos(&work, &out),
        "ios" => ios(&work, &out),
        _ => windows(&work, &out),
    };
    let _ = std::fs::remove_dir_all(&work);
    made?;
    for e in io(std::fs::read_dir(&out), &out)?.flatten() {
        println!("{} {}", e.metadata().map(|m| m.len()).unwrap_or(0), e.path().display());
    }
    Ok(())
}

fn linux(work: &Path, out: &Path) -> Result<(), String> {
    let app = work.join("DJSugar.AppDir");
    let share = app.join("usr/share/djsugar");
    io(std::fs::create_dir_all(app.join("usr/bin")), &app)?;
    io(std::fs::create_dir_all(&share), &share)?;
    for b in ["djsugar", "djsugar-signin"] {
        copy(&format!("target/release/{b}"), &app.join("usr/bin").join(b))?;
    }
    resources(&share)?;
    copy("res/icon/djsugar.icon/Assets/donut.svg", &app.join("djsugar.svg"))?;
    // The AppImage's own icon must be a PNG; appimagetool would otherwise point it at the SVG.
    copy("res/icon/djsugar-1024.png", &app.join(".DirIcon"))?;
    link("usr/bin/djsugar", &app.join("AppRun"))?;
    let apps = app.join("usr/share/applications");
    let meta = app.join("usr/share/metainfo");
    io(std::fs::create_dir_all(&apps), &apps)?;
    io(std::fs::create_dir_all(&meta), &meta)?;
    let desktop = "io.github.winnerspiros.djsugar.desktop";
    let entry =
        "[Desktop Entry]\nType=Application\nName=DJ Sugar\nExec=djsugar\nIcon=djsugar\nCategories=AudioVideo;Audio;\n";
    io(std::fs::write(apps.join(desktop), entry), &apps)?;
    link(&format!("usr/share/applications/{desktop}"), &app.join(desktop))?;
    copy(
        "platform/linux/io.github.winnerspiros.djsugar.appdata.xml",
        &meta.join("io.github.winnerspiros.djsugar.appdata.xml"),
    )?;
    let arch = machine();
    let tool_path = work.join("appimagetool");
    let url =
        format!("https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-{arch}.AppImage");
    tool(Command::new("curl").args(["-fsSL", "-o"]).arg(&tool_path).arg(&url))?;
    tool(Command::new("chmod").arg("+x").arg(&tool_path))?;
    tool(
        Command::new(&tool_path)
            .env("ARCH", &arch)
            .arg("--appimage-extract-and-run")
            .arg(&app)
            .arg(out.join(format!("djsugar-linux-{arch}.AppImage"))),
    )
}

fn plist(keys: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n{keys}</dict></plist>\n"
    )
}

fn macos(work: &Path, out: &Path) -> Result<(), String> {
    let app = work.join("DJ Sugar.app/Contents");
    let (bin, res) = (app.join("MacOS"), app.join("Resources"));
    io(std::fs::create_dir_all(&bin), &bin)?;
    io(std::fs::create_dir_all(&res), &res)?;
    for b in ["djsugar", "djsugar-signin"] {
        copy(&format!("target/release/{b}"), &bin.join(b))?;
    }
    // With an Intel build beside it, one universal app runs on both chips.
    let mut chip = machine();
    if Path::new("target/x86_64-apple-darwin/release/djsugar").is_file() {
        for b in ["djsugar", "djsugar-signin"] {
            tool(
                Command::new("lipo")
                    .args([
                        "-create",
                        &format!("target/release/{b}"),
                        &format!("target/x86_64-apple-darwin/release/{b}"),
                    ])
                    .arg("-output")
                    .arg(bin.join(b)),
            )?;
        }
        chip = "universal".to_owned();
    }
    resources(&res)?;
    let keys = format!(
        "<key>CFBundleName</key><string>DJ Sugar</string>
<key>CFBundleIdentifier</key><string>app.djsugar</string>
<key>CFBundleExecutable</key><string>djsugar</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>{}</string>
<key>NSMicrophoneUsageDescription</key><string>For recording a mix and for audio inputs.</string>
<key>NSHighResolutionCapable</key><true/>
<key>LSApplicationCategoryType</key><string>public.app-category.music</string>
<key>LSSupportsGameMode</key><true/>
<key>GCSupportsGameMode</key><true/>
",
        var("VERSION", "0")
    );
    io(std::fs::write(app.join("Info.plist"), plist(&keys)), &app)?;
    link("/Applications", &work.join("Applications"))?;
    tool(
        Command::new("hdiutil")
            .args(["create", "-volname", "DJ Sugar", "-srcfolder"])
            .arg(work)
            .args(["-fs", "HFS+", "-format", "UDZO", "-ov"])
            .arg(out.join(format!("djsugar-macos-{chip}.dmg"))),
    )
}

fn ios(work: &Path, out: &Path) -> Result<(), String> {
    let app = work.join("Payload/DJSugar.app");
    io(std::fs::create_dir_all(&app), &app)?;
    copy("target/aarch64-apple-ios/release/djsugar", &app.join("djsugar"))?;
    resources(&app)?;
    let keys = format!(
        "<key>CFBundleName</key><string>DJ Sugar</string>
<key>CFBundleDisplayName</key><string>DJ Sugar</string>
<key>CFBundleIdentifier</key><string>app.djsugar</string>
<key>CFBundleExecutable</key><string>djsugar</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>{}</string>
<key>CFBundleVersion</key><string>{}</string>
<key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
<key>MinimumOSVersion</key><string>16.0</string>
<key>UIDeviceFamily</key><array><integer>1</integer><integer>2</integer></array>
<key>UIRequiredDeviceCapabilities</key><array><string>arm64</string></array>
<key>UILaunchScreen</key><dict/>
<key>CADisableMinimumFrameDuration</key><true/>
<key>UIBackgroundModes</key><array><string>audio</string></array>
<key>UIFileSharingEnabled</key><true/>
<key>LSSupportsOpeningDocumentsInPlace</key><true/>
<key>UISupportedInterfaceOrientations</key><array><string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>
<key>UISupportedInterfaceOrientations~ipad</key><array><string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationPortraitUpsideDown</string><string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string></array>
<key>NSMicrophoneUsageDescription</key><string>For recording a mix and for audio inputs.</string>
<key>NSMotionUsageDescription</key><string>Tilting the phone moves what in the player answers to it.</string>
<key>NSBluetoothAlwaysUsageDescription</key><string>For Bluetooth MIDI controllers.</string>
<key>NSAppleMusicUsageDescription</key><string>For playing songs from your music library.</string>
",
        var("VERSION", "0.1"),
        var("BUILD", "1")
    );
    io(std::fs::write(app.join("Info.plist"), plist(&keys)), &app)?;
    tool(Command::new("zip").current_dir(work).arg("-qr").arg(out.join("djsugar-ios.ipa")).arg("Payload"))
}

fn windows(work: &Path, out: &Path) -> Result<(), String> {
    let here = io(std::env::current_dir(), Path::new("."))?;
    let w = here.display();
    let (arch, iss) = match var("PROCESSOR_ARCHITECTURE", "AMD64").as_str() {
        "ARM64" => ("aarch64", "arm64"),
        _ => ("x86_64", "x64compatible"),
    };
    let script = format!(
        "[Setup]
AppName=DJ Sugar
AppVersion={version}
DefaultDirName={{autopf}}\\DJ Sugar
DefaultGroupName=DJ Sugar
OutputDir={out}
OutputBaseFilename=djsugar-windows-{arch}-setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed={iss}
ArchitecturesInstallIn64BitMode={iss}
PrivilegesRequiredOverridesAllowed=dialog
[Files]
Source: \"{w}\\target\\release\\djsugar.exe\"; DestDir: \"{{app}}\"
Source: \"{w}\\target\\release\\djsugar-signin.exe\"; DestDir: \"{{app}}\"
Source: \"{w}\\res\\samples\\*\"; DestDir: \"{{app}}\\samples\"; Flags: recursesubdirs
Source: \"{w}\\res\\controllers\\*\"; DestDir: \"{{app}}\\controllers\"; Flags: recursesubdirs
[Icons]
Name: \"{{group}}\\DJ Sugar\"; Filename: \"{{app}}\\djsugar.exe\"
Name: \"{{autodesktop}}\\DJ Sugar\"; Filename: \"{{app}}\\djsugar.exe\"; Tasks: desktopicon
[Tasks]
Name: desktopicon; Description: \"Desktop shortcut\"
[Run]
Filename: \"{{app}}\\djsugar.exe\"; Description: \"Start DJ Sugar\"; Flags: nowait postinstall skipifsilent
",
        version = var("VERSION", "0"),
        out = out.display(),
    );
    let file = work.join("djsugar.iss");
    io(std::fs::write(&file, script), &file)?;
    let iscc = PathBuf::from(var("ISCC", "C:\\Program Files (x86)\\Inno Setup 6\\ISCC.exe"));
    if !iscc.is_file() {
        tool(
            Command::new("choco")
                .args(["install", "innosetup", "-y", "--no-progress"])
                .stdout(std::process::Stdio::null()),
        )?;
    }
    tool(Command::new(&iscc).arg("-Q").arg(&file))
}
