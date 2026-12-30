//! The phone's camera flash as a torch. Android 13 and later dim it in steps; older phones only switch it.
//! Desktops have none, so [`Torch::open`] gives nothing there. Whatever the show asks, the torch rises at most
//! three times a second unless fast flashes are allowed, dims itself when it has been lit long, and goes dark
//! while the app is away.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::Brand;
use super::{Lamp, Look};

#[derive(Debug)]
pub struct Torch {
    id: String,
    /// Strength steps the flash offers; 1 when it only switches.
    steps: i32,
    shown: Option<i32>,
    guard: Guard,
}

/// Rises a second by default: three keeps the torch under the photosensitive limit (WCAG 2.3.1).
pub const SAFE_RISES: usize = 3;
/// Rises a second once the owner allows fast flashes.
pub const FAST_RISES: usize = 10;
/// The seconds the flash's warmth is averaged over.
const WARM_SECS: f32 = 30.0;

static FAST: AtomicBool = AtomicBool::new(false);
static AWAY: AtomicBool = AtomicBool::new(false);
/// The camera whose flash is lit now, to turn off at once when the app goes away.
static LIT: Mutex<Option<String>> = Mutex::new(None);

/// Lets the torch flash faster than three times a second, as the owner chose.
pub fn allow_fast(on: bool) {
    FAST.store(on, Ordering::Relaxed);
}

/// The app went to the background (or came back): the torch goes dark at once and stays so until it is back.
pub fn away(gone: bool) {
    AWAY.store(gone, Ordering::Relaxed);
    let lit = LIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    if let (true, Some(id)) = (gone, lit) {
        let _ = platform::set(&id, 0, 1);
    }
}

/// What the flash may do: each rise counted over the last second, and how warm it is from being lit.
#[derive(Debug, Default)]
pub struct Guard {
    rises: VecDeque<Instant>,
    level: f32,
    warmth: f32,
    at: Option<Instant>,
}

impl Guard {
    /// The strength 0 to 1 shown for `want` at `at`: a rise past `most` a second holds the last strength, and a
    /// flash lit more than half the time lately is held lower; falling is always let through.
    pub fn pass(&mut self, want: f32, at: Instant, most: usize) -> f32 {
        let dt = self.at.map_or(0.0, |t| at.saturating_duration_since(t).as_secs_f32());
        self.at = Some(at);
        self.warmth += (self.level - self.warmth) * (dt / WARM_SECS).min(1.0);
        let top = (1.0 - (self.warmth - 0.5).max(0.0) * 1.6).clamp(0.4, 1.0);
        let want = want.clamp(0.0, top);
        while self.rises.front().is_some_and(|&t| at.saturating_duration_since(t) >= Duration::from_secs(1)) {
            self.rises.pop_front();
        }
        if want > self.level + 0.01 {
            if self.rises.len() >= most {
                return self.level;
            }
            self.rises.push_back(at);
        }
        self.level = want;
        want
    }
}

#[cfg(target_os = "android")]
pub use platform::attach;
pub(crate) use platform::{network_changes, on_wifi, wifi_address, with_multicast};

impl Torch {
    /// The first camera with a flash, or `None` where there is none.
    pub fn open() -> Option<Torch> {
        let (id, steps) = platform::find()?;
        Some(Torch { id, steps: steps.max(1), shown: None, guard: Guard::default() })
    }

    pub fn steps(&self) -> i32 {
        self.steps
    }
}

/// The strength step for a look: 0 is off, a look too faint for one step is off as well.
pub(crate) fn step(look: Look, steps: i32) -> i32 {
    let (_, _, v) = look.color.hsv();
    let k = v * look.level.clamp(0.0, 1.0);
    if steps <= 1 { i32::from(k >= 0.5) } else { (k * steps as f32).round() as i32 }
}

impl Lamp for Torch {
    fn name(&self) -> &str {
        "Torch"
    }
    fn latency(&self) -> Duration {
        Brand::Torch.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Torch.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let asked = if AWAY.load(Ordering::Relaxed) { Look::OFF } else { looks.first().copied().unwrap_or(Look::OFF) };
        let most = if FAST.load(Ordering::Relaxed) { FAST_RISES } else { SAFE_RISES };
        let steps = self.steps as f32;
        let got = self.guard.pass(step(asked, self.steps) as f32 / steps, Instant::now(), most);
        let level = (got * steps + 1e-3).floor() as i32;
        if self.shown == Some(level) {
            return Ok(());
        }
        self.shown = Some(level);
        *LIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (level > 0).then(|| self.id.clone());
        platform::set(&self.id, level, self.steps)
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "JNI: the VM and activity pointers come from the running app, which outlives every call")]
mod platform {
    use jni::objects::{JObject, JObjectArray, JValue};
    use jni::{jni_sig, jni_str};

    use std::ffi::c_void;
    use std::sync::atomic::{AtomicPtr, Ordering};

    static VM: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static ACTIVITY: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    /// The app's VM and activity, given again each time the system makes a new activity.
    pub fn attach(vm: *mut c_void, activity: *mut c_void) {
        VM.store(vm, Ordering::Release);
        ACTIVITY.store(activity, Ordering::Release);
    }

    fn with<T>(f: impl FnOnce(&mut jni::Env, &JObject) -> jni::errors::Result<T>) -> Option<T> {
        let (vm, activity) = (VM.load(Ordering::Acquire), ACTIVITY.load(Ordering::Acquire));
        if vm.is_null() || activity.is_null() {
            return None;
        }
        // SAFETY: the pointers are the running activity's own, alive while the app is.
        let vm = unsafe { jni::JavaVM::from_raw(vm.cast()) };
        let got = vm.attach_current_thread(|env| -> jni::errors::Result<Option<T>> {
            // SAFETY: as above; the activity outlives this call.
            let activity = unsafe { JObject::from_raw(env, activity.cast()) };
            let got = f(env, &activity);
            if env.exception_check() {
                env.exception_clear();
            }
            Ok(got.ok())
        });
        got.ok().flatten()
    }

    fn manager<'l>(env: &mut jni::Env<'l>, activity: &JObject) -> jni::errors::Result<JObject<'l>> {
        let name = env.new_string("camera")?;
        let sig = jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;");
        env.call_method(activity, jni_str!("getSystemService"), sig, &[JValue::Object(&name)])?.l()
    }

    fn key<'l>(
        env: &mut jni::Env<'l>,
        chars: &JObject,
        field: &jni::strings::JNIStr,
    ) -> jni::errors::Result<JObject<'l>> {
        let sig = jni_sig!("Landroid/hardware/camera2/CameraCharacteristics$Key;");
        let key = env.get_static_field(jni_str!("android/hardware/camera2/CameraCharacteristics"), field, sig)?.l()?;
        let sig = jni_sig!("(Landroid/hardware/camera2/CameraCharacteristics$Key;)Ljava/lang/Object;");
        env.call_method(chars, jni_str!("get"), sig, &[JValue::Object(&key)])?.l()
    }

    pub fn find() -> Option<(String, i32)> {
        with(|env, activity| {
            let cm = manager(env, activity)?;
            let ids = env.call_method(&cm, jni_str!("getCameraIdList"), jni_sig!("()[Ljava/lang/String;"), &[])?.l()?;
            let ids = env.cast_local::<JObjectArray>(ids)?;
            let sdk =
                env.get_static_field(jni_str!("android/os/Build$VERSION"), jni_str!("SDK_INT"), jni_sig!("I"))?.i()?;
            for n in 0..ids.len(env)? {
                let id = ids.get_element(env, n)?;
                let sig = jni_sig!("(Ljava/lang/String;)Landroid/hardware/camera2/CameraCharacteristics;");
                let chars =
                    env.call_method(&cm, jni_str!("getCameraCharacteristics"), sig, &[JValue::Object(&id)])?.l()?;
                let flash = key(env, &chars, jni_str!("FLASH_INFO_AVAILABLE"))?;
                if flash.is_null() || !env.call_method(&flash, jni_str!("booleanValue"), jni_sig!("()Z"), &[])?.z()? {
                    continue;
                }
                let mut steps = 1;
                if sdk >= 33 {
                    let max = key(env, &chars, jni_str!("FLASH_INFO_STRENGTH_MAXIMUM_LEVEL"))?;
                    if !max.is_null() {
                        steps = env.call_method(&max, jni_str!("intValue"), jni_sig!("()I"), &[])?.i()?;
                    }
                }
                let id = env.cast_local::<jni::objects::JString>(id)?.try_to_string(env)?;
                return Ok(Some((id, steps)));
            }
            Ok(None)
        })
        .flatten()
    }

    /// Runs `f` holding the Wi-Fi multicast lock, without which the phone drops broadcast and multicast
    /// answers and lamp searches hear nothing.
    pub fn with_multicast<T>(f: impl Fn() -> T) -> T {
        let mut got = None;
        let held = with(|env, activity| {
            let app = env
                .call_method(activity, jni_str!("getApplicationContext"), jni_sig!("()Landroid/content/Context;"), &[])?
                .l()?;
            let name = env.new_string("wifi")?;
            let sig = jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;");
            let wifi = env.call_method(&app, jni_str!("getSystemService"), sig, &[JValue::Object(&name)])?.l()?;
            let tag = env.new_string("djsugar lamps")?;
            let sig = jni_sig!("(Ljava/lang/String;)Landroid/net/wifi/WifiManager$MulticastLock;");
            let lock = env.call_method(&wifi, jni_str!("createMulticastLock"), sig, &[JValue::Object(&tag)])?.l()?;
            env.call_method(&lock, jni_str!("setReferenceCounted"), jni_sig!("(Z)V"), &[JValue::from(false)])?;
            env.call_method(&lock, jni_str!("acquire"), jni_sig!("()V"), &[])?;
            log::info!("lamps: Wi-Fi multicast lock held");
            got = Some(f());
            env.call_method(&lock, jni_str!("release"), jni_sig!("()V"), &[])?;
            Ok(())
        });
        if held.is_none() {
            log::warn!("lamps: no Wi-Fi multicast lock, broadcast answers may be dropped");
        }
        got.unwrap_or_else(f)
    }

    /// The Wi-Fi network the activity (Stage.java) was handed, else the first that is Wi-Fi and not a VPN.
    fn wifi<'l>(env: &mut jni::Env<'l>, activity: &JObject) -> jni::errors::Result<Vec<JObject<'l>>> {
        let stage = env.get_object_class(activity)?;
        let held = env.get_static_field(&stage, jni_str!("wifi"), jni_sig!("Landroid/net/Network;"));
        match held.and_then(|v| v.l()) {
            Ok(n) if !n.is_null() => return Ok(vec![n]),
            _ if env.exception_check() => env.exception_clear(),
            _ => {}
        }
        let name = env.new_string("connectivity")?;
        let sig = jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;");
        let cm = env.call_method(activity, jni_str!("getSystemService"), sig, &[JValue::Object(&name)])?.l()?;
        let nets = env.call_method(&cm, jni_str!("getAllNetworks"), jni_sig!("()[Landroid/net/Network;"), &[])?.l()?;
        let nets = env.cast_local::<JObjectArray>(nets)?;
        let mut got = Vec::new();
        for i in 0..nets.len(env)? {
            let n = nets.get_element(env, i)?;
            let sig = jni_sig!("(Landroid/net/Network;)Landroid/net/NetworkCapabilities;");
            let caps = env.call_method(&cm, jni_str!("getNetworkCapabilities"), sig, &[JValue::Object(&n)])?.l()?;
            let mut has = |t: i32| -> jni::errors::Result<bool> {
                env.call_method(&caps, jni_str!("hasTransport"), jni_sig!("(I)Z"), &[JValue::Int(t)])?.z()
            };
            // Transport 1 is Wi-Fi, 4 a VPN, which may say Wi-Fi too but cannot take a bound socket.
            if !caps.is_null() && has(1)? && !has(4)? {
                got.push(n);
            }
        }
        Ok(got)
    }

    /// How often Wi-Fi came or went, as the activity counts it; 0 before it watches.
    pub fn network_changes() -> u32 {
        with(|env, activity| {
            let stage = env.get_object_class(activity)?;
            env.get_static_field(&stage, jni_str!("nets"), jni_sig!("I"))?.i()
        })
        .map_or(0, i32::cast_unsigned)
    }

    /// Ties a socket to the Wi-Fi network, so the phone never sends a lamp's packets out over mobile data.
    pub fn on_wifi(s: &impl std::os::fd::AsRawFd) {
        let fd = s.as_raw_fd();
        let tied = with(|env, activity| {
            for n in wifi(env, activity)? {
                let sig = jni_sig!("(I)Landroid/os/ParcelFileDescriptor;");
                let pfd = env
                    .call_static_method(
                        jni_str!("android/os/ParcelFileDescriptor"),
                        jni_str!("fromFd"),
                        sig,
                        &[JValue::Int(fd)],
                    )?
                    .l()?;
                let sig = jni_sig!("()Ljava/io/FileDescriptor;");
                let held = env.call_method(&pfd, jni_str!("getFileDescriptor"), sig, &[])?.l()?;
                let sig = jni_sig!("(Ljava/io/FileDescriptor;)V");
                let bound = env.call_method(&n, jni_str!("bindSocket"), sig, &[JValue::Object(&held)]);
                if env.exception_check() {
                    env.exception_describe();
                    env.exception_clear();
                }
                env.call_method(&pfd, jni_str!("close"), jni_sig!("()V"), &[])?;
                if bound.is_ok() {
                    return Ok(true);
                }
            }
            Ok(false)
        });
        if tied != Some(true) {
            log::info!("lamps: the socket is not tied to Wi-Fi (none found or refused)");
        }
    }

    /// The phone's IPv4 address on Wi-Fi and its prefix length; `None` off Wi-Fi.
    pub fn wifi_address(_: std::net::IpAddr) -> Option<(std::net::IpAddr, u8)> {
        let got = with(|env, activity| {
            let name = env.new_string("connectivity")?;
            let sig = jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;");
            let cm = env.call_method(activity, jni_str!("getSystemService"), sig, &[JValue::Object(&name)])?.l()?;
            for n in wifi(env, activity)? {
                let sig = jni_sig!("(Landroid/net/Network;)Landroid/net/LinkProperties;");
                let lp = env.call_method(&cm, jni_str!("getLinkProperties"), sig, &[JValue::Object(&n)])?.l()?;
                if lp.is_null() {
                    continue;
                }
                let list =
                    env.call_method(&lp, jni_str!("getLinkAddresses"), jni_sig!("()Ljava/util/List;"), &[])?.l()?;
                for i in 0..env.call_method(&list, jni_str!("size"), jni_sig!("()I"), &[])?.i()? {
                    let sig = jni_sig!("(I)Ljava/lang/Object;");
                    let la = env.call_method(&list, jni_str!("get"), sig, &[JValue::Int(i)])?.l()?;
                    let sig = jni_sig!("()Ljava/net/InetAddress;");
                    let addr = env.call_method(&la, jni_str!("getAddress"), sig, &[])?.l()?;
                    let sig = jni_sig!("()Ljava/lang/String;");
                    let text = env.call_method(&addr, jni_str!("getHostAddress"), sig, &[])?.l()?;
                    let text = env.cast_local::<jni::objects::JString>(text)?.try_to_string(env)?;
                    let prefix = env.call_method(&la, jni_str!("getPrefixLength"), jni_sig!("()I"), &[])?.i()?;
                    if let Ok(ip @ std::net::IpAddr::V4(_)) = text.parse() {
                        return Ok(Some((ip, u8::try_from(prefix).unwrap_or(24))));
                    }
                }
            }
            Ok(None)
        });
        got.flatten()
    }

    pub fn set(id: &str, level: i32, steps: i32) -> std::io::Result<()> {
        with(|env, activity| {
            let cm = manager(env, activity)?;
            let id = env.new_string(id)?;
            if level > 0 && steps > 1 {
                let sig = jni_sig!("(Ljava/lang/String;I)V");
                let args = [JValue::Object(&id), JValue::Int(level.min(steps))];
                env.call_method(&cm, jni_str!("turnOnTorchWithStrengthLevel"), sig, &args)?;
            } else {
                let args = [JValue::Object(&id), JValue::from(level > 0)];
                env.call_method(&cm, jni_str!("setTorchMode"), jni_sig!("(Ljava/lang/String;Z)V"), &args)?;
            }
            Ok(())
        })
        .ok_or_else(|| super::super::io_err("the torch refused (the camera may be in use)"))
    }
}

#[cfg(not(target_os = "android"))]
mod platform {
    pub fn with_multicast<T>(f: impl Fn() -> T) -> T {
        f()
    }

    pub fn on_wifi<T>(_: &T) {}

    pub fn network_changes() -> u32 {
        0
    }

    /// A desktop's address toward the bulb, taken as a /24: it cannot tell Wi-Fi from cable.
    pub fn wifi_address(toward: std::net::IpAddr) -> Option<(std::net::IpAddr, u8)> {
        super::super::yeelight::local_ip_toward(toward).ok().map(|ip| (ip, 24))
    }

    pub fn find() -> Option<(String, i32)> {
        None
    }

    pub fn set(_: &str, _: i32, _: i32) -> std::io::Result<()> {
        Err(super::super::io_err("this device has no torch"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Rgb;

    #[test]
    fn a_look_picks_a_strength_step() {
        assert_eq!(step(Look::new(Rgb::WHITE, 1.0), 5), 5);
        assert_eq!(step(Look::new(Rgb::WHITE, 0.4), 5), 2);
        assert_eq!(step(Look::new(Rgb::WHITE, 0.4), 1), 0);
        assert_eq!(step(Look::OFF, 5), 0);
        assert!(Torch::open().is_none() || cfg!(target_os = "android"));
    }

    #[test]
    fn the_flash_rises_at_most_three_times_in_any_second() {
        let (mut g, t0) = (Guard::default(), Instant::now());
        let mut rises = Vec::new();
        let mut was = 0.0;
        for i in 0..400 {
            let at = t0 + Duration::from_millis(i * 10);
            let got = g.pass(if i % 6 < 3 { 1.0 } else { 0.0 }, at, SAFE_RISES);
            if got > was {
                rises.push(at);
            }
            was = got;
        }
        assert!(rises.len() >= 9, "it still flashes: {}", rises.len());
        for (k, &t) in rises.iter().enumerate() {
            let inside = rises[k..].iter().take_while(|&&r| r - t < Duration::from_secs(1)).count();
            assert!(inside <= 3, "{inside} rises within a second");
        }
    }

    #[test]
    fn the_flash_may_always_go_dark() {
        let (mut g, t0) = (Guard::default(), Instant::now());
        for i in 0..3 {
            g.pass(1.0, t0 + Duration::from_millis(i * 20), SAFE_RISES);
            g.pass(0.0, t0 + Duration::from_millis(i * 20 + 10), SAFE_RISES);
        }
        assert_eq!(g.pass(1.0, t0 + Duration::from_millis(70), SAFE_RISES), 0.0, "a fourth rise waits");
        assert_eq!(g.pass(0.0, t0 + Duration::from_millis(80), SAFE_RISES), 0.0);
    }

    #[test]
    fn a_flash_lit_long_dims_itself_and_recovers() {
        let (mut g, t0) = (Guard::default(), Instant::now());
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut got = 1.0;
        for s in 0..120 {
            got = g.pass(1.0, at(s), SAFE_RISES);
        }
        assert!(got < 0.9, "held lower after two minutes on: {got}");
        for s in 120..300 {
            g.pass(0.0, at(s), SAFE_RISES);
        }
        assert_eq!(g.pass(1.0, at(300), SAFE_RISES), 1.0);
    }
}
