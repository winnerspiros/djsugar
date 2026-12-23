//! LiteRT's GPU delegate, in half floats, on a model's `.tflite`, its C API loaded at run time from the model's folder
//! (LiteRT 1.4's `libtensorflowlite_jni.so` and `libtensorflowlite_gpu_jni.so`). A model the delegate will not take
//! is refused, for the next backend; compiled GPU programs are kept in [`set_cache`]'s folder (first loads take 2-15 s).
#![allow(unsafe_code, reason = "LiteRT is reached through its C API, loaded with dlopen")]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::{Backend, Kind, Session, Spec};

/// The interpreter's library and the delegate's, looked for in the model's folder, then where the app's own are.
pub const LIBS: [&str; 2] = ["libtensorflowlite_jni.so", "libtensorflowlite_gpu_jni.so"];

static CACHE: OnceLock<PathBuf> = OnceLock::new();

/// Where the delegate keeps its compiled programs, from the next model opened on.
pub fn set_cache(dir: PathBuf) {
    let _ = CACHE.set(dir);
}

/// The folder [`set_cache`] gave, where models compiled on this phone are kept.
pub(crate) fn cache() -> Option<&'static Path> {
    CACHE.get().map(PathBuf::as_path)
}

/// `TfLiteGpuDelegateOptionsV2`'s leading fields, as every LiteRT since TensorFlow 2.4 has them; LiteRT fills the
/// rest with its defaults, the room after them larger than any version's.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct GpuOptions {
    is_precision_loss_allowed: i32,
    inference_preference: i32,
    inference_priority1: i32,
    inference_priority2: i32,
    inference_priority3: i32,
    experimental_flags: i64,
    max_delegated_partitions: i32,
    serialization_dir: *const c_char,
    model_token: *const c_char,
    rest: [u64; 32],
}

/// `TFLITE_GPU_INFERENCE_PREFERENCE_SUSTAINED_SPEED`: one model run over and over, as a track's pieces are.
const SUSTAINED_SPEED: i32 = 1;
/// `TFLITE_GPU_INFERENCE_PRIORITY_MIN_LATENCY`, and `..._AUTO` for the lower priorities.
const MIN_LATENCY: i32 = 2;
const AUTO: i32 = 0;
/// `TFLITE_GPU_EXPERIMENTAL_FLAGS_ENABLE_SERIALIZATION`: keep the compiled programs under the token.
const SERIALIZE: i64 = 1 << 3;
/// `TFLITE_GPU_EXPERIMENTAL_FLAGS_CL_ONLY`: OpenCL or nothing. LiteRT's OpenGL fallback takes only batch 1, so refuses
/// Beat This!, HTDemucs and the CTC aligner, after compiling on the GPU the screen is drawn with (0.8 s frame on a
/// Dimensity 6100+).
const CL_ONLY: i64 = 1 << 1;
/// `kTfLiteFloat32`.
const FLOAT32: c_int = 1;

/// The delegate's options over LiteRT's `defaults`: half floats for speed, and the programs kept in `cache` under
/// `token` where there is a cache.
fn options(mut o: GpuOptions, cache: Option<&CStr>, token: &CStr) -> GpuOptions {
    o.is_precision_loss_allowed = 1;
    o.inference_preference = SUSTAINED_SPEED;
    (o.inference_priority1, o.inference_priority2, o.inference_priority3) = (MIN_LATENCY, AUTO, AUTO);
    o.max_delegated_partitions = 1;
    o.experimental_flags |= CL_ONLY;
    if let Some(dir) = cache {
        o.experimental_flags |= SERIALIZE;
        o.serialization_dir = dir.as_ptr();
        o.model_token = token.as_ptr();
    }
    o
}

/// The name the compiled programs of `name`, `size` bytes, are kept under: another export of the model never takes
/// programs compiled for an earlier one.
fn token(name: &str, size: u64) -> String {
    format!("{name}-{size}").chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// A GPU's refusal of one export of a model, kept beside its compiled programs so that later starts do not spend
/// 0.1-0.8 s finding it out again. It holds while the app, the system (its kernel, so its GPU driver) and LiteRT's GPU
/// library are the ones that refused; the cache folder is the device's own, never restored onto another.
struct Refusal {
    path: PathBuf,
    by: String,
}

impl Refusal {
    /// The mark of `kind` (`refused`, `proven`) for `token`: it holds for that app, system and LiteRT alone.
    fn of(cache: &Path, token: &str, dir: &Path, kind: &str) -> Refusal {
        let system = std::fs::read_to_string("/proc/version").unwrap_or_default();
        let lib = std::fs::metadata(dir.join(LIBS[1])).map_or(0, |m| m.len());
        let by = format!("{} {} {lib}", env!("CARGO_PKG_VERSION"), system.trim()).replace('\n', " ");
        Refusal { path: cache.join(format!("{token}.{kind}")), by }
    }

    /// Why the GPU refused the model the last time, if it did with this system and LiteRT.
    fn get(&self) -> Option<String> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        let (by, why) = text.split_once('\n')?;
        (by == self.by).then(|| why.to_owned())
    }

    fn set(&self, why: &str) {
        let _ = std::fs::write(&self.path, format!("{}\n{why}", self.by));
    }
}

/// The refusal of `file` in `dir` under `cache`, where both are there.
fn refusal_in(cache: &Path, dir: &Path, file: &str) -> Option<Refusal> {
    mark_in(cache, dir, file, "refused")
}

/// The mark of `kind` on `file` in `dir` under `cache`, where both are there.
fn mark_in(cache: &Path, dir: &Path, file: &str, kind: &str) -> Option<Refusal> {
    let size = std::fs::metadata(dir.join(file)).ok()?.len();
    std::fs::create_dir_all(cache).ok()?;
    Some(Refusal::of(cache, &token(file, size), dir, kind))
}

/// Keeps that `file` in `dir` gave the CPU's answers on this phone, so later starts need not check it again while the
/// app, system and LiteRT are the ones it was checked with.
pub fn prove(dir: &Path, file: &str) {
    if let Some(m) = CACHE.get().and_then(|c| mark_in(c, dir, file, "proven")) {
        m.set("its answers are the CPU's");
    }
}

/// Whether `file` in `dir` was checked against the CPU on this phone, with this app, system and LiteRT.
pub fn proven(dir: &Path, file: &str) -> bool {
    CACHE.get().and_then(|c| mark_in(c, dir, file, "proven")).is_some_and(|m| m.get().is_some())
}

/// Gives the model `file` in `dir` up on this phone as a refusal is, the GPU's or the NPU's part alike: a route whose
/// answers were wrong (not numbers, or far from the CPU's) is not loaded again until the app, system or LiteRT change.
pub fn give_up(dir: &Path, file: &str, why: &str) {
    if let Some(r) = CACHE.get().and_then(|c| refusal_in(c, dir, file)) {
        r.set(why);
    }
}

/// Why the model `file` in `dir` was refused or given up on this phone, if it was with this app, system and LiteRT.
pub fn given_up(dir: &Path, file: &str) -> Option<String> {
    CACHE.get().and_then(|c| refusal_in(c, dir, file)).and_then(|r| r.get())
}

/// Whether `file`'s GPU programs are compiled and kept under `cache`, so that loading it reads them back in a moment
/// instead of compiling them for seconds (minutes for HTDemucs) on the GPU the screen is drawn with.
fn compiled_in(cache: &Path, dir: &Path, file: &str) -> bool {
    let Ok(size) = std::fs::metadata(dir.join(file)).map(|m| m.len()) else { return false };
    let kept = format!("{}_", token(file, size));
    std::fs::read_dir(cache).into_iter().flatten().flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name.starts_with(&kept) && name.ends_with(".bin") && e.metadata().is_ok_and(|m| m.len() > 0)
    })
}

/// Whether the model `file` in `dir` loads onto the GPU without compiling: its programs are kept from an earlier load.
pub fn compiled(dir: &Path, file: &str) -> bool {
    CACHE.get().is_some_and(|c| compiled_in(c, dir, file))
}

/// Err unless a tensor of `dims` takes an input of `shape`.
fn same_shape(shape: &[usize], dims: &[c_int]) -> Result<(), String> {
    let fits = shape.len() == dims.len() && shape.iter().zip(dims).all(|(&s, &d)| usize::try_from(d) == Ok(s));
    if fits { Ok(()) } else { Err(format!("an input of shape {shape:?} given to one of {dims:?}")) }
}

pub(crate) type Ptr = *mut c_void;

/// The functions of LiteRT's C API used here, from its two libraries, loaded once a process and kept.
struct Api {
    model_create_from_file: unsafe extern "C" fn(*const c_char) -> Ptr,
    model_delete: unsafe extern "C" fn(Ptr),
    options_create: unsafe extern "C" fn() -> Ptr,
    options_add_delegate: unsafe extern "C" fn(Ptr, Ptr),
    options_delete: unsafe extern "C" fn(Ptr),
    interpreter_create: unsafe extern "C" fn(Ptr, Ptr) -> Ptr,
    interpreter_delete: unsafe extern "C" fn(Ptr),
    allocate_tensors: unsafe extern "C" fn(Ptr) -> c_int,
    invoke: unsafe extern "C" fn(Ptr) -> c_int,
    input_count: unsafe extern "C" fn(Ptr) -> i32,
    input_tensor: unsafe extern "C" fn(Ptr, i32) -> Ptr,
    output_count: unsafe extern "C" fn(Ptr) -> i32,
    output_tensor: unsafe extern "C" fn(Ptr, i32) -> Ptr,
    tensor_type: unsafe extern "C" fn(Ptr) -> c_int,
    tensor_num_dims: unsafe extern "C" fn(Ptr) -> i32,
    tensor_dim: unsafe extern "C" fn(Ptr, i32) -> i32,
    tensor_byte_size: unsafe extern "C" fn(Ptr) -> usize,
    copy_from_buffer: unsafe extern "C" fn(Ptr, *const c_void, usize) -> c_int,
    copy_to_buffer: unsafe extern "C" fn(Ptr, *mut c_void, usize) -> c_int,
    gpu_options_default: unsafe extern "C" fn() -> GpuOptions,
    gpu_create: unsafe extern "C" fn(*const GpuOptions) -> Ptr,
    gpu_delete: unsafe extern "C" fn(Ptr),
}

/// `name` in `dir` where it is there, else as the system finds it (the app's own libraries); Err with why not.
pub(crate) fn load(dir: &Path, name: &str) -> Result<Ptr, String> {
    let there = dir.join(name);
    let path = if there.is_file() { there.to_string_lossy().into_owned() } else { name.to_owned() };
    let c = CString::new(path).map_err(|e| e.to_string())?;
    // SAFETY: a NUL-terminated path; the library is kept loaded for the process, as its functions are.
    let lib = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if !lib.is_null() {
        return Ok(lib);
    }
    // SAFETY: dlerror's message, if any, is a C string valid until the next dl call on this thread.
    let why = unsafe { libc::dlerror() };
    let why = if why.is_null() { "not found".into() } else { unsafe { CStr::from_ptr(why) }.to_string_lossy() };
    Err(format!("{name}: {why}"))
}

/// `name` from `lib`, as a function of type `F`.
/// # Safety
/// `F` must be the function's C signature.
pub(crate) unsafe fn symbol<F: Copy>(lib: Ptr, name: &str) -> Result<F, String> {
    let c = CString::new(name).map_err(|e| e.to_string())?;
    // SAFETY: a library handle from dlopen and a NUL-terminated name.
    let f = unsafe { libc::dlsym(lib, c.as_ptr()) };
    if f.is_null() {
        return Err(format!("no {name} in LiteRT"));
    }
    // SAFETY: the caller gives the function's signature; a function pointer is the size of a pointer.
    Ok(unsafe { std::mem::transmute_copy::<Ptr, F>(&f) })
}

impl Api {
    fn load(dir: &Path) -> Result<Api, String> {
        let [lite, gpu] = LIBS.map(|n| load(dir, n));
        let (lite, gpu) = (lite?, gpu?);
        // SAFETY: each signature as in LiteRT's c_api.h, c_api_experimental.h and delegates/gpu/delegate.h.
        unsafe {
            Ok(Api {
                model_create_from_file: symbol(lite, "TfLiteModelCreateFromFile")?,
                model_delete: symbol(lite, "TfLiteModelDelete")?,
                options_create: symbol(lite, "TfLiteInterpreterOptionsCreate")?,
                options_add_delegate: symbol(lite, "TfLiteInterpreterOptionsAddDelegate")?,
                options_delete: symbol(lite, "TfLiteInterpreterOptionsDelete")?,
                interpreter_create: symbol(lite, "TfLiteInterpreterCreate")?,
                interpreter_delete: symbol(lite, "TfLiteInterpreterDelete")?,
                allocate_tensors: symbol(lite, "TfLiteInterpreterAllocateTensors")?,
                invoke: symbol(lite, "TfLiteInterpreterInvoke")?,
                input_count: symbol(lite, "TfLiteInterpreterGetInputTensorCount")?,
                input_tensor: symbol(lite, "TfLiteInterpreterGetInputTensor")?,
                output_count: symbol(lite, "TfLiteInterpreterGetOutputTensorCount")?,
                output_tensor: symbol(lite, "TfLiteInterpreterGetOutputTensor")?,
                tensor_type: symbol(lite, "TfLiteTensorType")?,
                tensor_num_dims: symbol(lite, "TfLiteTensorNumDims")?,
                tensor_dim: symbol(lite, "TfLiteTensorDim")?,
                tensor_byte_size: symbol(lite, "TfLiteTensorByteSize")?,
                copy_from_buffer: symbol(lite, "TfLiteTensorCopyFromBuffer")?,
                copy_to_buffer: symbol(lite, "TfLiteTensorCopyToBuffer")?,
                gpu_options_default: symbol(gpu, "TfLiteGpuDelegateOptionsV2Default")?,
                gpu_create: symbol(gpu, "TfLiteGpuDelegateV2Create")?,
                gpu_delete: symbol(gpu, "TfLiteGpuDelegateV2Delete")?,
            })
        }
    }

    /// LiteRT from `dir`, loaded the first time a model is opened (where it loads) and kept for the process.
    fn get(dir: &Path) -> Result<&'static Api, String> {
        static API: Mutex<Option<&'static Api>> = Mutex::new(None);
        let mut api = API.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = *api {
            return Ok(a);
        }
        let a: &'static Api = Box::leak(Box::new(Api::load(dir)?));
        *api = Some(a);
        Ok(a)
    }

    /// The dims of `tensor`.
    fn dims(&self, tensor: Ptr) -> Vec<c_int> {
        // SAFETY: a tensor of a live interpreter.
        unsafe { (0..(self.tensor_num_dims)(tensor)).map(|i| (self.tensor_dim)(tensor, i)).collect() }
    }
}

/// What one model holds in LiteRT, freed in the order LiteRT wants: the interpreter before its delegate.
struct Held {
    api: &'static Api,
    model: Ptr,
    options: Ptr,
    delegate: Ptr,
    interpreter: Ptr,
}

impl Drop for Held {
    fn drop(&mut self) {
        let a = self.api;
        // SAFETY: each made by this API for this model alone, freed once; null ones are skipped.
        unsafe {
            if !self.interpreter.is_null() {
                (a.interpreter_delete)(self.interpreter);
            }
            if !self.delegate.is_null() {
                (a.gpu_delete)(self.delegate);
            }
            if !self.options.is_null() {
                (a.options_delete)(self.options);
            }
            if !self.model.is_null() {
                (a.model_delete)(self.model);
            }
        }
    }
}

/// A model on the GPU. LiteRT's interpreter runs one call at a time, so calls take turns.
pub struct Gpu {
    held: Mutex<Held>,
    name: String,
}

// SAFETY: the interpreter is only reached through the mutex, so from one thread at a time, which LiteRT allows.
unsafe impl Send for Gpu {}
// SAFETY: as for Send.
unsafe impl Sync for Gpu {}

impl std::fmt::Debug for Gpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Gpu({})", self.name)
    }
}

impl Gpu {
    /// `file` from `dir` on the GPU, with LiteRT's libraries from `dir` or the app; Err where any part is missing or
    /// the delegate will not take the model.
    pub fn open(dir: &Path, file: &str) -> Result<Gpu, String> {
        let path = dir.join(file);
        let size = std::fs::metadata(&path).map_err(|e| format!("{file}: {e}"))?.len();
        let name = token(file, size);
        let dir_cache = CACHE.get().filter(|d| std::fs::create_dir_all(d).is_ok());
        let refusal = dir_cache.and_then(|d| refusal_in(d, dir, file));
        if let Some(why) = refusal.as_ref().and_then(Refusal::get) {
            return Err(format!("{why} (remembered from an earlier start)"));
        }
        let opened = Gpu::open_on(&path, file, &name, dir_cache.map(PathBuf::as_path), dir);
        // Only the GPU's own refusal is kept: a library missing is told at once, and may come with the next download.
        if let (Err(why), Some(r)) = (&opened, &refusal)
            && Api::get(dir).is_ok()
        {
            r.set(why);
        }
        opened
    }

    /// `path` on the GPU, its programs kept under `name` in `cache`.
    fn open_on(path: &Path, file: &str, name: &str, cache: Option<&Path>, dir: &Path) -> Result<Gpu, String> {
        let api = Api::get(dir)?;
        let c_path = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let token = CString::new(name).map_err(|e| e.to_string())?;
        let cache = cache.and_then(|d| CString::new(d.to_string_lossy().as_bytes()).ok());
        let mut held = Held {
            api,
            model: std::ptr::null_mut(),
            options: std::ptr::null_mut(),
            delegate: std::ptr::null_mut(),
            interpreter: std::ptr::null_mut(),
        };
        // SAFETY: LiteRT's C API, each pointer checked before use and freed by `held`; the strings outlive the
        // delegate's creation, which copies them.
        unsafe {
            held.model = (api.model_create_from_file)(c_path.as_ptr());
            if held.model.is_null() {
                return Err(format!("{file}: LiteRT could not read it"));
            }
            let o = options((api.gpu_options_default)(), cache.as_deref(), &token);
            held.delegate = (api.gpu_create)(&o);
            if held.delegate.is_null() {
                return Err("no GPU delegate on this phone".into());
            }
            held.options = (api.options_create)();
            (api.options_add_delegate)(held.options, held.delegate);
            held.interpreter = (api.interpreter_create)(held.model, held.options);
            if held.interpreter.is_null() {
                return Err(format!("{file}: the GPU would not take it"));
            }
            if (api.allocate_tensors)(held.interpreter) != 0 {
                return Err(format!("{file}: no room for its tensors"));
            }
        }
        Ok(Gpu { held: Mutex::new(held), name: file.to_owned() })
    }

    /// Every output for these inputs, in the model's order.
    pub fn run_all(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let (a, it) = (held.api, held.interpreter);
        // SAFETY: the interpreter is live and ours while the lock is held; each copy is the tensor's own size.
        unsafe {
            let count = usize::try_from((a.input_count)(it)).unwrap_or(0);
            if count != inputs.len() {
                return Err(format!("{} inputs given to a model of {count}", inputs.len()));
            }
            for (i, &(shape, data)) in (0..).zip(inputs) {
                let t = (a.input_tensor)(it, i);
                if (a.tensor_type)(t) != FLOAT32 {
                    return Err(format!("input {i} is not in floats"));
                }
                same_shape(shape, &a.dims(t))?;
                let bytes = std::mem::size_of_val(data);
                if bytes != (a.tensor_byte_size)(t) || (a.copy_from_buffer)(t, data.as_ptr().cast(), bytes) != 0 {
                    return Err(format!("input {i}: {} values for its {} bytes", data.len(), (a.tensor_byte_size)(t)));
                }
            }
            if (a.invoke)(it) != 0 {
                return Err("the GPU failed the run".into());
            }
            (0..(a.output_count)(it))
                .map(|i| {
                    let t = (a.output_tensor)(it, i);
                    if (a.tensor_type)(t) != FLOAT32 {
                        return Err(format!("output {i} is not in floats"));
                    }
                    let bytes = (a.tensor_byte_size)(t);
                    let mut out = vec![0f32; bytes / 4];
                    if (a.copy_to_buffer)(t, out.as_mut_ptr().cast(), bytes) != 0 {
                        return Err(format!("output {i} could not be read"));
                    }
                    Ok(out)
                })
                .collect()
        }
    }
}

impl Session for Gpu {
    fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        self.run_all(inputs)
    }

    fn kind(&self) -> Kind {
        Kind::LiteRtGpu
    }
}

/// Opens `<name>.tflite` from the model's folder.
#[derive(Debug)]
pub struct LiteRtGpu;

impl Backend for LiteRtGpu {
    fn kind(&self) -> Kind {
        Kind::LiteRtGpu
    }

    fn open(&self, spec: &Spec, dir: &Path) -> Result<Box<dyn Session>, String> {
        Ok(Box::new(Gpu::open(dir, &Kind::LiteRtGpu.file(&spec.name))?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> GpuOptions {
        GpuOptions {
            is_precision_loss_allowed: 0,
            inference_preference: 0,
            inference_priority1: 1,
            inference_priority2: 3,
            inference_priority3: 2,
            experimental_flags: 1,
            max_delegated_partitions: 1,
            serialization_dir: std::ptr::null(),
            model_token: std::ptr::null(),
            rest: [7; 32],
        }
    }

    #[test]
    fn the_options_leave_litert_room_and_keep_its_fields_where_its_header_has_them() {
        assert_eq!(std::mem::offset_of!(GpuOptions, experimental_flags), 24);
        assert_eq!(std::mem::offset_of!(GpuOptions, serialization_dir), 40);
        assert_eq!(std::mem::offset_of!(GpuOptions, model_token), 48);
        assert!(std::mem::size_of::<GpuOptions>() >= 256);
    }

    #[test]
    fn the_gpu_runs_in_half_floats_and_keeps_its_programs_where_there_is_a_cache() {
        let (dir, token) = (c"/cache/gpu", c"htdemucs.tflite-9");
        let o = options(defaults(), Some(dir), token);
        assert_eq!(o.is_precision_loss_allowed, 1);
        assert_eq!((o.inference_priority1, o.inference_preference), (MIN_LATENCY, SUSTAINED_SPEED));
        assert_eq!(o.experimental_flags, 1 | CL_ONLY | SERIALIZE);
        assert_eq!(unsafe { CStr::from_ptr(o.serialization_dir) }, dir);
        assert_eq!(unsafe { CStr::from_ptr(o.model_token) }, token);
        assert_eq!(o.rest, [7; 32]);
        let o = options(defaults(), None, token);
        assert_eq!((o.experimental_flags, o.serialization_dir), (1 | CL_ONLY, std::ptr::null()));
    }

    #[test]
    fn the_gpu_never_falls_back_to_opengl_which_refuses_the_models_batches() {
        let o = options(defaults(), None, c"beatthis_tflite-14493600");
        assert_eq!(o.experimental_flags & CL_ONLY, CL_ONLY);
        assert_eq!(o.experimental_flags & (1 << 2), 0, "not OpenGL only either");
    }

    #[test]
    fn another_export_of_a_model_gets_another_token() {
        assert_eq!(token("htdemucs.tflite", 176798896), "htdemucs_tflite-176798896");
        assert_ne!(token("htdemucs.tflite", 1), token("htdemucs.tflite", 2));
    }

    #[test]
    fn inputs_must_have_the_tensors_shape() {
        assert!(same_shape(&[1, 1500, 128], &[1, 1500, 128]).is_ok());
        assert!(same_shape(&[1, 1500, 128], &[1, 128, 1500]).is_err());
        assert!(same_shape(&[1, 1500], &[1, 1500, 1]).is_err());
    }

    #[test]
    fn a_folder_without_the_model_is_refused_by_name() {
        let spec = Spec { name: "nothing-here".into(), inputs: vec![vec![1]] };
        let e = LiteRtGpu.open(&spec, Path::new("/nonexistent")).unwrap_err();
        assert!(e.contains("nothing-here.tflite"), "{e}");
    }

    #[test]
    fn a_model_without_litert_says_which_library_is_missing() {
        let dir = std::env::temp_dir().join(format!("litert-nolib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.tflite"), b"x").unwrap();
        let spec = Spec { name: "m".into(), inputs: vec![vec![1]] };
        let e = LiteRtGpu.open(&spec, &dir).unwrap_err();
        assert!(e.contains(LIBS[0]), "{e}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_app_may_open_the_systems_opencl_which_android_hides_from_apps_not_naming_it() {
        // Unnamed, LiteRT's dlopen of libOpenCL.so fails and it reports the last OpenCL symbol it then looked for in
        // vain (clEnqueueReleaseEGLObjectsKHR), as on a Galaxy S23 Ultra.
        let manifest = include_str!("../../../platform/android/AndroidManifest.xml");
        for lib in ["libOpenCL.so", "libOpenCL-pixel.so", "libOpenCL-car.so"] {
            let named = format!("<uses-native-library android:name=\"{lib}\" android:required=\"false\" />");
            assert!(manifest.contains(&named), "{lib} is not named");
        }
    }

    #[test]
    fn a_refusal_is_remembered_for_that_export_until_litert_changes() {
        let dir = std::env::temp_dir().join(format!("djsugar-refusal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let r = Refusal::of(&dir, "beatthis-9", &dir, "refused");
        assert_eq!(r.get(), None);
        r.set("beatthis.tflite: the GPU would not take it");
        assert_eq!(
            Refusal::of(&dir, "beatthis-9", &dir, "refused").get().as_deref(),
            Some("beatthis.tflite: the GPU would not take it")
        );
        assert_eq!(Refusal::of(&dir, "beatthis-10", &dir, "refused").get(), None, "another export is tried");
        std::fs::write(dir.join(LIBS[1]), b"newer").unwrap();
        assert_eq!(Refusal::of(&dir, "beatthis-9", &dir, "refused").get(), None, "another LiteRT is tried");
        let proof = Refusal::of(&dir, "beatthis-9", &dir, "proven");
        assert_eq!(proof.get(), None, "a refusal proves nothing");
        proof.set("its answers are the CPU's");
        assert!(Refusal::of(&dir, "beatthis-9", &dir, "proven").get().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_remembered_refusal_answers_without_loading_litert_and_a_missing_litert_is_not_remembered() {
        let dir = std::env::temp_dir().join(format!("djsugar-refused-{}", std::process::id()));
        let cache = dir.join("cache");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.tflite"), b"model").unwrap();
        let name = token("m.tflite", 5);
        // No LiteRT here: told, not remembered.
        assert!(Gpu::open(&dir, "m.tflite").is_err());
        let _ = CACHE.set(cache.clone());
        assert!(Gpu::open(&dir, "m.tflite").is_err());
        assert!(cache.is_dir(), "the programs' folder is made before LiteRT is asked");
        assert!(!cache.join(format!("{name}.refused")).exists());
        Refusal::of(&cache, &name, &dir, "refused").set("m.tflite: the GPU would not take it");
        let e = Gpu::open(&dir, "m.tflite").unwrap_err();
        assert_eq!(e, "m.tflite: the GPU would not take it (remembered from an earlier start)");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_model_given_up_for_wrong_answers_is_refused_and_its_kept_programs_are_found() {
        let dir = std::env::temp_dir().join(format!("djsugar-given-up-{}", std::process::id()));
        let cache = dir.join("cache");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.tflite"), b"model").unwrap();
        assert!(!compiled_in(&cache, &dir, "b.tflite"), "no programs before the first load");
        refusal_in(&cache, &dir, "b.tflite").unwrap().set("the GPU gave logits that are not numbers");
        let again = refusal_in(&cache, &dir, "b.tflite").unwrap().get();
        assert_eq!(again.as_deref(), Some("the GPU gave logits that are not numbers"));
        std::fs::write(cache.join(format!("{}_123.bin", token("b.tflite", 5))), b"").unwrap();
        assert!(!compiled_in(&cache, &dir, "b.tflite"), "an empty file is a compile cut short");
        std::fs::write(cache.join(format!("{}_123.bin", token("b.tflite", 5))), b"programs").unwrap();
        assert!(compiled_in(&cache, &dir, "b.tflite"));
        std::fs::write(dir.join("b.tflite"), b"another export").unwrap();
        assert!(!compiled_in(&cache, &dir, "b.tflite"), "another export compiles again");
        assert_eq!(refusal_in(&cache, &dir, "b.tflite").unwrap().get(), None, "and is tried again");
        assert!(refusal_in(&cache, &dir, "missing.tflite").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
