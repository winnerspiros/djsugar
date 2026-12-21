//! A desktop's GPU or NPU through ONNX Runtime, loaded at run time from the models' folder (none of it is built in):
//! TensorRT or CUDA on NVIDIA, OpenVINO on Intel GPUs and NPUs, DirectML on any Direct3D 12 GPU. The app tries those
//! in [`PROVIDERS`] that the runtime's build has, in order, and keeps the first that takes the model.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use half::f16;
use ort::session::Session;
use ort::value::TensorRef;

/// An execution provider of ONNX Runtime that runs on an accelerator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    TensorRt,
    Cuda,
    OpenVino,
    DirectMl,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::TensorRt => "TensorRT",
            Provider::Cuda => "CUDA",
            Provider::OpenVino => "OpenVINO",
            Provider::DirectMl => "DirectML",
        }
    }
}

/// The providers the app tries, fastest first: those measured faster than the CPU and giving what it gives. On an
/// L4, TensorRT takes 2 ms a 10 s window and CUDA 7 ms, against 331 ms for rten; [`UNMEASURED`] ones have not run
/// on their hardware yet, so the CPU takes the model there.
pub const PROVIDERS: [Provider; 2] = [Provider::TensorRt, Provider::Cuda];

/// Providers that work but are not tried until measured on their hardware: Intel's GPUs and NPUs, and DirectML,
/// which every Direct3D 12 GPU (AMD's, Qualcomm's) has.
pub const UNMEASURED: [Provider; 2] = [Provider::OpenVino, Provider::DirectMl];

/// ONNX Runtime's library and the libraries it needs loaded before it, as the folder holds them.
pub fn libraries(windows: bool) -> (&'static str, &'static [&'static str]) {
    if windows { ("onnxruntime.dll", &["DirectML.dll"]) } else { ("libonnxruntime.so", &[]) }
}

/// A model opened on one provider.
pub struct Part {
    session: Mutex<Session>,
    provider: Provider,
}

impl Part {
    /// `file` in `dir` on the first of `providers` that takes it; Err with each one's reason where none does.
    pub fn open(dir: &Path, file: &str, providers: &[Provider]) -> Result<Self, String> {
        let env = environment(dir)?;
        if !dir.join(file).is_file() {
            return Err(format!("no {file}"));
        }
        let mut refused = Vec::new();
        for &p in providers {
            match session(env, &dir.join(file), p, dir) {
                Ok(session) => return Ok(Part { session: Mutex::new(session), provider: p }),
                Err(e) => refused.push(format!("{}: {e}", p.name())),
            }
        }
        Err(refused.join("; "))
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }
}

fn session(env: &ort::environment::Environment, file: &Path, p: Provider, dir: &Path) -> Result<Session, String> {
    use ort::ep;
    let builder = Session::builder(env).map_err(text)?;
    let builder = match p {
        Provider::TensorRt => {
            let cache = dir.join("tensorrt").to_string_lossy().into_owned();
            builder.with_execution_providers([ep::TensorRT::default()
                .with_fp16(true)
                .with_engine_cache(true)
                .with_engine_cache_path(cache)
                .build()
                .error_on_failure()])
        }
        Provider::Cuda => builder.with_execution_providers([ep::CUDA::default().build().error_on_failure()]),
        Provider::OpenVino => {
            let cache = dir.join("openvino").to_string_lossy().into_owned();
            // GPU before NPU: Intel's NPUs are slower than its GPUs for models this size, and only take some ops.
            builder.with_execution_providers([ep::OpenVINO::default()
                .with_device_type("AUTO:GPU,NPU")
                .with_cache_dir(cache)
                .build()
                .error_on_failure()])
        }
        // DirectML runs one node at a time on its queue and plans its own memory.
        Provider::DirectMl => builder
            .with_memory_pattern(false)
            .map_err(text)?
            .with_parallel_execution(false)
            .map_err(text)?
            .with_execution_providers([directml()]),
    };
    builder.map_err(text)?.commit_from_file(file).map_err(text)
}

fn text(e: impl ToString) -> String {
    e.to_string()
}

#[cfg(windows)]
fn directml() -> ort::ep::ExecutionProviderDispatch {
    use ort::ep::directml::{DeviceFilter, PerformancePreference};
    ort::ep::DirectML::default()
        .with_device_filter(DeviceFilter::Gpu)
        .with_performance_preference(PerformancePreference::HighPerformance)
        .build()
        .error_on_failure()
}

#[cfg(not(windows))]
fn directml() -> ort::ep::ExecutionProviderDispatch {
    ort::ep::DirectML::default().build().error_on_failure()
}

/// ONNX Runtime, loaded once a process from the first folder that has it: a folder still without it is refused
/// until it comes.
fn environment(dir: &Path) -> Result<&'static ort::environment::Environment, String> {
    static RUNTIME: OnceLock<ort::environment::Environment> = OnceLock::new();
    static LOADING: Mutex<()> = Mutex::new(());
    let _one = LOADING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(env) = RUNTIME.get() {
        return Ok(env);
    }
    let env = runtime(dir)?;
    Ok(RUNTIME.get_or_init(|| env))
}

/// ONNX Runtime from `dir`, after the libraries it needs.
fn runtime(dir: &Path) -> Result<ort::environment::Environment, String> {
    let (lib, needs) = libraries(cfg!(windows));
    if !dir.join(lib).is_file() {
        return Err(format!("no {lib}"));
    }
    for name in needs.iter().filter(|n| dir.join(n).is_file()) {
        ort::util::preload_dylib(dir.join(name)).map_err(|e| format!("{name}: {e:?}"))?;
    }
    ort::init_from(dir.join(lib)).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string())
}

impl std::fmt::Debug for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Part({})", self.provider.name())
    }
}

impl crate::Session for Part {
    /// Inputs in the model's order; a model made in half floats gets and gives them as such.
    fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        use ort::value::TensorElementType::Float16;
        let mut s = self.session.lock().map_err(|e| e.to_string())?;
        let half: Vec<bool> = s.inputs().iter().map(|i| i.dtype().tensor_type() == Some(Float16)).collect();
        let values = inputs
            .iter()
            .zip(half)
            .map(|(&(shape, data), half)| {
                let v: ort::session::SessionInputValue<'_> = if half {
                    let v: Vec<f16> = data.iter().map(|&x| f16::from_f32(x)).collect();
                    ort::value::Tensor::from_array((shape.to_vec(), v)).map_err(|e| e.to_string())?.into()
                } else {
                    TensorRef::from_array_view((shape.to_vec(), data)).map_err(|e| e.to_string())?.into()
                };
                Ok(v)
            })
            .collect::<Result<Vec<_>, String>>()?;
        let out = s.run(&values[..]).map_err(|e| e.to_string())?;
        (0..out.len())
            .map(|k| match out[k].try_extract_tensor::<f16>() {
                Ok((_, v)) => Ok(v.iter().map(|x| x.to_f32()).collect()),
                Err(_) => out[k].try_extract_tensor::<f32>().map(|(_, v)| v.to_vec()).map_err(|e| e.to_string()),
            })
            .collect()
    }

    fn kind(&self) -> crate::Kind {
        crate::Kind::OrtGpu
    }
}

/// Opens `<name>.gpu.onnx` with ONNX Runtime from the same folder.
#[derive(Debug)]
pub struct OrtGpu;

impl crate::Backend for OrtGpu {
    fn kind(&self) -> crate::Kind {
        crate::Kind::OrtGpu
    }

    fn open(&self, spec: &crate::Spec, dir: &Path) -> Result<Box<dyn crate::Session>, String> {
        let file = crate::Kind::OrtGpu.file(&spec.name);
        Ok(Box::new(Part::open(dir, &file, &PROVIDERS)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_providers_measured_faster_than_the_cpu_are_tried() {
        assert_eq!(PROVIDERS, [Provider::TensorRt, Provider::Cuda]);
        assert!(UNMEASURED.iter().all(|p| !PROVIDERS.contains(p)));
        assert_eq!(libraries(true), ("onnxruntime.dll", &["DirectML.dll"][..]));
    }

    #[test]
    fn a_folder_without_the_runtime_is_refused_not_crashed() {
        let dir = std::env::temp_dir().join(format!("djs-ortgpu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let e = Part::open(&dir, "ctc.gpu.onnx", &PROVIDERS).unwrap_err();
        assert_eq!(e, format!("no {}", libraries(cfg!(windows)).0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Runs `$DJS_ORT_DIR/<$DJS_ORT_MODEL>.gpu.onnx` on each provider the runtime there has and on ONNX Runtime's
    /// CPU, and compares: for the machines with the hardware (CI's Windows runner, a rented GPU).
    #[test]
    #[ignore = "needs ONNX Runtime and a model in DJS_ORT_DIR"]
    fn each_provider_gives_what_the_cpu_does() {
        use crate::Session as _;
        let dir = std::path::PathBuf::from(std::env::var("DJS_ORT_DIR").unwrap());
        let name = std::env::var("DJS_ORT_MODEL").unwrap_or("ctc".into());
        let len: usize = std::env::var("DJS_ORT_LEN").map_or(160_000, |l| l.parse().unwrap());
        let shape = [1, len];
        let input: Vec<f32> =
            (0..len).map(|i| ((i as f32) * 0.013).sin() * 0.3 + ((i * 7919 % 1000) as f32 - 500.0) * 1e-4).collect();
        let file = crate::Kind::OrtGpu.file(&name);
        let timed = |part: &Part| {
            let first = part.run(&[(&shape, &input)]).unwrap();
            let began = std::time::Instant::now();
            for _ in 0..5 {
                part.run(&[(&shape, &input)]).unwrap();
            }
            (first.concat(), began.elapsed().as_secs_f64() * 1000.0 / 5.0)
        };
        let cpu = {
            let session =
                Session::builder(environment(&dir).unwrap()).unwrap().commit_from_file(dir.join(&file)).unwrap();
            Part { session: Mutex::new(session), provider: Provider::Cuda }
        };
        let (want, cpu_ms) = timed(&cpu);
        println!("CPU {cpu_ms:.1} ms");
        if let Some((got, ms)) = crate::rten_baseline(&dir, &name, &shape, &input) {
            println!("rten (the CPU backend) {ms:.1} ms cos {:.6}", cosine(&got, &want));
        }
        for &p in PROVIDERS.iter().chain(&UNMEASURED) {
            match Part::open(&dir, &file, &[p]) {
                Ok(part) => {
                    let (got, ms) = timed(&part);
                    let cos = cosine(&got, &want);
                    println!("{} {ms:.1} ms cos {cos:.6} ({:.1}x the CPU)", p.name(), cpu_ms / ms);
                    assert!(cos > 0.999, "{} cos {cos}", p.name());
                }
                Err(e) => println!("{} refused: {e}", p.name()),
            }
        }
        // A machine without a GPU (CI's Windows runner) still checks DirectML's arithmetic on the first adapter,
        // Windows' software one.
        if cfg!(windows) {
            let ep = ort::ep::DirectML::default().with_device_id(0).build().error_on_failure();
            let session = (|| {
                Session::builder(environment(&dir)?)
                    .map_err(text)?
                    .with_memory_pattern(false)
                    .map_err(text)?
                    .with_parallel_execution(false)
                    .map_err(text)?
                    .with_execution_providers([ep])
                    .map_err(text)?
                    .commit_from_file(dir.join(&file))
                    .map_err(text)
            })();
            match session {
                Ok(session) => {
                    let (got, ms) = timed(&Part { session: Mutex::new(session), provider: Provider::DirectMl });
                    let cos = cosine(&got, &want);
                    println!("DirectML on adapter 0 {ms:.1} ms cos {cos:.6}");
                    assert!(cos > 0.999, "DirectML on adapter 0 cos {cos}");
                }
                Err(e) => println!("DirectML on adapter 0 refused: {e}"),
            }
        }
    }

    fn cosine(a: &[f32], b: &[f32]) -> f64 {
        let dot: f64 = a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum();
        let norm = |v: &[f32]| v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
        dot / (norm(a) * norm(b))
    }
}
