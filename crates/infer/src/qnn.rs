//! A model compiled for a Snapdragon NPU's Hexagon generation, run by ONNX Runtime's QNN provider. Both the runtime
//! and QNN's libraries are loaded at run time from what was downloaded for the phone, so none of them is in the build.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use half::f16;
use ort::session::Session;
use ort::value::TensorRef;

/// A model compiled for the NPU, ready to run.
pub struct Part(Mutex<Session>);

static COOL: AtomicBool = AtomicBool::new(false);
static LOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether parts opened from now on run in the NPU's sustained mode rather than in bursts: a hot phone slows
/// every core, so the app asks for it once the system says the phone is warm.
pub fn set_cool(on: bool) {
    COOL.store(on, Ordering::Relaxed);
}

/// How each part opened since the last call was loaded, one line each, for the log.
pub fn take_loads() -> Vec<String> {
    std::mem::take(&mut *LOADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

impl Part {
    /// `name` in `dir`, with the runtime and QNN libraries; Err where the NPU refuses it, so the CPU takes over.
    /// Each part is published already compiled for its Hexagon generation: the `.onnx` file is a stub naming the
    /// context binary beside it, so there is nothing left to compile or keep, only that binary to load.
    pub fn open(dir: &Path, name: &str) -> Result<Self, String> {
        static RUNTIME: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
        let env = RUNTIME.get_or_init(|| runtime(dir)).as_ref().map_err(Clone::clone)?;
        let cool = COOL.load(Ordering::Relaxed);
        let (mode, said) = if cool {
            (ort::ep::qnn::PerformanceMode::SustainedHighPerformance, "sustained")
        } else {
            (ort::ep::qnn::PerformanceMode::Burst, "burst")
        };
        let began = std::time::Instant::now();
        // Leanest first: every part shares one spill-fill buffer and its contexts' resources (they never run on the
        // NPU at the same moment), and tensors live in memory the NPU reads directly. Older phones' NPU drivers lack
        // that memory's calls, so shared buffers alone come next, and the plain setup last: no part leaves the NPU.
        let open = |shared: bool, direct: bool| -> Result<Session, String> {
            use ort::ep::ArbitrarilyConfigurableExecutionProvider;
            let mut qnn = ort::ep::qnn::QNN::default()
                .with_backend_path(dir.join("libQnnHtp.so").to_string_lossy())
                .with_performance_mode(mode);
            if shared {
                qnn = qnn.with_arbitrary_config("enable_htp_spill_fill_buffer", "1");
            }
            if direct {
                qnn = qnn.with_arbitrary_config("enable_htp_shared_memory_allocator", "1");
            }
            let mut b = Session::builder(env).map_err(|e| e.to_string())?;
            if shared {
                b = b.with_config_entry("ep.share_ep_contexts", "1").map_err(|e| e.to_string())?;
            }
            b.with_execution_providers([qnn.build().error_on_failure()])
                .map_err(|e| e.to_string())?
                .commit_from_file(dir.join(name))
                .map_err(|e| e.to_string())
        };
        let (session, how) = match open(true, true) {
            Ok(s) => (s, "shared buffers, tensors in the NPU's memory".to_owned()),
            Err(direct) => match open(true, false) {
                Ok(s) => (s, format!("shared buffers, tensors copied: {direct}")),
                Err(shared) => (
                    open(false, false).map_err(|e| format!("{e} (shared buffers first: {shared})"))?,
                    format!("plain buffers, as shared ones were refused: {shared}"),
                ),
            },
        };
        let mb = std::fs::metadata(dir.join(name).with_extension("bin")).map_or(0, |m| m.len() >> 20);
        let line = format!(
            "{name}: loaded its precompiled context ({mb} MB) in {} ms, {said} mode, {how}",
            began.elapsed().as_millis()
        );
        LOADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
        Ok(Part(Mutex::new(session)))
    }

    /// The first output for these inputs, each its shape and values.
    pub fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<f32>, String> {
        let mut s = self.0.lock().map_err(|e| e.to_string())?;
        let values = inputs
            .iter()
            .map(|(shape, data)| TensorRef::from_array_view((shape.to_vec(), *data)).map(Into::into))
            .collect::<Result<Vec<ort::session::SessionInputValue<'_>>, _>>()
            .map_err(|e| e.to_string())?;
        let out = s.run(&values[..]).map_err(|e| e.to_string())?;
        let (_, all) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        Ok(all.to_vec())
    }

    /// As [`Self::run`], every output in order. A part built in half floats gets and gives them as such.
    pub fn run_all(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        let s = self.0.lock().map_err(|e| e.to_string())?;
        let names: Vec<String> = s.inputs().iter().map(|i| i.name().to_owned()).collect();
        drop(s);
        let named: Vec<_> = names.iter().zip(inputs).map(|(n, (sh, d))| (n.as_str(), *sh, *d)).collect();
        self.run_named(&named)
    }

    /// The part's output names in the order `run_all` returns them.
    pub fn output_names(&self) -> Result<Vec<String>, String> {
        let s = self.0.lock().map_err(|e| e.to_string())?;
        Ok(s.outputs().iter().map(|o| o.name().to_owned()).collect())
    }

    /// Inputs by name (a compiled part may list them in another order), every output in order (it renames those).
    pub fn run_named(&self, inputs: &[(&str, &[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        use ort::value::TensorElementType::Float16;
        let mut s = self.0.lock().map_err(|e| e.to_string())?;
        let half = |name: &str| s.inputs().iter().any(|i| i.name() == name && i.dtype().tensor_type() == Some(Float16));
        let values = inputs
            .iter()
            .map(|&(name, shape, data)| {
                let v: ort::session::SessionInputValue<'_> = if half(name) {
                    let v: Vec<f16> = data.iter().map(|&x| f16::from_f32(x)).collect();
                    ort::value::Tensor::from_array((shape.to_vec(), v)).map_err(|e| e.to_string())?.into()
                } else {
                    TensorRef::from_array_view((shape.to_vec(), data)).map_err(|e| e.to_string())?.into()
                };
                Ok((std::borrow::Cow::Borrowed(name), v))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let out = s.run(values).map_err(|e| e.to_string())?;
        (0..out.len())
            .map(|k| {
                let o = &out[k];
                match o.try_extract_tensor::<f16>() {
                    Ok((_, v)) => Ok(v.iter().map(|x| x.to_f32()).collect()),
                    Err(_) => o.try_extract_tensor::<f32>().map(|(_, v)| v.to_vec()).map_err(|e| e.to_string()),
                }
            })
            .collect()
    }
}

/// ONNX Runtime from `dir`, once a process: QNN's libraries first, dependencies before what needs them, as QNN
/// finds its stub by name.
fn runtime(dir: &Path) -> Result<ort::environment::Environment, String> {
    let stub = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("libQnnHtpV") && n.ends_with("Stub.so"))
        .ok_or("no NPU stub")?;
    for name in ["libQnnSystem.so", "libQnnHtp.so", &stub] {
        ort::util::preload_dylib(dir.join(name)).map_err(|e| format!("{name}: {e:?}"))?;
    }
    ort::init_from(dir.join("libonnxruntime.so")).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string())
}

impl std::fmt::Debug for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Part")
    }
}

impl crate::Session for Part {
    fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        self.run_all(inputs)
    }

    fn kind(&self) -> crate::Kind {
        crate::Kind::Qnn
    }
}

/// Opens `<name>.onnx`, the stub naming its context binary, from the folder of the phone's QNN download.
#[derive(Debug)]
pub struct Qnn;

impl crate::Backend for Qnn {
    fn kind(&self) -> crate::Kind {
        crate::Kind::Qnn
    }

    fn open(&self, spec: &crate::Spec, dir: &Path) -> Result<Box<dyn crate::Session>, String> {
        Ok(Box::new(Part::open(dir, &crate::Kind::Qnn.file(&spec.name))?))
    }
}
