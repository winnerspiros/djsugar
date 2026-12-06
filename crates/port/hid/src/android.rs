//! USB HID on a phone. Android gives apps no hidraw nodes; a USB device is opened through its USB manager once the
//! user allows it, so the app's `Gear` class does the opening and the transfers, and this side calls it.

use std::cell::Cell;
use std::ffi::CString;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use jni::errors::Error;
use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JObjectArray, JString, JValue};
use jni::JNIEnv;
use jni_min_helper::{android_context, jni_with_env, JniClassLoader};

use crate::DeviceInfo;

/// The app's own class that reaches controllers through Java, loaded through the app's class loader: a thread
/// started from Rust would look in the system's and not find it.
pub fn gear() -> Result<&'static GlobalRef, Error> {
    static GEAR: OnceLock<GlobalRef> = OnceLock::new();
    if let Some(g) = GEAR.get() {
        return Ok(g);
    }
    let class = JniClassLoader::app_loader()?.load_class("app.djsugar.Gear")?;
    Ok(GEAR.get_or_init(|| class))
}

/// Calls a static method of `Gear`, clearing any Java error it raised so it cannot end the thread later.
pub fn call<R>(f: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>) -> Result<R, Error>) -> Result<R, Error> {
    let class = gear()?;
    jni_with_env(|env| {
        let class: &JClass<'_> = class.as_obj().into();
        let r = f(env, class);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        r
    })
}

fn strings(env: &mut JNIEnv<'_>, list: JObject<'_>) -> Result<Vec<String>, Error> {
    if list.is_null() {
        return Ok(Vec::new());
    }
    let list: JObjectArray<'_> = list.into();
    let mut out = Vec::new();
    for i in 0..env.get_array_length(&list)? {
        let s: JString<'_> = env.get_object_array_element(&list, i)?.into();
        let s = env.get_string(&s)?.to_string_lossy().into_owned();
        out.push(s);
    }
    Ok(out)
}

/// The `String[]` a static `Gear` method with no arguments but the context returns.
pub fn listed(method: &str) -> Vec<String> {
    call(|env, class| {
        let list = env.call_static_method(
            class,
            method,
            "(Landroid/content/Context;)[Ljava/lang/String;",
            &[JValue::from(android_context())],
        )?;
        strings(env, list.l()?)
    })
    .unwrap_or_default()
}

/// The `String[]` a static `Gear` method with no arguments returns.
pub fn listed_plain(method: &str) -> Vec<String> {
    call(|env, class| {
        let list = env.call_static_method(class, method, "()[Ljava/lang/String;", &[])?;
        strings(env, list.l()?)
    })
    .unwrap_or_default()
}

pub struct Hid;

impl Hid {
    pub fn new() -> Result<Self, String> {
        gear().map(|_| Self).map_err(|e| e.to_string())
    }

    /// The HID interfaces of the USB devices from these vendors plugged in now. Android reads no report
    /// descriptor before the user allows a device, so they are told apart by their interface number.
    pub fn scan(&mut self, vendors: &[u16]) -> Vec<DeviceInfo> {
        let mut out: Vec<DeviceInfo> = listed("hid")
            .iter()
            .filter_map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                let [name, vendor, product, face, label, serial] = f.as_slice() else { return None };
                let vendor_id = vendor.parse::<i32>().ok()? as u16;
                if !vendors.contains(&vendor_id) {
                    return None;
                }
                Some(DeviceInfo {
                    path: CString::new(format!("{name}#{face}")).ok()?,
                    vendor_id,
                    product_id: product.parse::<i32>().ok()? as u16,
                    usage_page: 0,
                    usage: 0,
                    interface: face.parse().ok()?,
                    product: (*label).to_owned(),
                    serial: (*serial).to_owned(),
                })
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    pub fn open(&self, d: &DeviceInfo) -> Result<Device, String> {
        let path = d.path.to_str().map_err(|e| e.to_string())?;
        let name = path.rsplit_once('#').map_or(path, |(n, _)| n);
        let handle = call(|env, class| {
            let name = env.new_string(name)?;
            let sig = "(Landroid/content/Context;Ljava/lang/String;I)I";
            let args = [JValue::from(android_context()), JValue::from(&name), JValue::Int(d.interface)];
            env.call_static_method(class, "openHid", sig, &args)?.i()
        })
        .map_err(|e| e.to_string())?;
        match handle {
            -2 => Err(WAITING.into()),
            h if h > 0 => Ok(Device(h, Cell::new(Instant::now()))),
            _ => Err(format!("{} could not be opened", d.product)),
        }
    }
}

/// What opening says while the user is asked to allow the device.
pub const WAITING: &str = "waiting for the user to allow the USB device";

/// Asks again for devices the user was asked about, as on Refresh.
pub fn forget() {
    let _ = call(|env, class| env.call_static_method(class, "forget", "()V", &[]).map(|_| ()));
}

/// An open device: its handle in `Gear`, and when it was last seen attached.
pub struct Device(i32, Cell<Instant>);

/// How often a device that sends nothing is looked for among those attached.
const LOOK: Duration = Duration::from_secs(1);

impl Drop for Device {
    fn drop(&mut self) {
        let _ = call(|env, class| env.call_static_method(class, "close", "(I)V", &[JValue::Int(self.0)]).map(|_| ()));
    }
}

fn bytes(env: &mut JNIEnv<'_>, b: JObject<'_>) -> Result<Option<Vec<u8>>, Error> {
    if b.is_null() {
        return Ok(None);
    }
    let b: JByteArray<'_> = b.into();
    Ok(Some(env.convert_byte_array(&b)?))
}

impl Device {
    /// Waits up to `timeout_ms` for an input report; `Ok(0)` when none came.
    pub fn read(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        let got = call(|env, class| {
            let args = [JValue::Int(self.0), JValue::Int(timeout_ms.max(1))];
            let r = env.call_static_method(class, "read", "(II)[B", &args)?.l()?;
            let got = bytes(env, r)?;
            if got.as_ref().is_some_and(Vec::is_empty) && self.1.get().elapsed() >= LOOK {
                // Nothing came for a while: is it still there?
                self.1.set(Instant::now());
                let sig = "(Landroid/content/Context;I)Z";
                let args = [JValue::from(android_context()), JValue::Int(self.0)];
                if !env.call_static_method(class, "attached", sig, &args)?.z()? {
                    return Ok(None);
                }
            }
            Ok(got)
        })
        .map_err(|e| e.to_string())?;
        let got = got.ok_or("device disconnected")?;
        let n = got.len().min(buf.len());
        buf[..n].copy_from_slice(&got[..n]);
        Ok(n)
    }

    fn send(&self, method: &str, report: &[u8]) -> Result<(), String> {
        let sent = call(|env, class| {
            let data = env.byte_array_from_slice(report)?;
            env.call_static_method(class, method, "(I[B)Z", &[JValue::Int(self.0), JValue::from(&data)])?.z()
        })
        .map_err(|e| e.to_string())?;
        if sent {
            Ok(())
        } else {
            Err(format!("the device refused the report ({method})"))
        }
    }

    pub fn write(&self, report: &[u8]) -> Result<(), String> {
        self.send("write", report)
    }

    pub fn send_feature(&self, report: &[u8]) -> Result<(), String> {
        self.send("feature", report)
    }

    fn get(&self, kind: i32, id: u8) -> Option<Vec<u8>> {
        call(|env, class| {
            let args = [JValue::Int(self.0), JValue::Int(kind), JValue::Int(i32::from(id))];
            let r = env.call_static_method(class, "report", "(III)[B", &args)?.l()?;
            bytes(env, r)
        })
        .ok()
        .flatten()
    }

    pub fn get_input(&self, id: u8) -> Option<Vec<u8>> {
        self.get(1, id)
    }

    pub fn get_feature(&self, id: u8) -> Option<Vec<u8>> {
        self.get(3, id)
    }
}
