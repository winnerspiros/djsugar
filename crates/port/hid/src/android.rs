//! USB HID on a phone. Android gives apps no hidraw nodes; a USB device is opened through its USB manager once the
//! user allows it. This side does the opening and the transfers over JNI; the app's `Gear` class is still called
//! for Bluetooth scanning, whose results Android hands only to a Java callback object.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use jni::errors::Error;
use jni::objects::{JByteArray, JClass, JClassLoader, JObject, JObjectArray, JString, JValue};
use jni::refs::{Global, LoaderContext};
use jni::strings::JNIStr;
use jni::{Env, jni_sig, jni_str};
use jni_min_helper::{android_context, jni_with_env};

use crate::DeviceInfo;

/// The app's own class that reaches Bluetooth controllers through Java, loaded through the app's class loader: a
/// thread started from Rust would look in the system's and not find it.
pub fn gear() -> Result<&'static Global<JClass<'static>>, Error> {
    static GEAR: OnceLock<Global<JClass<'static>>> = OnceLock::new();
    if let Some(g) = GEAR.get() {
        return Ok(g);
    }
    let class = jni_with_env(|env| {
        let sig = jni_sig!("()Ljava/lang/ClassLoader;");
        let loader = env.call_method(android_context(), jni_str!("getClassLoader"), sig, &[])?.l()?;
        let loader = env.cast_local::<JClassLoader>(loader)?;
        let class = LoaderContext::Loader(&loader).load_class(env, jni_str!("app.djsugar.Gear"), true)?;
        env.new_global_ref(class)
    })?;
    Ok(GEAR.get_or_init(|| class))
}

/// Calls a static method of `Gear`; a Java error it raised is caught and returned, so it cannot end the thread later.
pub fn call<R>(f: impl FnOnce(&mut Env<'_>, &JClass<'_>) -> Result<R, Error>) -> Result<R, Error> {
    let class = gear()?;
    java(|env| f(env, class))
}

/// Runs `f` with the thread's JNI environment; a Java error it raised is caught and returned.
fn java<R>(f: impl FnOnce(&mut Env<'_>) -> Result<R, Error>) -> Result<R, Error> {
    jni_with_env(f)
}

fn strings(env: &mut Env<'_>, list: JObject<'_>) -> Result<Vec<String>, Error> {
    if list.is_null() {
        return Ok(Vec::new());
    }
    let list = env.cast_local::<JObjectArray<JString>>(list)?;
    let mut out = Vec::new();
    for i in 0..list.len(env)? {
        out.push(list.get_element(env, i)?.try_to_string(env)?);
    }
    Ok(out)
}

/// The `String[]` a static `Gear` method with no arguments returns.
pub fn listed_plain(method: &JNIStr) -> Vec<String> {
    call(|env, class| {
        let list = env.call_static_method(class, method, jni_sig!("()[Ljava/lang/String;"), &[])?;
        strings(env, list.l()?)
    })
    .unwrap_or_default()
}

/// `UsbConstants.USB_CLASS_HID`, `USB_ENDPOINT_XFER_INT` and `USB_DIR_IN`.
const CLASS_HID: i32 = 3;
const XFER_INT: i32 = 3;
const DIR_IN: i32 = 0x80;
/// The broadcast the user's answer comes back as, and `PendingIntent.FLAG_MUTABLE`.
const GRANT: &str = "app.djsugar.USB_GRANT";
const FLAG_MUTABLE: i32 = 0x0200_0000;

fn int(env: &mut Env<'_>, o: &JObject<'_>, method: &JNIStr) -> Result<i32, Error> {
    env.call_method(o, method, jni_sig!("()I"), &[])?.i()
}

fn text(env: &mut Env<'_>, o: &JObject<'_>, method: &JNIStr) -> Result<String, Error> {
    let s = env.call_method(o, method, jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
    if s.is_null() {
        return Ok(String::new());
    }
    env.cast_local::<JString>(s)?.try_to_string(env)
}

/// The system's USB manager; null on a system without USB host.
fn manager<'l>(env: &mut Env<'l>) -> Result<JObject<'l>, Error> {
    let name = env.new_string("usb")?;
    let sig = jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;");
    env.call_method(android_context(), jni_str!("getSystemService"), sig, &[JValue::from(&name)])?.l()
}

fn device_map<'l>(env: &mut Env<'l>, m: &JObject<'_>) -> Result<JObject<'l>, Error> {
    env.call_method(m, jni_str!("getDeviceList"), jni_sig!("()Ljava/util/HashMap;"), &[])?.l()
}

/// The devices plugged in now.
fn devices<'l>(env: &mut Env<'l>, m: &JObject<'_>) -> Result<Vec<JObject<'l>>, Error> {
    let map = device_map(env, m)?;
    let values = env.call_method(&map, jni_str!("values"), jni_sig!("()Ljava/util/Collection;"), &[])?.l()?;
    let all = env.call_method(&values, jni_str!("toArray"), jni_sig!("()[Ljava/lang/Object;"), &[])?.l()?;
    let all = env.cast_local::<JObjectArray>(all)?;
    let mut out = Vec::new();
    for i in 0..all.len(env)? {
        out.push(all.get_element(env, i)?);
    }
    Ok(out)
}

/// The interfaces of a device.
fn faces<'l>(env: &mut Env<'l>, d: &JObject<'_>) -> Result<Vec<JObject<'l>>, Error> {
    let mut out = Vec::new();
    for i in 0..int(env, d, jni_str!("getInterfaceCount"))? {
        let sig = jni_sig!("(I)Landroid/hardware/usb/UsbInterface;");
        out.push(env.call_method(d, jni_str!("getInterface"), sig, &[JValue::Int(i)])?.l()?);
    }
    Ok(out)
}

fn permitted(env: &mut Env<'_>, m: &JObject<'_>, d: &JObject<'_>) -> Result<bool, Error> {
    let sig = jni_sig!("(Landroid/hardware/usb/UsbDevice;)Z");
    env.call_method(m, jni_str!("hasPermission"), sig, &[JValue::from(d)])?.z()
}

/// One HID interface of a USB device plugged in.
struct Found {
    name: String,
    vendor: i32,
    product: i32,
    face: i32,
    label: String,
    serial: String,
}

fn found() -> Vec<Found> {
    java(|env| {
        let m = manager(env)?;
        let mut out = Vec::new();
        if m.is_null() {
            return Ok(out);
        }
        for d in devices(env, &m)? {
            let label = text(env, &d, jni_str!("getProductName"))?;
            // Android gives the serial only once the user allows the device, and refuses it with an exception before.
            let serial = if permitted(env, &m, &d)? {
                let s = text(env, &d, jni_str!("getSerialNumber"));
                if s.is_err() {
                    env.exception_clear();
                }
                s.unwrap_or_default()
            } else {
                String::new()
            };
            let name = text(env, &d, jni_str!("getDeviceName"))?;
            let vendor = int(env, &d, jni_str!("getVendorId"))?;
            let product = int(env, &d, jni_str!("getProductId"))?;
            for f in faces(env, &d)? {
                if int(env, &f, jni_str!("getInterfaceClass"))? == CLASS_HID {
                    let face = int(env, &f, jni_str!("getId"))?;
                    let (name, label, serial) = (name.clone(), label.clone(), serial.clone());
                    out.push(Found { name, vendor, product, face, label, serial });
                }
            }
        }
        Ok(out)
    })
    .unwrap_or_default()
}

/// An interface opened: the connection, the interface and its interrupt endpoints.
struct Open {
    link: Global<JObject<'static>>,
    face: Global<JObject<'static>>,
    face_id: i32,
    input: Global<JObject<'static>>,
    input_size: i32,
    output: Option<Global<JObject<'static>>>,
}

type Opened = Mutex<HashMap<i32, Arc<Open>>>;

fn opened() -> &'static Opened {
    static OPEN: OnceLock<Opened> = OnceLock::new();
    OPEN.get_or_init(Mutex::default)
}

/// The devices the user was asked to allow: each asked once until [`forget`].
fn asked() -> &'static Mutex<HashSet<String>> {
    static ASKED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ASKED.get_or_init(Mutex::default)
}

fn get(h: i32) -> Option<Arc<Open>> {
    opened().lock().ok()?.get(&h).cloned()
}

/// Asks the user to allow the device; the answer comes back to the app as the `GRANT` broadcast.
fn ask(env: &mut Env<'_>, m: &JObject<'_>, d: &JObject<'_>) -> Result<(), Error> {
    let action = env.new_string(GRANT)?;
    let sig = jni_sig!("(Ljava/lang/String;)V");
    let intent = env.new_object(jni_str!("android/content/Intent"), sig, &[JValue::from(&action)])?;
    let sig = jni_sig!("()Ljava/lang/String;");
    let package = env.call_method(android_context(), jni_str!("getPackageName"), sig, &[])?.l()?;
    let sig = jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;");
    env.call_method(&intent, jni_str!("setPackage"), sig, &[JValue::from(&package)])?;
    let sig = jni_sig!("(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;");
    let args = [JValue::from(android_context()), JValue::Int(0), JValue::from(&intent), JValue::Int(FLAG_MUTABLE)];
    let pending =
        env.call_static_method(jni_str!("android/app/PendingIntent"), jni_str!("getBroadcast"), sig, &args)?.l()?;
    let sig = jni_sig!("(Landroid/hardware/usb/UsbDevice;Landroid/app/PendingIntent;)V");
    env.call_method(m, jni_str!("requestPermission"), sig, &[JValue::from(d), JValue::from(&pending)])?;
    Ok(())
}

/// The first interrupt endpoint each way of an interface.
fn endpoints<'l>(env: &mut Env<'l>, f: &JObject<'_>) -> Result<(Option<JObject<'l>>, Option<JObject<'l>>), Error> {
    let (mut input, mut output) = (None, None);
    for i in 0..int(env, f, jni_str!("getEndpointCount"))? {
        let sig = jni_sig!("(I)Landroid/hardware/usb/UsbEndpoint;");
        let e = env.call_method(f, jni_str!("getEndpoint"), sig, &[JValue::Int(i)])?.l()?;
        if int(env, &e, jni_str!("getType"))? != XFER_INT {
            continue;
        }
        if int(env, &e, jni_str!("getDirection"))? == DIR_IN {
            if input.is_none() {
                input = Some(e);
            }
        } else if output.is_none() {
            output = Some(e);
        }
    }
    Ok((input, output))
}

/// Opens the HID interface `face` of the device called `name`: its handle, -1 when it cannot be opened, -2 while
/// the user is being asked to allow it.
fn open_hid(name: &str, face: i32) -> Result<i32, Error> {
    static NEXT: AtomicI32 = AtomicI32::new(1);
    java(|env| {
        let m = manager(env)?;
        if m.is_null() {
            return Ok(-1);
        }
        let map = device_map(env, &m)?;
        let key = env.new_string(name)?;
        let sig = jni_sig!("(Ljava/lang/Object;)Ljava/lang/Object;");
        let d = env.call_method(&map, jni_str!("get"), sig, &[JValue::from(&key)])?.l()?;
        if d.is_null() {
            return Ok(-1);
        }
        if !permitted(env, &m, &d)? {
            if asked().lock().is_ok_and(|mut a| a.insert(name.to_owned())) {
                ask(env, &m, &d)?;
            }
            return Ok(-2);
        }
        let mut chosen = None;
        for f in faces(env, &d)? {
            if int(env, &f, jni_str!("getId"))? == face && int(env, &f, jni_str!("getInterfaceClass"))? == CLASS_HID {
                chosen = Some(f);
                break;
            }
        }
        let Some(f) = chosen else { return Ok(-1) };
        let sig = jni_sig!("(Landroid/hardware/usb/UsbDevice;)Landroid/hardware/usb/UsbDeviceConnection;");
        let link = env.call_method(&m, jni_str!("openDevice"), sig, &[JValue::from(&d)])?.l()?;
        if link.is_null() {
            return Ok(-1);
        }
        let sig = jni_sig!("(Landroid/hardware/usb/UsbInterface;Z)Z");
        if !env.call_method(&link, jni_str!("claimInterface"), sig, &[JValue::from(&f), JValue::Bool(true)])?.z()? {
            env.call_method(&link, jni_str!("close"), jni_sig!("()V"), &[])?;
            return Ok(-1);
        }
        let (Some(input), output) = endpoints(env, &f)? else {
            let sig = jni_sig!("(Landroid/hardware/usb/UsbInterface;)Z");
            env.call_method(&link, jni_str!("releaseInterface"), sig, &[JValue::from(&f)])?;
            env.call_method(&link, jni_str!("close"), jni_sig!("()V"), &[])?;
            return Ok(-1);
        };
        let output = match output {
            Some(o) => Some(env.new_global_ref(o)?),
            None => None,
        };
        let open = Open {
            input_size: int(env, &input, jni_str!("getMaxPacketSize"))?,
            input: env.new_global_ref(input)?,
            output,
            face_id: face,
            face: env.new_global_ref(f)?,
            link: env.new_global_ref(link)?,
        };
        let h = NEXT.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut all) = opened().lock() {
            all.insert(h, Arc::new(open));
        }
        Ok(h)
    })
}

/// Whether the device is still attached; a read timing out looks like a read of nothing.
fn attached(o: &Open) -> Result<bool, Error> {
    java(|env| {
        let m = manager(env)?;
        if m.is_null() {
            return Ok(false);
        }
        for d in devices(env, &m)? {
            for f in faces(env, &d)? {
                let sig = jni_sig!("(Ljava/lang/Object;)Z");
                let same = env.call_method(&f, jni_str!("equals"), sig, &[JValue::from(&*o.face)]);
                if same?.z()? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    })
}

/// A transfer over the interrupt endpoint `e`: the bytes moved, or below 0 when none were.
fn bulk(env: &mut Env<'_>, o: &Open, e: &JObject<'_>, data: &JByteArray<'_>, len: i32, ms: i32) -> Result<i32, Error> {
    let sig = jni_sig!("(Landroid/hardware/usb/UsbEndpoint;[BII)I");
    let args = [JValue::from(e), JValue::from(data), JValue::Int(len), JValue::Int(ms)];
    env.call_method(&*o.link, jni_str!("bulkTransfer"), sig, &args)?.i()
}

/// HID's SET_REPORT (0x21, 0x09) or GET_REPORT (0xA1, 0x01) to the interface, for a report `kind` and ID.
fn control(
    env: &mut Env<'_>,
    o: &Open,
    request: (i32, i32),
    report: (i32, u8),
    data: &JByteArray<'_>,
) -> Result<i32, Error> {
    let len = i32::try_from(data.len(env)?).unwrap_or(i32::MAX);
    let value = (report.0 << 8) | i32::from(report.1);
    let args = [
        JValue::Int(request.0),
        JValue::Int(request.1),
        JValue::Int(value),
        JValue::Int(o.face_id),
        JValue::from(data),
        JValue::Int(len),
        JValue::Int(1000),
    ];
    env.call_method(&*o.link, jni_str!("controlTransfer"), jni_sig!("(IIII[BII)I"), &args)?.i()
}

/// A report without a leading 0, for devices that do not number their reports.
fn body(report: &[u8]) -> &[u8] {
    match report {
        [0, rest @ ..] => rest,
        _ => report,
    }
}

pub struct Hid;

impl Hid {
    pub fn new() -> Result<Self, String> {
        jni_with_env(|_| Ok(Self)).map_err(|e: Error| e.to_string())
    }

    /// The HID interfaces of the USB devices from these vendors plugged in now. Android reads no report
    /// descriptor before the user allows a device, so they are told apart by their interface number.
    pub fn scan(&mut self, vendors: &[u16]) -> Vec<DeviceInfo> {
        let mut out: Vec<DeviceInfo> = found()
            .into_iter()
            .filter_map(|f| {
                let vendor_id = f.vendor as u16;
                if !vendors.contains(&vendor_id) {
                    return None;
                }
                Some(DeviceInfo {
                    path: CString::new(format!("{}#{}", f.name, f.face)).ok()?,
                    vendor_id,
                    product_id: f.product as u16,
                    usage_page: 0,
                    usage: 0,
                    interface: f.face,
                    product: f.label,
                    serial: f.serial,
                })
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    pub fn open(&self, d: &DeviceInfo) -> Result<Device, String> {
        let path = d.path.to_str().map_err(|e| e.to_string())?;
        let name = path.rsplit_once('#').map_or(path, |(n, _)| n);
        match open_hid(name, d.interface).map_err(|e| e.to_string())? {
            -2 => Err(WAITING.into()),
            h if h > 0 => Ok(Device(h, Cell::new(Instant::now()))),
            _ => Err(format!("{} could not be opened", d.product)),
        }
    }
}

/// What opening says while the user is asked to allow the device.
pub const WAITING: &str = "waiting for the user to allow the USB device";

/// Asks again for devices the user was asked about, as on Refresh; Bluetooth's asking is kept in `Gear`.
pub fn forget() {
    if let Ok(mut a) = asked().lock() {
        a.clear();
    }
    let _ = call(|env, class| env.call_static_method(class, jni_str!("forget"), jni_sig!("()V"), &[]).map(|_| ()));
}

/// An open device: its handle, and when it was last seen attached.
pub struct Device(i32, Cell<Instant>);

/// How often a device that sends nothing is looked for among those attached.
const LOOK: Duration = Duration::from_secs(1);

impl Drop for Device {
    fn drop(&mut self) {
        let Some(o) = opened().lock().ok().and_then(|mut all| all.remove(&self.0)) else { return };
        let _ = java(|env| {
            let sig = jni_sig!("(Landroid/hardware/usb/UsbInterface;)Z");
            env.call_method(&*o.link, jni_str!("releaseInterface"), sig, &[JValue::from(&*o.face)])?;
            env.call_method(&*o.link, jni_str!("close"), jni_sig!("()V"), &[]).map(|_| ())
        });
    }
}

impl Device {
    /// Waits up to `timeout_ms` for an input report; `Ok(0)` when none came.
    pub fn read(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        let o = get(self.0).ok_or("device disconnected")?;
        let size = o.input_size.max(64);
        let got = java(|env| {
            let data = env.new_byte_array(size as usize)?;
            let n = bulk(env, &o, &o.input, &data, size, timeout_ms.max(1))?;
            let mut all = env.convert_byte_array(&data)?;
            all.truncate(n.max(0) as usize);
            Ok(all)
        })
        .map_err(|e| e.to_string())?;
        if got.is_empty() && self.1.get().elapsed() >= LOOK {
            // Nothing came for a while: is it still there?
            self.1.set(Instant::now());
            if !attached(&o).map_err(|e| e.to_string())? {
                return Err("device disconnected".into());
            }
        }
        let n = got.len().min(buf.len());
        buf[..n].copy_from_slice(&got[..n]);
        Ok(n)
    }

    /// Sends an output report starting with its report ID (0 when the device does not number them).
    pub fn write(&self, report: &[u8]) -> Result<(), String> {
        let o = get(self.0).ok_or("device disconnected")?;
        let &[id, ..] = report else { return Err("the device refused the report (write)".into()) };
        let b = body(report);
        let sent = java(|env| {
            let data = env.byte_array_from_slice(b)?;
            match &o.output {
                Some(out) => bulk(env, &o, out, &data, b.len() as i32, 1000),
                None => control(env, &o, (0x21, 0x09), (2, id), &data),
            }
        })
        .map_err(|e| e.to_string())?;
        if sent >= 0 { Ok(()) } else { Err("the device refused the report (write)".into()) }
    }

    /// Sends a feature report starting with its report ID.
    pub fn send_feature(&self, report: &[u8]) -> Result<(), String> {
        let o = get(self.0).ok_or("device disconnected")?;
        let &[id, ..] = report else { return Err("the device refused the report (feature)".into()) };
        let sent = java(|env| {
            let data = env.byte_array_from_slice(body(report))?;
            control(env, &o, (0x21, 0x09), (3, id), &data)
        })
        .map_err(|e| e.to_string())?;
        if sent >= 0 { Ok(()) } else { Err("the device refused the report (feature)".into()) }
    }

    /// Asks for an input (1) or feature (3) report: its data without the report ID, None when refused.
    fn get(&self, kind: i32, id: u8) -> Option<Vec<u8>> {
        let o = get(self.0)?;
        let mut got = java(|env| {
            let data = env.new_byte_array(256)?;
            let n = control(env, &o, (0xA1, 0x01), (kind, id), &data)?;
            let mut all = env.convert_byte_array(&data)?;
            all.truncate(n.max(0) as usize);
            Ok(all)
        })
        .ok()?;
        if id != 0 && got.first() == Some(&id) {
            got.remove(0);
        }
        (!got.is_empty()).then_some(got)
    }

    pub fn get_input(&self, id: u8) -> Option<Vec<u8>> {
        self.get(1, id)
    }

    pub fn get_feature(&self, id: u8) -> Option<Vec<u8>> {
        self.get(3, id)
    }
}
