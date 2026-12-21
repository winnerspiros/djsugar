//! Core ML on Apple devices: a model's `.mlmodelc` (an fp16 ML program from coremltools, compiled by Xcode), run on
//! every compute unit, so the Neural Engine where there is one. Reached through the Objective-C runtime; inputs are
//! named `in0`, `in1`.. and outputs `out0`, `out1`.. by the conversion, so their order needs no lookup.
#![allow(unsafe_code, reason = "Core ML is reached through the Objective-C runtime")]

use std::path::Path;

use crate::{Backend, Kind, Session, Spec};

/// Which of the device's units Core ML may run a model on (`MLComputeUnits`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    Cpu = 0,
    CpuAndGpu = 1,
    All = 2,
    CpuAndNeuralEngine = 3,
}

/// The values of an array with `shape` whose element at index `i` per dimension sits at `sum(i * strides)`, in
/// row-major order: Core ML pads the rows of what the Neural Engine gives back.
pub fn gather(shape: &[usize], strides: &[usize], at: impl Fn(usize) -> f32) -> Vec<f32> {
    let total: usize = shape.iter().product();
    let mut out = Vec::with_capacity(total);
    let mut index = vec![0; shape.len()];
    for _ in 0..total {
        out.push(at(index.iter().zip(strides).map(|(i, s)| i * s).sum()));
        for d in (0..shape.len()).rev() {
            index[d] += 1;
            if index[d] < shape[d] {
                break;
            }
            index[d] = 0;
        }
    }
    out
}

/// The element of `bytes` at `at` as a float, for Core ML's float types; None for another type.
/// # Safety
/// `bytes` is an array's data and `at` an element inside it.
pub unsafe fn element(data_type: i64, bytes: *const u8, at: usize) -> Option<f32> {
    // SAFETY: as the caller promises.
    unsafe {
        match data_type {
            FLOAT32 => Some(bytes.cast::<f32>().add(at).read_unaligned()),
            FLOAT16 => Some(half_to_f32(bytes.cast::<u16>().add(at).read_unaligned())),
            DOUBLE => Some(bytes.cast::<f64>().add(at).read_unaligned() as f32),
            _ => None,
        }
    }
}

const FLOAT32: i64 = 0x10000 | 32;
const FLOAT16: i64 = 0x10000 | 16;
const DOUBLE: i64 = 0x10000 | 64;

/// An IEEE half float's value.
pub fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f32::from(h & 0x3ff);
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 if frac == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// Opens `<name>.mlmodelc` from the models' folder.
#[derive(Debug)]
pub struct CoreMl;

impl Backend for CoreMl {
    fn kind(&self) -> Kind {
        Kind::CoreMl
    }

    #[cfg(target_vendor = "apple")]
    fn open(&self, spec: &Spec, dir: &Path) -> Result<Box<dyn Session>, String> {
        Ok(Box::new(apple::Model::open(&dir.join(Kind::CoreMl.file(&spec.name)), Units::All)?))
    }

    #[cfg(not(target_vendor = "apple"))]
    fn open(&self, spec: &Spec, _: &Path) -> Result<Box<dyn Session>, String> {
        Err(format!("{}: Core ML is only on Apple devices", spec.name))
    }
}

#[cfg(target_vendor = "apple")]
pub use apple::Model;

#[cfg(target_vendor = "apple")]
mod apple {
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::path::Path;
    use std::sync::Mutex;

    use super::Units;

    type Id = *mut c_void;
    type Sel = *const c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_retain(o: Id) -> Id;
        fn objc_release(o: Id);
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "CoreML", kind = "framework")]
    unsafe extern "C" {}

    fn class(name: &str) -> Id {
        let name = CString::new(name).unwrap_or_default();
        // SAFETY: a NUL-terminated name; nil comes back for a class the system lacks.
        unsafe { objc_getClass(name.as_ptr()) }
    }

    fn sel(name: &str) -> Sel {
        let name = CString::new(name).unwrap_or_default();
        // SAFETY: a NUL-terminated selector name.
        unsafe { sel_registerName(name.as_ptr()) }
    }

    /// `objc_msgSend` as a function of the message's own arguments and result.
    macro_rules! send {
        ($obj:expr, $sel:expr $(, $arg:expr => $ty:ty)* ; $ret:ty) => {{
            let f: unsafe extern "C" fn(Id, Sel $(, $ty)*) -> $ret =
                std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            f($obj, sel($sel) $(, $arg)*)
        }};
    }

    /// An `NSString`'s text.
    unsafe fn text(s: Id) -> String {
        if s.is_null() {
            return String::new();
        }
        // SAFETY: `s` is an NSString; UTF8String lives as long as the autorelease pool around it.
        unsafe {
            let p: *const c_char = send!(s, "UTF8String"; *const c_char);
            if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        }
    }

    unsafe fn string(s: &str) -> Id {
        let s = CString::new(s).unwrap_or_default();
        // SAFETY: a NUL-terminated string copied by NSString.
        unsafe { send!(class("NSString"), "stringWithUTF8String:", s.as_ptr() => *const c_char; Id) }
    }

    /// An `NSError`'s description, or `what` where there is none.
    unsafe fn why(err: Id, what: &str) -> String {
        if err.is_null() {
            return what.to_owned();
        }
        // SAFETY: `err` is an NSError.
        unsafe { format!("{what}: {}", text(send!(err, "localizedDescription"; Id))) }
    }

    unsafe fn numbers(values: &[usize]) -> Id {
        // SAFETY: NSNumbers into an NSArray that copies its object pointers.
        unsafe {
            let n: Vec<Id> =
                values.iter().map(|&v| send!(class("NSNumber"), "numberWithUnsignedLong:", v => usize; Id)).collect();
            send!(class("NSArray"), "arrayWithObjects:count:", n.as_ptr() => *const Id, n.len() => usize; Id)
        }
    }

    unsafe fn read_numbers(array: Id) -> Vec<usize> {
        // SAFETY: `array` is an NSArray of NSNumbers.
        unsafe {
            let n: usize = send!(array, "count"; usize);
            (0..n).map(|k| send!(send!(array, "objectAtIndex:", k => usize; Id), "unsignedLongValue"; usize)).collect()
        }
    }

    /// An autorelease pool for the length of one call.
    struct Pool(*mut c_void);

    impl Pool {
        fn new() -> Self {
            // SAFETY: popped in Drop on the same thread.
            Pool(unsafe { objc_autoreleasePoolPush() })
        }
    }

    impl Drop for Pool {
        fn drop(&mut self) {
            // SAFETY: the pool pushed in new.
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }

    /// A compiled Core ML model, loaded.
    pub struct Model {
        model: Mutex<usize>,
        units: Units,
    }

    impl Model {
        /// The compiled model at `path` (a `.mlmodelc` folder), on `units`.
        pub fn open(path: &Path, units: Units) -> Result<Self, String> {
            if !path.is_dir() {
                return Err(format!("no {}", path.display()));
            }
            if class("MLModel").is_null() {
                return Err("this system has no Core ML".into());
            }
            let _pool = Pool::new();
            // SAFETY: Core ML's documented messages, each on an object of its class; the model is retained for
            // the session and released in Drop.
            unsafe {
                let url = send!(class("NSURL"), "fileURLWithPath:", string(&path.to_string_lossy()) => Id; Id);
                let config: Id = send!(class("MLModelConfiguration"), "new"; Id);
                let () = send!(config, "setComputeUnits:", units as isize => isize; ());
                let mut err: Id = std::ptr::null_mut();
                let model: Id = send!(class("MLModel"), "modelWithContentsOfURL:configuration:error:",
                    url => Id, config => Id, &mut err => *mut Id; Id);
                objc_release(config);
                if model.is_null() {
                    return Err(why(err, "Core ML would not load it"));
                }
                Ok(Model { model: Mutex::new(objc_retain(model) as usize), units })
            }
        }

        pub fn units(&self) -> Units {
            self.units
        }
    }

    impl Drop for Model {
        fn drop(&mut self) {
            let m = *self.model.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
            // SAFETY: the reference taken in open.
            unsafe { objc_release(m as Id) }
        }
    }

    impl std::fmt::Debug for Model {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Model({:?})", self.units)
        }
    }

    impl crate::Session for Model {
        fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
            let model = self.model.lock().map_err(|e| e.to_string())?;
            let model = *model as Id;
            let _pool = Pool::new();
            // Core ML reads the inputs in place, so they are copied where it may.
            let mut data: Vec<Vec<f32>> = inputs.iter().map(|(_, d)| d.to_vec()).collect();
            // SAFETY: Core ML's documented messages; the input buffers outlive the prediction, the objects made
            // with alloc are released and every other object belongs to the pool.
            unsafe {
                let mut names = Vec::new();
                let mut values = Vec::new();
                let mut owned = Vec::new();
                for (k, ((shape, _), data)) in inputs.iter().zip(&mut data).enumerate() {
                    let mut strides = vec![1; shape.len()];
                    for d in (0..shape.len().saturating_sub(1)).rev() {
                        strides[d] = strides[d + 1] * shape[d + 1];
                    }
                    let mut err: Id = std::ptr::null_mut();
                    let array: Id = send!(class("MLMultiArray"), "alloc"; Id);
                    let array: Id = send!(array, "initWithDataPointer:shape:dataType:strides:deallocator:error:",
                        data.as_mut_ptr().cast::<c_void>() => *mut c_void, numbers(shape) => Id,
                        super::FLOAT32 as isize => isize, numbers(&strides) => Id,
                        std::ptr::null_mut::<c_void>() => *mut c_void, &mut err => *mut Id; Id);
                    if array.is_null() {
                        owned.into_iter().for_each(|o| objc_release(o));
                        return Err(why(err, "an input would not fit"));
                    }
                    owned.push(array);
                    names.push(string(&format!("in{k}")));
                    values.push(send!(class("MLFeatureValue"), "featureValueWithMultiArray:", array => Id; Id));
                }
                let dict: Id = send!(class("NSDictionary"), "dictionaryWithObjects:forKeys:count:",
                    values.as_ptr() => *const Id, names.as_ptr() => *const Id, names.len() => usize; Id);
                let mut err: Id = std::ptr::null_mut();
                let given: Id = send!(class("MLDictionaryFeatureProvider"), "alloc"; Id);
                let given: Id = send!(given, "initWithDictionary:error:", dict => Id, &mut err => *mut Id; Id);
                if given.is_null() {
                    owned.into_iter().for_each(|o| objc_release(o));
                    return Err(why(err, "the inputs were refused"));
                }
                owned.push(given);
                let mut err: Id = std::ptr::null_mut();
                let got: Id = send!(model, "predictionFromFeatures:error:", given => Id, &mut err => *mut Id; Id);
                let result = if got.is_null() { Err(why(err, "the prediction failed")) } else { outputs(got) };
                owned.into_iter().for_each(|o| objc_release(o));
                result
            }
        }

        fn kind(&self) -> crate::Kind {
            crate::Kind::CoreMl
        }
    }

    /// `out0`, `out1`.. of a prediction, as floats in row-major order.
    unsafe fn outputs(got: Id) -> Result<Vec<Vec<f32>>, String> {
        let mut all = Vec::new();
        // SAFETY: `got` is an MLFeatureProvider; each array's data is read inside its strides.
        unsafe {
            loop {
                let value: Id = send!(got, "featureValueForName:", string(&format!("out{}", all.len())) => Id; Id);
                if value.is_null() {
                    break;
                }
                let array: Id = send!(value, "multiArrayValue"; Id);
                if array.is_null() {
                    return Err(format!("out{} is not an array", all.len()));
                }
                let shape = read_numbers(send!(array, "shape"; Id));
                let strides = read_numbers(send!(array, "strides"; Id));
                let data_type = send!(array, "dataType"; isize) as i64;
                let bytes: *const u8 = send!(array, "dataPointer"; *const u8);
                if super::element(data_type, bytes, 0).is_none() {
                    return Err(format!("out{} holds type {data_type:#x}", all.len()));
                }
                all.push(super::gather(&shape, &strides, |at| super::element(data_type, bytes, at).unwrap_or(0.0)));
            }
        }
        if all.is_empty() { Err("the model gives no out0".into()) } else { Ok(all) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_rows_are_read_without_their_padding() {
        // A [2, 3] array whose rows are 4 apart, as the Neural Engine pads them.
        let stored = [1.0, 2.0, 3.0, -9.0, 4.0, 5.0, 6.0, -9.0];
        assert_eq!(gather(&[2, 3], &[4, 1], |at| stored[at]), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(gather(&[1, 2, 2], &[0, 1, 2], |at| [1.0, 2.0, 3.0, 4.0][at]), [1.0, 3.0, 2.0, 4.0]);
    }

    #[test]
    fn half_floats_read_as_they_were_written() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert_eq!(half_to_f32(0x3555), 0.333_251_95);
        assert_eq!(half_to_f32(0x0001), 2f32.powi(-24));
        assert!(half_to_f32(0x7c00).is_infinite());
        let halves = [0x3c00u16, 0x4000];
        // SAFETY: both indices are inside `halves`.
        unsafe {
            assert_eq!(element(FLOAT16, halves.as_ptr().cast(), 1), Some(2.0));
            assert_eq!(element(0x20000 | 32, halves.as_ptr().cast(), 0), None);
        }
    }

    /// Runs `$DJS_COREML_DIR/<$DJS_COREML_MODEL>.mlmodelc` on each set of compute units and compares it with ONNX
    /// Runtime's output for the same input (`<model>.ref.f32`, made off the Mac): for macOS runners and Macs.
    #[cfg(target_vendor = "apple")]
    #[test]
    #[ignore = "needs a compiled Core ML model in DJS_COREML_DIR"]
    fn each_compute_unit_gives_what_onnx_does() {
        let dir = std::path::PathBuf::from(std::env::var("DJS_COREML_DIR").unwrap());
        let name = std::env::var("DJS_COREML_MODEL").unwrap_or("ctc".into());
        let len: usize = std::env::var("DJS_COREML_LEN").map_or(160_000, |l| l.parse().unwrap());
        let input: Vec<f32> =
            (0..len).map(|i| ((i as f32) * 0.013).sin() * 0.3 + ((i * 7919 % 1000) as f32 - 500.0) * 1e-4).collect();
        let want: Option<Vec<f32>> = std::fs::read(dir.join(format!("{name}.ref.f32")))
            .ok()
            .map(|b| b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect());
        let shape = [1, len];
        if let Some((got, ms)) = crate::rten_baseline(&dir, &name, &shape, &input) {
            let cos = want.as_ref().map(|w| cosine(&got, w));
            println!("rten (the CPU backend) {ms:.1} ms cos vs ONNX {cos:?}");
        }
        for units in [Units::Cpu, Units::CpuAndGpu, Units::CpuAndNeuralEngine, Units::All] {
            let began = std::time::Instant::now();
            let model = match Model::open(&dir.join(Kind::CoreMl.file(&name)), units) {
                Ok(m) => m,
                Err(e) => {
                    println!("{units:?} refused: {e}");
                    continue;
                }
            };
            let first = model.run(&[(&shape, &input)]).unwrap().concat();
            let load = began.elapsed().as_secs_f64();
            let began = std::time::Instant::now();
            for _ in 0..5 {
                model.run(&[(&shape, &input)]).unwrap();
            }
            let ms = began.elapsed().as_secs_f64() * 1000.0 / 5.0;
            let cos = want.as_ref().map(|w| cosine(&first, w));
            println!("{units:?} {ms:.1} ms (load+first {load:.1} s) cos vs ONNX {cos:?} values {}", first.len());
            if let Some(cos) = cos {
                assert!(cos > 0.999, "{units:?} cos {cos}");
            }
        }
    }

    #[cfg(target_vendor = "apple")]
    fn cosine(a: &[f32], b: &[f32]) -> f64 {
        let dot: f64 = a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum();
        let norm = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
        dot / (norm(a) * norm(b))
    }
}
