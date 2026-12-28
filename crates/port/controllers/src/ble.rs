//! Bluetooth controllers on a phone. The system lists a Bluetooth MIDI device beside the wired ones only once an app
//! has opened it, so the MIDI devices paired in the system's settings, and those a scan hears nearby, are opened here
//! and held; from then on they are found and read like any other port.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::ble_rules::{Asked, ask_again, paired_midi};
use djsugar_hid::android::call;
use jni::errors::Error;
use jni::objects::{JObject, JObjectArray, JString, JValue};
use jni::refs::{Global, LoaderContext};
use jni::vm::{AttachConfig, AttachmentExceptionPolicy};
use jni::{Env, jni_sig, jni_str};
use jni_min_helper::{DynamicProxy, android_context, jni_get_vm, jni_with_env};

/// How often the list of paired devices is read for new ones, and an automatic scan may start.
const LOOK: Duration = Duration::from_secs(30);
/// How long the system is given to answer; it gives up on a device that is not there in about this time.
const PATIENCE: Duration = Duration::from_secs(40);
/// How long one scan listens.
const LISTEN_MS: i32 = 12_000;
/// Scans in a row that may start by themselves and hear nothing new; after them only Refresh scans, since each
/// keeps the radio listening 12 s of every 30.
const QUIET_SCANS: usize = 3;

/// Scans start by themselves while no Bluetooth controller is open.
static AUTO: AtomicBool = AtomicBool::new(true);
/// Automatic scans in a row that heard no new device, and how many devices were heard before the last one.
static QUIET: AtomicUsize = AtomicUsize::new(0);
static HEARD: AtomicUsize = AtomicUsize::new(0);
/// How the last scan went, as `Gear.scan` answers; -1 before any.
static SCANNED: AtomicI32 = AtomicI32::new(-1);

struct Held {
    asked: Instant,
    answered: bool,
    device: Option<Global<JObject<'static>>>,
    /// What the system answers to; kept for as long as it may.
    listener: Option<DynamicProxy>,
}

fn held() -> &'static Mutex<HashMap<String, Held>> {
    static HELD: OnceLock<Mutex<HashMap<String, Held>>> = OnceLock::new();
    HELD.get_or_init(Mutex::default)
}

/// Each device's name, by address, as it was heard or paired.
fn names() -> &'static Mutex<HashMap<String, String>> {
    static NAMES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    NAMES.get_or_init(Mutex::default)
}

/// Turns automatic scans on or off.
pub(crate) fn set_auto(on: bool) {
    AUTO.store(on, Ordering::Relaxed);
}

/// Opens the paired and the heard devices not asked for yet; with `again`, as on Refresh, also those that did not
/// answer, and a scan starts. Runs with every look for ports; reads the list of paired devices only now and then.
/// While a controller of any kind is `busy`, scans start only on Refresh: one plugged in is the one played.
pub(crate) fn wake(again: bool, busy: bool) {
    static LOOKED: Mutex<Option<Instant>> = Mutex::new(None);
    let due = {
        let mut looked = LOOKED.lock().unwrap();
        let due = again || looked.is_none_or(|t| t.elapsed() >= LOOK);
        if due {
            *looked = Some(Instant::now());
        }
        due
    };
    if let Err(e) = jni_with_env(|env| open_all(env, again, due)) {
        crate::say!("Bluetooth controllers: {e}");
    }
    let none_open = !held().lock().unwrap().values().any(|h| h.device.is_some());
    let wanted = again || (due && AUTO.load(Ordering::Relaxed) && none_open && !busy);
    if !wanted {
        return;
    }
    let heard = names().lock().unwrap().len();
    let quiet = if again || heard > HEARD.swap(heard, Ordering::Relaxed) { 0 } else { QUIET.load(Ordering::Relaxed) };
    // With no device paired or ever heard, the launch's scan is the only automatic one.
    let most = if heard == 0 { 1 } else { QUIET_SCANS };
    if quiet >= most {
        return;
    }
    QUIET.store(quiet + 1, Ordering::Relaxed);
    if quiet + 1 == most && !again {
        crate::say!("Bluetooth scan: the last automatic one, {most} heard nothing new; Refresh looks again");
    }
    scan();
}

/// Listens for Bluetooth MIDI devices nearby for a while.
fn scan() {
    let answer = call(|env, class| {
        let sig = jni_sig!("(Landroid/content/Context;I)I");
        let args = [JValue::from(android_context()), JValue::Int(LISTEN_MS)];
        env.call_static_method(class, jni_str!("scan"), sig, &args)?.i()
    });
    let answer = answer.unwrap_or_else(|e| {
        crate::say!("Bluetooth scan could not start: {e}");
        3
    });
    SCANNED.store(answer, Ordering::Relaxed);
    crate::say!(
        "Bluetooth scan: {} ({} heard so far, last failure code {})",
        match answer {
            0 => "listening for MIDI devices",
            1 => "Bluetooth is off",
            2 => "waiting for Nearby devices permission",
            _ => "failed",
        },
        names().lock().unwrap().len(),
        call(|env, class| env.call_static_method(class, jni_str!("failure"), jni_sig!("()I"), &[])?.i()).unwrap_or(-1),
    );
}

/// How Bluetooth looking stands, for the settings page.
pub(crate) fn status() -> &'static str {
    let scanning = call(|env, class| env.call_static_method(class, jni_str!("scanning"), jni_sig!("()Z"), &[])?.z())
        .unwrap_or(false);
    if scanning {
        return "Looking for controllers nearby";
    }
    match SCANNED.load(Ordering::Relaxed) {
        1 => "Bluetooth is off",
        2 => "Allow Nearby devices for DJ Sugar, then look again",
        3 => "Could not look for controllers",
        0 => "Turn the controller on and look again if it is not listed",
        _ => "",
    }
}

/// Each Bluetooth MIDI device known, by name, with how it stands.
pub(crate) fn devices() -> Vec<(String, String)> {
    let names = names().lock().unwrap().clone();
    let held = held().lock().unwrap();
    let mut out: Vec<(String, String)> = names
        .iter()
        .map(|(address, name)| {
            let state = match held.get(address) {
                Some(h) if h.device.is_some() => "Connected",
                Some(h) if !h.answered && h.asked.elapsed() < PATIENCE => "Connecting",
                Some(_) => "Did not answer",
                None => "Found",
            };
            (name.clone(), state.to_owned())
        })
        .collect();
    out.sort();
    out
}

/// Whether the system is still opening a Bluetooth device. Until it has answered, it refuses to open any other MIDI
/// device for this app (it trips over the half-open one), so the wired ones wait for it.
pub(crate) fn pending() -> bool {
    held().lock().unwrap().values().any(|h| !h.answered && h.asked.elapsed() < PATIENCE)
}

/// Drops an error the system raised on this thread while a device was opened; left in place it ends the app when
/// the thread does. Attached without the usual stashing of a pending error, so this one is what gets cleared.
pub(crate) fn calm() {
    let config = || AttachConfig::new().exceptions_policy(AttachmentExceptionPolicy::Ignore);
    let _ = jni_get_vm().attach_current_thread_with_config(config, None, |env| {
        env.exception_clear();
        Ok::<_, Error>(())
    });
}

fn service<'a>(env: &mut Env<'a>, name: &str) -> Result<JObject<'a>, Error> {
    let name = env.new_string(name)?;
    let sig = jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;");
    env.call_method(android_context(), jni_str!("getSystemService"), sig, &[JValue::from(&name)])?.l()
}

fn text(env: &mut Env<'_>, of: &JObject<'_>, method: &jni::strings::JNIStr) -> Result<String, Error> {
    let s = env.call_method(of, method, jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
    if s.is_null() {
        return Ok(String::new());
    }
    env.cast_local::<JString>(s)?.try_to_string(env)
}

/// Whether the user lets the app reach paired devices.
fn allowed(env: &mut Env<'_>) -> Result<bool, Error> {
    let perm = env.new_string("android.permission.BLUETOOTH_CONNECT")?;
    let sig = jni_sig!("(Ljava/lang/String;)I");
    Ok(env.call_method(android_context(), jni_str!("checkSelfPermission"), sig, &[JValue::from(&perm)])?.i()? == 0)
}

fn open_all(env: &mut Env<'_>, again: bool, paired_too: bool) -> Result<(), Error> {
    // With no look at the paired ones due and none heard, the system is asked nothing.
    let found = djsugar_hid::android::listed_plain(jni_str!("found"));
    if !paired_too && found.is_empty() {
        return Ok(());
    }
    if !allowed(env)? {
        crate::say!("Bluetooth controllers: Nearby devices permission not granted");
        return Ok(());
    }
    let bluetooth = service(env, "bluetooth")?;
    if bluetooth.is_null() {
        return Ok(());
    }
    let sig = jni_sig!("()Landroid/bluetooth/BluetoothAdapter;");
    let adapter = env.call_method(&bluetooth, jni_str!("getAdapter"), sig, &[])?.l()?;
    if adapter.is_null() || !env.call_method(&adapter, jni_str!("isEnabled"), jni_sig!("()Z"), &[])?.z()? {
        if paired_too {
            crate::say!("Bluetooth controllers: Bluetooth is off");
        }
        return Ok(());
    }
    let midi = service(env, "midi")?;
    if midi.is_null() {
        return Ok(());
    }
    if paired_too {
        let paired =
            env.call_method(&adapter, jni_str!("getBondedDevices"), jni_sig!("()Ljava/util/Set;"), &[])?.l()?;
        if !paired.is_null() {
            let paired = env.call_method(&paired, jni_str!("toArray"), jni_sig!("()[Ljava/lang/Object;"), &[])?.l()?;
            let paired = env.cast_local::<JObjectArray>(paired)?;
            for i in 0..paired.len(env)? {
                let device = paired.get_element(env, i)?;
                let kind = env.call_method(&device, jni_str!("getType"), jni_sig!("()I"), &[])?.i()?;
                let offers = offers(env, &device)?;
                let address = text(env, &device, jni_str!("getAddress"))?;
                let name = text(env, &device, jni_str!("getName"))?;
                if !paired_midi(kind, offers.as_deref()) {
                    if again {
                        crate::say!(
                            "Bluetooth: paired {name:?} left alone (type {kind}, {})",
                            offers.map_or("services unknown".to_owned(), |o| format!("{} services, no MIDI", o.len()))
                        );
                    }
                    continue;
                }
                names().lock().unwrap().entry(address.clone()).or_insert(if name.is_empty() {
                    address.clone()
                } else {
                    name
                });
                open_one(env, &midi, &device, address, again)?;
            }
        }
    }
    // Those a scan heard: they offer MIDI, as the scan looks only for that.
    for line in found {
        let Some((address, name)) = line.split_once('\t') else { continue };
        names().lock().unwrap().insert(address.to_owned(), name.to_owned());
        let device = {
            let a = env.new_string(address)?;
            let sig = jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/bluetooth/BluetoothDevice;");
            let class = djsugar_hid::android::gear()?;
            let args = [JValue::from(android_context()), JValue::from(&a)];
            env.call_static_method(class, jni_str!("device"), sig, &args)?.l()?
        };
        if !device.is_null() {
            open_one(env, &midi, &device, address.to_owned(), again)?;
        }
    }
    Ok(())
}

/// Hands the device at `address` to the system's MIDI service, when it is due.
fn open_one(
    env: &mut Env<'_>,
    midi: &JObject<'_>,
    device: &JObject<'_>,
    address: String,
    again: bool,
) -> Result<(), Error> {
    if !due(env, &address, again) {
        return Ok(());
    }
    crate::say!("Bluetooth: asking the system to open {address} as a MIDI device");
    let listener = [jni_str!("android.media.midi.MidiManager$OnDeviceOpenedListener")];
    let listener = DynamicProxy::build(env, &LoaderContext::None, listener, {
        let address = address.clone();
        move |env, method, args| {
            if method.get_name(env)?.try_to_string(env)? == "onDeviceOpened" {
                let first =
                    if args.is_null() || args.len(env)? == 0 { JObject::null() } else { args.get_element(env, 0)? };
                let opened = if first.is_null() { None } else { env.new_global_ref(first).ok() };
                crate::say!(
                    "Bluetooth: {address} {}",
                    if opened.is_some() { "opened as a MIDI device" } else { "could not be opened as a MIDI device" }
                );
                if let Some(h) = held().lock().unwrap().get_mut(&address) {
                    h.answered = true;
                    h.device = opened;
                }
            }
            Ok(JObject::null())
        }
    })?;
    let none = JObject::null();
    let args = [JValue::from(device), JValue::from(&*listener), JValue::from(&none)];
    // Noted before the system is asked: its answer may come first, on another thread.
    held()
        .lock()
        .unwrap()
        .insert(address.clone(), Held { asked: Instant::now(), answered: false, device: None, listener: None });
    let sig = jni_sig!(
        "(Landroid/bluetooth/BluetoothDevice;Landroid/media/midi/MidiManager$OnDeviceOpenedListener;Landroid/os/Handler;)V"
    );
    env.call_method(midi, jni_str!("openBluetoothDevice"), sig, &args)?;
    if let Some(h) = held().lock().unwrap().get_mut(&address) {
        h.listener = Some(listener);
    }
    Ok(())
}

/// Whether to open the device at `address` now. Each one is asked for once: again by itself only after it was
/// open and went away, and after it did not answer only when the user asks (`again`).
fn due(env: &mut Env<'_>, address: &str, again: bool) -> bool {
    let mut all = held().lock().unwrap();
    let Some(h) = all.get(address) else { return true };
    let state = match &h.device {
        _ if !h.answered && h.asked.elapsed() < PATIENCE => Asked::Waiting,
        _ if !h.answered => Asked::Silent,
        None => Asked::Refused,
        Some(device) if connected(env, device.as_obj()).unwrap_or(false) => Asked::Open,
        Some(_) => Asked::Gone,
    };
    if !ask_again(state, again) {
        return false;
    }
    if let Some(device) = &h.device {
        let _ = env.call_method(device.as_obj(), jni_str!("close"), jni_sig!("()V"), &[]);
        env.exception_clear();
    }
    crate::say!("Bluetooth: {address} asked for again ({state:?})");
    all.remove(address);
    true
}

/// The services the device offers, as the system last heard them; `None` when it has not said.
fn offers(env: &mut Env<'_>, device: &JObject<'_>) -> Result<Option<Vec<String>>, Error> {
    let offers = env.call_method(device, jni_str!("getUuids"), jni_sig!("()[Landroid/os/ParcelUuid;"), &[])?.l()?;
    if offers.is_null() {
        return Ok(None);
    }
    let offers = env.cast_local::<JObjectArray>(offers)?;
    let mut out = Vec::new();
    for i in 0..offers.len(env)? {
        let one = offers.get_element(env, i)?;
        out.push(text(env, &one, jni_str!("toString"))?);
    }
    Ok(Some(out))
}

/// Whether the system still lists the opened device among its MIDI devices.
fn connected(env: &mut Env<'_>, device: &JObject<'_>) -> Result<bool, Error> {
    let info =
        env.call_method(device, jni_str!("getInfo"), jni_sig!("()Landroid/media/midi/MidiDeviceInfo;"), &[])?.l()?;
    let id = env.call_method(&info, jni_str!("getId"), jni_sig!("()I"), &[])?.i()?;
    let midi = service(env, "midi")?;
    let sig = jni_sig!("()[Landroid/media/midi/MidiDeviceInfo;");
    let listed = env.call_method(&midi, jni_str!("getDevices"), sig, &[])?.l()?;
    let listed = env.cast_local::<JObjectArray>(listed)?;
    for i in 0..listed.len(env)? {
        let other = listed.get_element(env, i)?;
        if env.call_method(&other, jni_str!("getId"), jni_sig!("()I"), &[])?.i()? == id {
            return Ok(true);
        }
    }
    Ok(false)
}
