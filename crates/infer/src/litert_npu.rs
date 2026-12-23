//! LiteRT 2's NPU accelerator (Google Tensor's TPU) through its C API, `libLiteRt.so` loaded at run time from the
//! model's folder beside the vendor's compiler plugin and dispatch library: the phone compiles the model's `.tflite`
//! for its NPU once and keeps the result under [`crate::litert::set_cache`]'s folder for later loads.
#![allow(unsafe_code, reason = "LiteRT is reached through its C API, loaded with dlopen")]

use std::ffi::{CString, c_char, c_int, c_void};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use crate::litert::{Ptr, load, symbol};
use crate::{Backend, Kind, Session, Spec};

/// LiteRT's runtime, and the start of the name of the vendor's dispatch library it runs the NPU's part through.
pub const RUNTIME: &str = "libLiteRt.so";
const DISPATCH: &str = "libLiteRtDispatch_";

/// `kLiteRtEnvOptionTag*` of the folders the plugin, the dispatch library and the compiled models are in.
const PLUGIN_DIR: c_int = 0;
const DISPATCH_DIR: c_int = 1;
const COMPILED_DIR: c_int = 18;
/// `kLiteRtAnyTypeString`.
const STRING: c_int = 8;
/// `kLiteRtHwAcceleratorCpu | kLiteRtHwAcceleratorNpu`: the NPU, LiteRT's CPU kernels for what it leaves.
const NPU_AND_CPU: c_int = 1 | 4;
/// `kLiteRtElementTypeFloat32`.
const FLOAT32: i32 = 1;
/// `kLiteRtTensorBufferLockModeRead`, `..Write`.
const READ: c_int = 0;
const WRITE: c_int = 1;

/// `LiteRtEnvOption`: a tag and a `LiteRtAny`, here always a string.
#[repr(C)]
struct EnvOption {
    tag: c_int,
    value: Any,
}

/// `LiteRtAny`: its kind, then an 8-byte union.
#[repr(C)]
struct Any {
    kind: c_int,
    value: *const c_char,
}

/// `LiteRtRankedTensorType`: its element type, then its layout (rank in the low 7 bits, dims, strides).
#[repr(C)]
#[derive(Clone, Copy)]
struct TensorType {
    element_type: i32,
    rank: u32,
    dims: [i32; 8],
    strides: [u32; 8],
}

impl TensorType {
    fn shape(&self) -> Vec<usize> {
        let rank = (self.rank & 0x7f) as usize;
        self.dims[..rank.min(8)].iter().map(|&d| usize::try_from(d).unwrap_or(0)).collect()
    }
}

/// The functions of LiteRT's C API used here, loaded once a process and kept.
struct Api {
    create_environment: unsafe extern "C" fn(c_int, *const EnvOption, *mut Ptr) -> c_int,
    destroy_environment: unsafe extern "C" fn(Ptr),
    create_model: unsafe extern "C" fn(Ptr, *const c_char, *mut Ptr) -> c_int,
    destroy_model: unsafe extern "C" fn(Ptr),
    create_options: unsafe extern "C" fn(*mut Ptr) -> c_int,
    set_accelerators: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    destroy_options: unsafe extern "C" fn(Ptr),
    create_compiled: unsafe extern "C" fn(Ptr, Ptr, Ptr, *mut Ptr) -> c_int,
    destroy_compiled: unsafe extern "C" fn(Ptr),
    on_npu_alone: unsafe extern "C" fn(Ptr, *mut bool) -> c_int,
    signature: unsafe extern "C" fn(Ptr, usize, *mut Ptr) -> c_int,
    input_count: unsafe extern "C" fn(Ptr, *mut usize) -> c_int,
    output_count: unsafe extern "C" fn(Ptr, *mut usize) -> c_int,
    input_tensor: unsafe extern "C" fn(Ptr, usize, *mut Ptr) -> c_int,
    output_tensor: unsafe extern "C" fn(Ptr, usize, *mut Ptr) -> c_int,
    tensor_type: unsafe extern "C" fn(Ptr, *mut TensorType) -> c_int,
    input_needs: unsafe extern "C" fn(Ptr, usize, usize, *mut Ptr) -> c_int,
    output_needs: unsafe extern "C" fn(Ptr, usize, usize, *mut Ptr) -> c_int,
    create_buffer: unsafe extern "C" fn(Ptr, *const TensorType, Ptr, *mut Ptr) -> c_int,
    destroy_buffer: unsafe extern "C" fn(Ptr),
    lock: unsafe extern "C" fn(Ptr, *mut *mut c_void, c_int) -> c_int,
    unlock: unsafe extern "C" fn(Ptr) -> c_int,
    run: unsafe extern "C" fn(Ptr, usize, usize, *mut Ptr, usize, *mut Ptr) -> c_int,
}

impl Api {
    fn load(dir: &Path) -> Result<Api, String> {
        let lib = load(dir, RUNTIME)?;
        // SAFETY: each signature as in LiteRT 2.5's litert/c headers.
        unsafe {
            Ok(Api {
                create_environment: symbol(lib, "LiteRtCreateEnvironment")?,
                destroy_environment: symbol(lib, "LiteRtDestroyEnvironment")?,
                create_model: symbol(lib, "LiteRtCreateModelFromFile")?,
                destroy_model: symbol(lib, "LiteRtDestroyModel")?,
                create_options: symbol(lib, "LiteRtCreateOptions")?,
                set_accelerators: symbol(lib, "LiteRtSetOptionsHardwareAccelerators")?,
                destroy_options: symbol(lib, "LiteRtDestroyOptions")?,
                create_compiled: symbol(lib, "LiteRtCreateCompiledModel")?,
                destroy_compiled: symbol(lib, "LiteRtDestroyCompiledModel")?,
                on_npu_alone: symbol(lib, "LiteRtCompiledModelIsNonCpuFullyAccelerated")?,
                signature: symbol(lib, "LiteRtGetModelSignature")?,
                input_count: symbol(lib, "LiteRtGetNumSignatureInputs")?,
                output_count: symbol(lib, "LiteRtGetNumSignatureOutputs")?,
                input_tensor: symbol(lib, "LiteRtGetSignatureInputTensorByIndex")?,
                output_tensor: symbol(lib, "LiteRtGetSignatureOutputTensorByIndex")?,
                tensor_type: symbol(lib, "LiteRtGetRankedTensorType")?,
                input_needs: symbol(lib, "LiteRtGetCompiledModelInputBufferRequirements")?,
                output_needs: symbol(lib, "LiteRtGetCompiledModelOutputBufferRequirements")?,
                create_buffer: symbol(lib, "LiteRtCreateManagedTensorBufferFromRequirements")?,
                destroy_buffer: symbol(lib, "LiteRtDestroyTensorBuffer")?,
                lock: symbol(lib, "LiteRtLockTensorBuffer")?,
                unlock: symbol(lib, "LiteRtUnlockTensorBuffer")?,
                run: symbol(lib, "LiteRtRunCompiledModel")?,
            })
        }
    }

    /// LiteRT from `dir`, loaded the first time and kept for the process.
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
}

/// Err naming `what` unless LiteRT's `status` is ok.
fn ok(status: c_int, what: &str) -> Result<(), String> {
    if status == 0 { Ok(()) } else { Err(format!("{what} failed (LiteRT status {status})")) }
}

/// What one model holds in LiteRT, freed buffers first and the environment last.
struct Held {
    api: &'static Api,
    env: Ptr,
    model: Ptr,
    options: Ptr,
    compiled: Ptr,
    inputs: Vec<(Ptr, TensorType)>,
    /// Each output's buffer and its length in floats.
    outputs: Vec<(Ptr, usize)>,
}

impl Drop for Held {
    fn drop(&mut self) {
        let a = self.api;
        // SAFETY: each made by this API for this model alone, freed once; null ones are skipped.
        unsafe {
            self.inputs.iter().map(|i| i.0).chain(self.outputs.iter().map(|o| o.0)).for_each(|b| (a.destroy_buffer)(b));
            for (p, free) in [
                (self.compiled, a.destroy_compiled),
                (self.model, a.destroy_model),
                (self.options, a.destroy_options),
                (self.env, a.destroy_environment),
            ] {
                if !p.is_null() {
                    free(p);
                }
            }
        }
    }
}

/// A model on the NPU. Calls take turns, as the compiled model runs one at a time.
pub struct Npu {
    held: Mutex<Held>,
    name: String,
}

// SAFETY: the compiled model is only reached through the mutex, so from one thread at a time.
unsafe impl Send for Npu {}
// SAFETY: as for Send.
unsafe impl Sync for Npu {}

impl std::fmt::Debug for Npu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Npu({})", self.name)
    }
}

impl Npu {
    /// `file` from `dir` compiled for the NPU by the plugin beside it; Err where LiteRT or the vendor's libraries
    /// are not in `dir`, the NPU is not this phone's, or it would leave any of the model to the CPU.
    pub fn open(dir: &Path, file: &str) -> Result<Npu, String> {
        let path = dir.join(file);
        if !path.is_file() {
            return Err(format!("no {file}"));
        }
        let mut files = std::fs::read_dir(dir).into_iter().flatten().flatten();
        if !files.any(|e| e.file_name().to_string_lossy().starts_with(DISPATCH)) {
            return Err("no NPU dispatch library for this phone".into());
        }
        let api = Api::get(dir)?;
        let c = |p: &Path| CString::new(p.to_string_lossy().as_bytes()).map_err(|e| e.to_string());
        let compiled_dir = crate::litert::cache().map(|d| d.join("npu")).filter(|d| std::fs::create_dir_all(d).is_ok());
        let (libs, model_path) = (c(dir)?, c(&path)?);
        let compiled_dir = compiled_dir.as_deref().map(c).transpose()?;
        let mut env_options = vec![
            EnvOption { tag: PLUGIN_DIR, value: Any { kind: STRING, value: libs.as_ptr() } },
            EnvOption { tag: DISPATCH_DIR, value: Any { kind: STRING, value: libs.as_ptr() } },
        ];
        if let Some(d) = &compiled_dir {
            env_options.push(EnvOption { tag: COMPILED_DIR, value: Any { kind: STRING, value: d.as_ptr() } });
        }
        let mut h = Held {
            api,
            env: std::ptr::null_mut(),
            model: std::ptr::null_mut(),
            options: std::ptr::null_mut(),
            compiled: std::ptr::null_mut(),
            inputs: Vec::new(),
            outputs: Vec::new(),
        };
        let n = c_int::try_from(env_options.len()).map_err(|e| e.to_string())?;
        // SAFETY: LiteRT's C API, each handle checked before use and freed by `h`; the strings outlive the calls,
        // which copy them.
        unsafe {
            ok((api.create_environment)(n, env_options.as_ptr(), &mut h.env), "the environment")?;
            ok((api.create_model)(h.env, model_path.as_ptr(), &mut h.model), &format!("reading {file}"))?;
            ok((api.create_options)(&mut h.options), "the options")?;
            ok((api.set_accelerators)(h.options, NPU_AND_CPU), "choosing the NPU")?;
            ok((api.create_compiled)(h.env, h.model, h.options, &mut h.compiled), "compiling it for the NPU")?;
            let mut alone = false;
            ok((api.on_npu_alone)(h.compiled, &mut alone), "asking where it runs")?;
            if !alone {
                return Err(format!("{file}: the NPU took only part of it, the rest would run on the CPU"));
            }
            let mut sig = std::ptr::null_mut();
            ok((api.signature)(h.model, 0, &mut sig), "its signature")?;
            let (mut ins, mut outs) = (0, 0);
            ok((api.input_count)(sig, &mut ins), "its inputs")?;
            ok((api.output_count)(sig, &mut outs), "its outputs")?;
            for i in 0..ins {
                let input = h.buffer(sig, i, true)?;
                h.inputs.push(input);
            }
            for i in 0..outs {
                let (buffer, t) = h.buffer(sig, i, false)?;
                h.outputs.push((buffer, t.shape().iter().product()));
            }
        }
        Ok(Npu { held: Mutex::new(h), name: file.to_owned() })
    }

    /// Every output for these inputs, in the model's order.
    pub fn run_all(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        let h = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let a = h.api;
        if inputs.len() != h.inputs.len() {
            return Err(format!("{} inputs given to a model of {}", inputs.len(), h.inputs.len()));
        }
        for (&(shape, data), &(buffer, t)) in inputs.iter().zip(&h.inputs) {
            if t.shape() != shape || data.len() != shape.iter().product::<usize>() {
                return Err(format!("{} values of shape {shape:?} given to an input of {:?}", data.len(), t.shape()));
            }
            // SAFETY: the buffer is the input's own, `shape`'s floats long as just checked, locked while written.
            unsafe { with_lock(a, buffer, WRITE, |p| std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len()))? };
        }
        let mut ins: Vec<Ptr> = h.inputs.iter().map(|i| i.0).collect();
        let mut outs: Vec<Ptr> = h.outputs.iter().map(|o| o.0).collect();
        // SAFETY: the compiled model and its buffers are live and ours while the lock is held.
        ok(unsafe { (a.run)(h.compiled, 0, ins.len(), ins.as_mut_ptr(), outs.len(), outs.as_mut_ptr()) }, "the run")?;
        h.outputs
            .iter()
            .map(|&(buffer, len)| {
                let mut out = vec![0f32; len];
                // SAFETY: the output's own buffer, `len` floats long, locked while read.
                unsafe { with_lock(a, buffer, READ, |p| std::ptr::copy_nonoverlapping(p, out.as_mut_ptr(), len))? };
                Ok(out)
            })
            .collect()
    }
}

/// Runs `f` on `buffer`'s floats while it is locked for `mode`.
/// # Safety
/// `buffer` must be a live buffer of this API, and `f` keep within its size.
unsafe fn with_lock(a: &Api, buffer: Ptr, mode: c_int, f: impl FnOnce(*mut f32)) -> Result<(), String> {
    let mut p = std::ptr::null_mut();
    // SAFETY: as the caller promises.
    unsafe {
        ok((a.lock)(buffer, &mut p, mode), "reaching a buffer")?;
        f(p.cast());
        ok((a.unlock)(buffer), "letting a buffer go")
    }
}

impl Held {
    /// A buffer of the NPU's liking for input or output `i` of signature `sig`, and that tensor's type.
    /// # Safety
    /// `sig` must be this model's, `i` one of its inputs' or outputs'.
    unsafe fn buffer(&self, sig: Ptr, i: usize, input: bool) -> Result<(Ptr, TensorType), String> {
        let a = self.api;
        let (mut tensor, mut needs, mut buffer) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        let mut t = TensorType { element_type: 0, rank: 0, dims: [0; 8], strides: [0; 8] };
        // SAFETY: as the caller promises; the requirements belong to the compiled model.
        unsafe {
            let (get, needed) = if input { (a.input_tensor, a.input_needs) } else { (a.output_tensor, a.output_needs) };
            ok(get(sig, i, &mut tensor), "a tensor")?;
            ok((a.tensor_type)(tensor, &mut t), "a tensor's type")?;
            if t.element_type != FLOAT32 {
                return Err(format!("{} {i} is not in floats", if input { "input" } else { "output" }));
            }
            ok(needed(self.compiled, 0, i, &mut needs), "a buffer's needs")?;
            ok((a.create_buffer)(self.env, &t, needs, &mut buffer), "a buffer")?;
        }
        Ok((buffer, t))
    }
}

impl Session for Npu {
    fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        self.run_all(inputs)
    }

    fn kind(&self) -> Kind {
        Kind::LiteRtNpu
    }
}

/// Opens the model's NPU export from its folder, else the `.tflite` LiteRT's GPU delegate takes.
#[derive(Debug)]
pub struct LiteRtNpu;

impl Backend for LiteRtNpu {
    fn kind(&self) -> Kind {
        Kind::LiteRtNpu
    }

    fn open(&self, spec: &Spec, dir: &Path) -> Result<Box<dyn Session>, String> {
        let own = Kind::LiteRtNpu.file(&spec.name);
        let file = if dir.join(&own).is_file() { own } else { Kind::LiteRtGpu.file(&spec.name) };
        Ok(Box::new(Npu::open(dir, &file)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn litert_types_are_laid_out_as_its_headers_say() {
        assert_eq!(std::mem::size_of::<TensorType>(), 72);
        assert_eq!(std::mem::size_of::<EnvOption>(), 24);
        assert_eq!(std::mem::offset_of!(EnvOption, value), 8);
        let t = TensorType {
            element_type: FLOAT32,
            rank: 2 | 1 << 7,
            dims: [1, 160_000, 0, 0, 0, 0, 0, 0],
            strides: [0; 8],
        };
        assert_eq!(t.shape(), [1, 160_000]);
    }

    #[test]
    fn a_phone_without_the_npus_libraries_is_refused_before_litert_is_loaded() {
        let dir = std::env::temp_dir().join(format!("djsugar-npu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.tflite"), b"x").unwrap();
        let spec = Spec { name: "m".into(), inputs: vec![vec![1]] };
        let e = LiteRtNpu.open(&spec, &dir).unwrap_err();
        assert!(e.contains("dispatch"), "{e}");
        assert!(LiteRtNpu.open(&Spec { name: "none".into(), inputs: vec![] }, &dir).unwrap_err().contains("no "));
        let _ = std::fs::remove_dir_all(dir);
    }
}
