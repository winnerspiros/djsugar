//! Bluetooth controllers on a phone. The system lists a Bluetooth MIDI device beside the wired ones only once an app
//! has opened it, so the MIDI devices paired in the system's settings, and those a scan hears nearby, are opened here
//! and held; from then on they are found and read like any other port.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::ble_rules::{Asked, ask_again, paired_midi};
use djsugar_hid::android::call;
use jni::JNIEnv;
use jni::errors::Error;
use jni::objects::{GlobalRef, JObject, JObjectArray, JString, JValue};
use jni_min_helper::{JObjectGet, JniProxy, android_context, jni_with_env};

/// How often the list of paired devices is read for new ones, and an automatic scan may start.
const LOOK: Duration = Duration::from_secs(30);
/// How long the system is given to answer; it gives up on a device that is not there in about this time.
const PATIENCE: Duration = Duration::from_secs(40);
/// How long one scan listens.
const LISTEN_MS: i32 = 12_000;
/// Scans in a row that may start by themselves and hear nothing new; after them only Refresh scans, since each
/// keeps the radio listening 12 s of every 30.
const QUIET_SCANS: usize = 3;
const LISTENER: &str = "android/media/midi/MidiManager$OnDeviceOpenedListener";
const OPEN: &str =
    "(Landroid/bluetooth/BluetoothDevice;Landroid/media/midi/MidiManager$OnDeviceOpenedListener;Landroid/os/Handler;)V";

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
    device: Option<GlobalRef>,
    /// What the system answers to; kept for as long as it may.
    listener: Option<JniProxy>,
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
    if let Err(e) = jni_with_env(|env| {
        let done = open_all(env, again, due);
        let _ = env.exception_clear();
        done
    }) {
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
        let sig = "(Landroid/content/Context;I)I";
        env.call_static_method(class, "scan", sig, &[JValue::from(android_context()), JValue::Int(LISTEN_MS)])?.i()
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
        call(|env, class| env.call_static_method(class, "failure", "()I", &[])?.i()).unwrap_or(-1),
    );
}

/// How Bluetooth looking stands, for the settings page.
pub(crate) fn status() -> &'static str {
    let scanning = call(|env, class| env.call_static_method(class, "scanning", "()Z", &[])?.z()).unwrap_or(false);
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
/// the thread does.
pub(crate) fn calm() {
    let _ = jni_with_env(|env| env.exception_clear());
}

fn service<'a>(env: &mut JNIEnv<'a>, name: &str) -> Result<JObject<'a>, Error> {
    let name = env.new_string(name)?;
    let sig = "(Ljava/lang/String;)Ljava/lang/Object;";
    env.call_method(android_context(), "getSystemService", sig, &[JValue::from(&name)])?.l()
}

fn text(env: &mut JNIEnv<'_>, of: &JObject<'_>, method: &str) -> Result<String, Error> {
    let s: JString<'_> = env.call_method(of, method, "()Ljava/lang/String;", &[])?.l()?.into();
    if s.is_null() {
        return Ok(String::new());
    }
    let text = env.get_string(&s)?.to_string_lossy().into_owned();
    Ok(text)
}

/// Whether the user lets the app reach paired devices.
fn allowed(env: &mut JNIEnv<'_>) -> Result<bool, Error> {
    let perm = env.new_string("android.permission.BLUETOOTH_CONNECT")?;
    let sig = "(Ljava/lang/String;)I";
    Ok(env.call_method(android_context(), "checkSelfPermission", sig, &[JValue::from(&perm)])?.i()? == 0)
}

fn open_all(env: &mut JNIEnv<'_>, again: bool, paired_too: bool) -> Result<(), Error> {
    // With no look at the paired ones due and none heard, the system is asked nothing.
    let found = djsugar_hid::android::listed_plain("found");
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
    let adapter = env.call_method(&bluetooth, "getAdapter", "()Landroid/bluetooth/BluetoothAdapter;", &[])?.l()?;
    if adapter.is_null() || !env.call_method(&adapter, "isEnabled", "()Z", &[])?.z()? {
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
        let paired = env.call_method(&adapter, "getBondedDevices", "()Ljava/util/Set;", &[])?.l()?;
        if !paired.is_null() {
            let paired: JObjectArray<'_> =
                env.call_method(&paired, "toArray", "()[Ljava/lang/Object;", &[])?.l()?.into();
            for i in 0..env.get_array_length(&paired)? {
                let device = env.get_object_array_element(&paired, i)?;
                let kind = env.call_method(&device, "getType", "()I", &[])?.i()?;
                let offers = offers(env, &device)?;
                let address = text(env, &device, "getAddress")?;
                let name = text(env, &device, "getName")?;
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
            let sig = "(Landroid/content/Context;Ljava/lang/String;)Landroid/bluetooth/BluetoothDevice;";
            let class = djsugar_hid::android::gear()?;
            let class: &jni::objects::JClass<'_> = class.as_obj().into();
            env.call_static_method(class, "device", sig, &[JValue::from(android_context()), JValue::from(&a)])?.l()?
        };
        if !device.is_null() {
            open_one(env, &midi, &device, address.to_owned(), again)?;
        }
    }
    Ok(())
}

/// Hands the device at `address` to the system's MIDI service, when it is due.
fn open_one(
    env: &mut JNIEnv<'_>,
    midi: &JObject<'_>,
    device: &JObject<'_>,
    address: String,
    again: bool,
) -> Result<(), Error> {
    if !due(env, &address, again) {
        return Ok(());
    }
    crate::say!("Bluetooth: asking the system to open {address} as a MIDI device");
    let listener = JniProxy::build(env, None, [LISTENER].as_slice(), {
        let address = address.clone();
        move |env, method, args| {
            if method.get_method_name(env).unwrap_or_default() == "onDeviceOpened" {
                let opened = args.first().filter(|d| !d.is_null()).and_then(|d| env.new_global_ref(d).ok());
                crate::say!(
                    "Bluetooth: {address} {}",
                    if opened.is_some() { "opened as a MIDI device" } else { "could not be opened as a MIDI device" }
                );
                if let Some(h) = held().lock().unwrap().get_mut(&address) {
                    h.answered = true;
                    h.device = opened;
                }
            }
            JniProxy::void(env)
        }
    })?;
    let none = JObject::null();
    let args = [JValue::from(device), JValue::from(&listener), JValue::from(&none)];
    // Noted before the system is asked: its answer may come first, on another thread.
    held()
        .lock()
        .unwrap()
        .insert(address.clone(), Held { asked: Instant::now(), answered: false, device: None, listener: None });
    env.call_method(midi, "openBluetoothDevice", OPEN, &args)?;
    if let Some(h) = held().lock().unwrap().get_mut(&address) {
        h.listener = Some(listener);
    }
    Ok(())
}

/// Whether to open the device at `address` now. Each one is asked for once: again by itself only after it was
/// open and went away, and after it did not answer only when the user asks (`again`).
fn due(env: &mut JNIEnv<'_>, address: &str, again: bool) -> bool {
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
        let _ = env.call_method(device.as_obj(), "close", "()V", &[]);
        let _ = env.exception_clear();
    }
    crate::say!("Bluetooth: {address} asked for again ({state:?})");
    all.remove(address);
    true
}

/// The services the device offers, as the system last heard them; `None` when it has not said.
fn offers(env: &mut JNIEnv<'_>, device: &JObject<'_>) -> Result<Option<Vec<String>>, Error> {
    let offers: JObjectArray<'_> = env.call_method(device, "getUuids", "()[Landroid/os/ParcelUuid;", &[])?.l()?.into();
    if offers.is_null() {
        return Ok(None);
    }
    let mut out = Vec::new();
    for i in 0..env.get_array_length(&offers)? {
        let one = env.get_object_array_element(&offers, i)?;
        out.push(text(env, &one, "toString")?);
    }
    Ok(Some(out))
}

/// Whether the system still lists the opened device among its MIDI devices.
fn connected(env: &mut JNIEnv<'_>, device: &JObject<'_>) -> Result<bool, Error> {
    let info = env.call_method(device, "getInfo", "()Landroid/media/midi/MidiDeviceInfo;", &[])?.l()?;
    let id = env.call_method(&info, "getId", "()I", &[])?.i()?;
    let midi = service(env, "midi")?;
    let listed: JObjectArray<'_> =
        env.call_method(&midi, "getDevices", "()[Landroid/media/midi/MidiDeviceInfo;", &[])?.l()?.into();
    for i in 0..env.get_array_length(&listed)? {
        let other = env.get_object_array_element(&listed, i)?;
        if env.call_method(&other, "getId", "()I", &[])?.i()? == id {
            return Ok(true);
        }
    }
    Ok(false)
}
