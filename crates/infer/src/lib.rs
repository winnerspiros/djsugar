//! Fixed-shape models on the best this device has: a Snapdragon NPU (QNN), Google Tensor's (LiteRT), a phone's GPU (LiteRT), Apple's
//! Neural Engine (Core ML), a desktop's NVIDIA GPU (ONNX Runtime) or the CPU (rten), in the platform's order, each on
//! its own file; the first that opens and passes the caller's check is kept and remembered for the device.

use std::fmt;
use std::path::{Path, PathBuf};

pub mod coreml;
pub mod guard;
#[cfg(unix)]
pub mod litert;
#[cfg(unix)]
pub mod litert_npu;
#[cfg(any(windows, target_os = "linux"))]
pub mod ortgpu;
#[cfg(target_os = "android")]
pub mod qnn;
pub mod rten;

/// The CPU's time for `<name>.rten` in `dir`, if there, on one input: what the accelerators' probes compare with.
#[cfg(all(test, any(windows, target_os = "linux", target_vendor = "apple")))]
fn rten_baseline(dir: &Path, name: &str, shape: &[usize], input: &[f32]) -> Option<(Vec<f32>, f64)> {
    let spec = Spec { name: name.into(), inputs: vec![shape.to_vec()] };
    let session = Backend::open(&rten::Rten, &spec, dir).ok()?;
    let first = session.run(&[(shape, input)]).ok()?.concat();
    let began = std::time::Instant::now();
    for _ in 0..3 {
        session.run(&[(shape, input)]).ok()?;
    }
    Some((first, began.elapsed().as_secs_f64() * 1000.0 / 3.0))
}

/// A backend, as remembered and as named in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// ONNX Runtime's QNN provider with a context binary compiled for one Hexagon generation.
    Qnn,
    /// LiteRT's NPU accelerator: the model compiled on the phone for its NPU (Google Tensor's TPU).
    LiteRtNpu,
    /// LiteRT's GPU delegate.
    LiteRtGpu,
    /// Core ML: the Neural Engine where there is one, else the GPU and CPU.
    CoreMl,
    /// ONNX Runtime on a desktop's NVIDIA GPU (TensorRT, CUDA), for the models measured there.
    OrtGpu,
    /// The pure-Rust CPU runtime: runs everywhere, so it is always last.
    Rten,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Qnn, Kind::LiteRtNpu, Kind::LiteRtGpu, Kind::CoreMl, Kind::OrtGpu, Kind::Rten];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Qnn => "qnn",
            Kind::LiteRtNpu => "litert-npu",
            Kind::LiteRtGpu => "litert-gpu",
            Kind::CoreMl => "coreml",
            Kind::OrtGpu => "ort-gpu",
            Kind::Rten => "rten",
        }
    }

    pub fn parse(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The file this backend opens for the model `name`: each is exported for its backend ahead of time, never
    /// converted on the device.
    pub fn file(self, name: &str) -> String {
        let ext = match self {
            Kind::Qnn => "onnx",
            Kind::LiteRtNpu => "npu.tflite",
            Kind::LiteRtGpu => "tflite",
            Kind::CoreMl => "mlmodelc",
            Kind::OrtGpu => "gpu.onnx",
            Kind::Rten => "rten",
        };
        format!("{name}.{ext}")
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The operating systems whose backends differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Android,
    Apple,
    Other,
}

impl Os {
    pub const HERE: Os = if cfg!(target_os = "android") {
        Os::Android
    } else if cfg!(target_vendor = "apple") {
        Os::Apple
    } else {
        Os::Other
    };

    /// The order backends are tried in, fastest first. A backend without its file or its libraries refuses to
    /// open, so a phone without a Snapdragon NPU falls through QNN to its GPU.
    pub fn order(self) -> &'static [Kind] {
        match self {
            Os::Android => &[Kind::Qnn, Kind::LiteRtNpu, Kind::LiteRtGpu, Kind::Rten],
            Os::Apple => &[Kind::CoreMl, Kind::Rten],
            Os::Other => &[Kind::OrtGpu, Kind::Rten],
        }
    }
}

/// What a model is: the name its files go by and the fixed shape of each input, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub name: String,
    pub inputs: Vec<Vec<usize>>,
}

/// A model opened on one backend. Inputs are given in the model's order, each its shape and values; every output
/// comes back in order, as floats whatever precision the backend ran in.
pub trait Session: Send + Sync + fmt::Debug {
    fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String>;

    fn kind(&self) -> Kind;
}

/// A way to open models.
pub trait Backend: fmt::Debug {
    fn kind(&self) -> Kind;

    /// `spec`'s file for this backend from `dir`; Err where the file, the libraries or the hardware are missing.
    fn open(&self, spec: &Spec, dir: &Path) -> Result<Box<dyn Session>, String>;
}

/// The backends built for this platform, in [`Os::order`].
pub fn backends() -> Vec<Box<dyn Backend>> {
    let mut built: Vec<Box<dyn Backend>> = vec![
        #[cfg(target_os = "android")]
        Box::new(qnn::Qnn),
        #[cfg(unix)]
        Box::new(litert_npu::LiteRtNpu),
        #[cfg(unix)]
        Box::new(litert::LiteRtGpu),
        #[cfg(target_vendor = "apple")]
        Box::new(coreml::CoreMl),
        #[cfg(any(windows, target_os = "linux"))]
        Box::new(ortgpu::OrtGpu),
        Box::new(rten::Rten),
    ];
    Os::HERE
        .order()
        .iter()
        .filter_map(|&k| built.iter().position(|b| b.kind() == k).map(|at| built.swap_remove(at)))
        .collect()
}

/// The backend each model was last kept on, in a small file beside the models: `model=backend` a line, under a
/// first line naming the device, so a copy restored onto another device starts over.
#[derive(Clone, Debug)]
pub struct Picks {
    path: PathBuf,
    device: String,
}

impl Picks {
    pub fn new(path: PathBuf, device: &str) -> Self {
        Picks { path, device: device.replace('\n', " ") }
    }

    fn lines(&self) -> Vec<(String, Kind)> {
        let Ok(text) = std::fs::read_to_string(&self.path) else { return Vec::new() };
        let mut lines = text.lines();
        if lines.next() != Some(self.device.as_str()) {
            return Vec::new();
        }
        lines.filter_map(|l| l.split_once('=')).filter_map(|(m, k)| Some((m.to_owned(), Kind::parse(k)?))).collect()
    }

    pub fn get(&self, model: &str) -> Option<Kind> {
        self.lines().into_iter().find(|(m, _)| m == model).map(|(_, k)| k)
    }

    /// When the picks were last written.
    fn written(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(&self.path).and_then(|m| m.modified()).ok()
    }

    pub fn set(&self, model: &str, kind: Kind) -> Result<(), String> {
        let mut lines = self.lines();
        lines.retain(|(m, _)| m != model);
        lines.push((model.to_owned(), kind));
        let mut text = format!("{}\n", self.device);
        lines.iter().for_each(|(m, k)| text += &format!("{m}={k}\n"));
        std::fs::write(&self.path, text).map_err(|e| e.to_string())
    }
}

/// A model opened, and what was tried before it.
#[derive(Debug)]
pub struct Opened {
    pub session: Box<dyn Session>,
    /// Each backend that refused, with why, for the log.
    pub refused: Vec<(Kind, String)>,
}

/// `spec` from `dir` on the first of `backends` whose session opens and passes `check`, the remembered pick first
/// unless a backend ahead of it got its file after the pick (a GPU part published after the phone settled on the
/// CPU). The backend kept is remembered, the load watched by [`guard`]; Err with every refusal where none would.
pub fn open(
    spec: &Spec,
    dir: &Path,
    backends: &[Box<dyn Backend>],
    picks: Option<&Picks>,
    check: &dyn Fn(&dyn Session) -> Result<(), String>,
) -> Result<Opened, String> {
    guard::watched(dir, &spec.name, || open_first(spec, dir, backends, picks, check))
}

fn open_first(
    spec: &Spec,
    dir: &Path,
    backends: &[Box<dyn Backend>],
    picks: Option<&Picks>,
    check: &dyn Fn(&dyn Session) -> Result<(), String>,
) -> Result<Opened, String> {
    // A QNN part's context sits in its .bin: a new build there (a sha change in the list) counts as newer too.
    let newer = |kind: Kind| {
        let file = dir.join(kind.file(&spec.name));
        let bin = (kind == Kind::Qnn).then(|| file.with_extension("bin"));
        let at = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
        let picked = picks.and_then(Picks::written);
        std::iter::once(file.clone()).chain(bin).any(|f| matches!((at(&f), picked), (Some(f), Some(p)) if f > p))
    };
    let remembered = picks
        .and_then(|p| p.get(&spec.name))
        .filter(|&kept| !backends.iter().map(|b| b.kind()).take_while(|&k| k != kept).any(newer));
    let mut order: Vec<&dyn Backend> = backends.iter().map(AsRef::as_ref).collect();
    order.sort_by_key(|b| Some(b.kind()) != remembered);
    let mut refused = Vec::new();
    for b in order {
        match b.open(spec, dir).and_then(|s| check(s.as_ref()).map(|()| s)) {
            Ok(session) => {
                if Some(b.kind()) != remembered
                    && let Some(Err(e)) = picks.map(|p| p.set(&spec.name, b.kind()))
                {
                    refused.push((b.kind(), format!("kept, but not remembered: {e}")));
                }
                return Ok(Opened { session, refused });
            }
            Err(e) => refused.push((b.kind(), e)),
        }
    }
    let why: Vec<String> = refused.iter().map(|(k, e)| format!("{k}: {e}")).collect();
    Err(if why.is_empty() { format!("{}: no backend to open it", spec.name) } else { why.join("; ") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Debug)]
    struct Fake {
        kind: Kind,
        opens: bool,
        tried: &'static Mutex<Vec<Kind>>,
    }

    #[derive(Debug)]
    struct Ran(Kind);

    impl Session for Ran {
        fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
            Ok(inputs.iter().map(|(_, v)| v.to_vec()).collect())
        }

        fn kind(&self) -> Kind {
            self.0
        }
    }

    impl Backend for Fake {
        fn kind(&self) -> Kind {
            self.kind
        }

        fn open(&self, _: &Spec, _: &Path) -> Result<Box<dyn Session>, String> {
            self.tried.lock().unwrap().push(self.kind);
            if self.opens { Ok(Box::new(Ran(self.kind))) } else { Err("no".into()) }
        }
    }

    fn fakes(tried: &'static Mutex<Vec<Kind>>, opens: &[(Kind, bool)]) -> Vec<Box<dyn Backend>> {
        opens.iter().map(|&(kind, opens)| Box::new(Fake { kind, opens, tried }) as Box<dyn Backend>).collect()
    }

    fn spec() -> Spec {
        Spec { name: "audio".into(), inputs: vec![vec![1, 2]] }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("djsugar-infer-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn desktops_try_their_gpu_and_apples_core_ml_before_the_cpu() {
        assert_eq!(Os::Other.order(), [Kind::OrtGpu, Kind::Rten]);
        assert_eq!(Os::Apple.order(), [Kind::CoreMl, Kind::Rten]);
        assert_eq!(Kind::OrtGpu.file("ctc"), "ctc.gpu.onnx");
        assert_eq!(Kind::CoreMl.file("ctc"), "ctc.mlmodelc");
        assert_eq!(Kind::parse("ort-gpu"), Some(Kind::OrtGpu));
        let built: Vec<Kind> = backends().iter().map(|b| b.kind()).collect();
        if cfg!(any(windows, target_os = "linux")) {
            assert_eq!(built, [Kind::OrtGpu, Kind::Rten]);
        }
        if cfg!(target_vendor = "apple") {
            assert_eq!(built, [Kind::CoreMl, Kind::Rten]);
        }
    }

    #[test]
    fn each_platform_ends_on_the_cpu_and_android_tries_the_npu_first() {
        for os in [Os::Android, Os::Apple, Os::Other] {
            assert_eq!(os.order().last(), Some(&Kind::Rten));
        }
        assert_eq!(Os::Android.order()[0], Kind::Qnn);
        assert_eq!(Os::Apple.order()[0], Kind::CoreMl);
        assert!(backends().iter().any(|b| b.kind() == Kind::Rten));
    }

    #[test]
    fn names_and_files_go_both_ways() {
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.name()), Some(k));
        }
        assert_eq!(Kind::Qnn.file("audio"), "audio.onnx");
        assert_eq!(Kind::Rten.file("audio"), "audio.rten");
    }

    #[test]
    fn the_first_backend_that_opens_and_passes_is_kept_and_remembered() {
        static TRIED: Mutex<Vec<Kind>> = Mutex::new(Vec::new());
        let dir = scratch("keep");
        let picks = Picks::new(dir.join("picks"), "phone");
        let all = fakes(&TRIED, &[(Kind::Qnn, false), (Kind::LiteRtGpu, true), (Kind::Rten, true)]);
        let got = open(&spec(), &dir, &all, Some(&picks), &|_| Ok(())).unwrap();
        assert_eq!(got.session.kind(), Kind::LiteRtGpu);
        assert_eq!(got.refused.len(), 1);
        assert_eq!(picks.get("audio"), Some(Kind::LiteRtGpu));
        // The next start goes to the remembered backend before the rest.
        TRIED.lock().unwrap().clear();
        let again = open(&spec(), &dir, &all, Some(&picks), &|_| Ok(())).unwrap();
        assert_eq!(again.session.kind(), Kind::LiteRtGpu);
        assert_eq!(*TRIED.lock().unwrap(), [Kind::LiteRtGpu]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_backend_failing_the_check_is_passed_over() {
        static TRIED: Mutex<Vec<Kind>> = Mutex::new(Vec::new());
        let all = fakes(&TRIED, &[(Kind::LiteRtGpu, true), (Kind::Rten, true)]);
        let check = |s: &dyn Session| if s.kind() == Kind::Rten { Ok(()) } else { Err("off".into()) };
        let got = open(&spec(), Path::new("."), &all, None, &check).unwrap();
        assert_eq!(got.session.kind(), Kind::Rten);
        assert_eq!(got.refused, [(Kind::LiteRtGpu, "off".to_owned())]);
    }

    #[test]
    fn a_remembered_pick_that_stops_opening_is_replaced() {
        static TRIED: Mutex<Vec<Kind>> = Mutex::new(Vec::new());
        let dir = scratch("stale");
        let picks = Picks::new(dir.join("picks"), "phone");
        picks.set("audio", Kind::Qnn).unwrap();
        picks.set("text", Kind::Qnn).unwrap();
        let all = fakes(&TRIED, &[(Kind::Qnn, false), (Kind::Rten, true)]);
        assert_eq!(open(&spec(), &dir, &all, Some(&picks), &|_| Ok(())).unwrap().session.kind(), Kind::Rten);
        assert_eq!(picks.get("audio"), Some(Kind::Rten));
        assert_eq!(picks.get("text"), Some(Kind::Qnn));
        // Another device's picks are not used.
        assert_eq!(Picks::new(dir.join("picks"), "tablet").get("text"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_faster_backends_file_that_came_after_the_pick_is_tried_before_it() {
        static TRIED: Mutex<Vec<Kind>> = Mutex::new(Vec::new());
        let dir = scratch("newer");
        let picks = Picks::new(dir.join("picks"), "phone");
        picks.set("audio", Kind::Rten).unwrap();
        let all = fakes(&TRIED, &[(Kind::Qnn, false), (Kind::LiteRtGpu, true), (Kind::Rten, true)]);
        // The NPU's file was there before the pick: it alone does not undo it.
        let qnn = std::fs::File::create(dir.join("audio.onnx")).unwrap();
        qnn.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
        assert_eq!(open(&spec(), &dir, &all, Some(&picks), &|_| Ok(())).unwrap().session.kind(), Kind::Rten);
        assert_eq!(*TRIED.lock().unwrap(), [Kind::Rten]);
        // The GPU's file came later: the GPU is tried, kept and remembered.
        let gpu = std::fs::File::create(dir.join("audio.tflite")).unwrap();
        gpu.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
        TRIED.lock().unwrap().clear();
        assert_eq!(open(&spec(), &dir, &all, Some(&picks), &|_| Ok(())).unwrap().session.kind(), Kind::LiteRtGpu);
        assert_eq!(*TRIED.lock().unwrap(), [Kind::Qnn, Kind::LiteRtGpu]);
        assert_eq!(picks.get("audio"), Some(Kind::LiteRtGpu));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_opening_says_why_for_each() {
        static TRIED: Mutex<Vec<Kind>> = Mutex::new(Vec::new());
        let all = fakes(&TRIED, &[(Kind::Qnn, false), (Kind::Rten, false)]);
        let e = open(&spec(), Path::new("."), &all, None, &|_| Ok(())).unwrap_err();
        assert_eq!(e, "qnn: no; rten: no");
    }
}
