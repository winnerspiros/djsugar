//! The Android app: the Rust library built for one ABI, the bundled samples and mappings, the resources and the few
//! Java classes Android needs by name, packed, aligned and signed as `target/djsugar.apk`. Set by the environment:
//! `TARGET`, `ABI`, `FEATURES`, `KEYSTORE`, `VERSION_CODE`, `ANDROID_HOME`, `ANDROID_NDK_HOME`.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::{copy_dir, files, git, newest, run as tool};

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_owned())
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `debug_mode` marks the APK debuggable, as Revyl's emulators want it.
pub fn run(debug_mode: bool) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let sdk = PathBuf::from(env_or("ANDROID_HOME", &format!("{home}/android-sdk")));
    let ndk = match std::env::var("ANDROID_NDK_HOME").ok().filter(|v| !v.is_empty()) {
        Some(n) => PathBuf::from(n),
        None => newest(&sdk.join("ndk"))?,
    };
    let bt = newest(&sdk.join("build-tools"))?;
    let jar = newest(&sdk.join("platforms"))?.join("android.jar");
    let bin = ndk.join("toolchains/llvm/prebuilt/linux-x86_64/bin");
    let path = std::env::join_paths(
        std::iter::once(bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
    )
    .map_err(|e| e.to_string())?;

    let target = env_or("TARGET", "aarch64-linux-android");
    let abi = env_or("ABI", "arm64-v8a");
    // cc-rs guesses arm-linux-androideabi-clang for armv7; name the NDK's own compilers.
    let prefix = if target == "armv7-linux-androideabi" { "armv7a-linux-androideabi" } else { target.as_str() };
    let clang = format!("{prefix}33-clang");
    let t = target.replace('-', "_");
    tool(
        Command::new("cargo")
            .env("PATH", &path)
            .env(format!("CC_{t}"), &clang)
            .env(format!("CXX_{t}"), format!("{clang}++"))
            .env(format!("AR_{t}"), "llvm-ar")
            .args(["build", "--release", "--target", &target, "-p", "djsugar", "--lib", "--no-default-features"])
            .args(["--features", &env_or("FEATURES", "blade,wgpu")]),
    )?;

    let out = Path::new("target/android");
    let _ = std::fs::remove_dir_all(out);
    let lib_dir = out.join("lib").join(&abi);
    std::fs::create_dir_all(&lib_dir).map_err(|e| e.to_string())?;
    copy_dir(Path::new("res/samples"), &out.join("assets/samples"))?;
    let _ = std::fs::remove_file(out.join("assets/samples/README.md"));
    // The controller mappings, and a mark of what they are, so the app unpacks them again only when they changed.
    copy_dir(Path::new("res/controllers"), &out.join("assets/controllers"))?;
    let mark = mark(Path::new("res/controllers"))?;
    std::fs::write(out.join("assets/controllers.mark"), format!("{mark}\n")).map_err(|e| e.to_string())?;
    let so = lib_dir.join("libdjsugar.so");
    // Where cargo put it: CI's `target`, or the directory a shared build machine points CARGO_TARGET_DIR at.
    let built = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
    let built = format!("{built}/{target}/release/libdjsugar.so");
    std::fs::copy(&built, &so).map_err(|e| format!("{built}: {e}"))?;
    tool(Command::new("llvm-strip").env("PATH", &path).arg("--strip-unneeded").arg(&so))?;

    let aapt2 = bt.join("aapt2");
    tool(Command::new(&aapt2).args(["compile", "--dir", "platform/android/res", "-o"]).arg(out.join("res.zip")))?;
    // The USB devices that open the app when plugged in, while its setting is on: those the mappings are for.
    let made = out.join("made/xml");
    std::fs::create_dir_all(&made).map_err(|e| e.to_string())?;
    let known = djsugar_controllers::usb::known(Path::new("res/controllers"));
    let filter = djsugar_controllers::usb::android_filter(&known);
    std::fs::write(made.join("usb_controllers.xml"), filter).map_err(|e| e.to_string())?;
    tool(Command::new(&aapt2).args(["compile", "--dir"]).arg(out.join("made")).arg("-o").arg(out.join("made.zip")))?;
    // Each build newer than the last by its commit's minute: Android's self-update checks it, and so does the app.
    let vc = match std::env::var("VERSION_CODE").ok().filter(|v| !v.is_empty()) {
        Some(v) => v,
        None => {
            let ct: u64 = git(&["log", "-1", "--format=%ct"]).and_then(|s| s.trim().parse().ok()).unwrap_or(60);
            (ct / 60).to_string()
        }
    };
    let mut link = Command::new(&aapt2);
    link.arg("link");
    if debug_mode {
        link.arg("--debug-mode");
    }
    tool(
        link.arg(out.join("res.zip"))
            .arg(out.join("made.zip"))
            .arg("-o")
            .arg(out.join("base.apk"))
            .args(["--version-code", &vc, "--replace-version", "--manifest", "platform/android/AndroidManifest.xml"])
            .arg("-A")
            .arg(out.join("assets"))
            .arg("-I")
            .arg(&jar),
    )?;

    // The classes Android itself starts by name: the activity, its services and receiver, and the web pages.
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).map_err(|e| e.to_string())?;
    let mut sources: Vec<PathBuf> = files(Path::new("platform/android/java/app/djsugar"))
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "java"))
        .collect();
    sources.sort();
    tool(
        Command::new("javac")
            .args(["-nowarn", "--release", "11", "-cp"])
            .arg(&jar)
            .arg("-d")
            .arg(&classes)
            .args(&sources),
    )?;
    let compiled: Vec<PathBuf> =
        files(&classes).into_iter().filter(|p| p.extension().is_some_and(|e| e == "class")).collect();
    tool(
        Command::new(bt.join("d8"))
            .args(["--release", "--min-api", "33", "--lib"])
            .arg(&jar)
            .arg("--output")
            .arg(out)
            .args(&compiled),
    )?;
    tool(Command::new("zip").current_dir(out).args(["-q", "-9", "base.apk", "classes.dex"]))?;
    // Packed small: the download is about half, and the phone unpacks the library when it installs the app.
    tool(Command::new("zip").current_dir(out).args(["-q", "-9", "base.apk", &format!("lib/{abi}/libdjsugar.so")]))?;
    tool(
        Command::new(bt.join("zipalign"))
            .args(["-f", "-P", "16", "4"])
            .arg(out.join("base.apk"))
            .arg(out.join("aligned.apk")),
    )?;

    let ks = PathBuf::from(env_or("KEYSTORE", &format!("{home}/.android/debug.keystore")));
    if !ks.is_file() {
        if let Some(dir) = ks.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        tool(
            Command::new("keytool")
                .args(["-genkeypair", "-keystore"])
                .arg(&ks)
                .args([
                    "-storepass",
                    "android",
                    "-keypass",
                    "android",
                    "-alias",
                    "androiddebugkey",
                    "-dname",
                    "CN=debug",
                ])
                .args(["-keyalg", "RSA", "-validity", "10000"]),
        )?;
    }
    tool(
        Command::new(bt.join("apksigner"))
            .args(["sign", "--ks", &path_str(&ks), "--ks-pass", "pass:android", "--out", "target/djsugar.apk"])
            .arg(out.join("aligned.apk")),
    )?;
    println!("target/djsugar.apk");
    Ok(())
}

/// The SHA-256 of every file under `dir` joined in byte order of their paths, as
/// `find . -type f -print0 | LC_ALL=C sort -z | xargs -0 cat | sha256sum` gives it.
fn mark(dir: &Path) -> Result<String, String> {
    let mut all: Vec<(Vec<u8>, PathBuf)> = files(dir)
        .into_iter()
        .map(|p| {
            let rel = p.strip_prefix(dir).unwrap_or(&p);
            (format!("./{}", rel.to_string_lossy()).into_bytes(), p)
        })
        .collect();
    all.sort();
    let mut h = Sha256::new();
    for (_, p) in &all {
        h.update(std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
