//! A model compiled for a Snapdragon NPU's Hexagon generation, run by ONNX Runtime's QNN provider. Both the runtime
//! and QNN's libraries are loaded at run time from what was downloaded for the phone, so none of them is in the build.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use half::f16;
use ort::session::{RunOptions, Session};
use ort::value::TensorRef;

/// A model compiled for the NPU, ready to run. Its session goes when the NPU restarts and opens afresh on its next
/// run, so the models come back by themselves.
pub struct Part(Arc<Held>);

struct Held {
    dir: PathBuf,
    name: String,
    /// Each input's name and whether it takes half floats, and the output names, as the model lists them.
    inputs: Vec<(String, bool)>,
    outputs: Vec<String>,
    /// The session and the NPU's life it was opened in: one from before a restart is dropped, never run.
    session: Mutex<Option<(u64, Session)>>,
    /// The mode the NPU was last asked to run this part in (see [`set_heat`]).
    mode: AtomicU8,
}

/// The NPU, process-wide: whose turn it is (by ticket, first come first served), its lives, and its crashes.
struct Npu {
    next: u64,
    serving: u64,
    life: u64,
    crashed: Option<Instant>,
    crashes: u32,
}

static NPU: Mutex<Npu> = Mutex::new(Npu { next: 0, serving: 0, life: 0, crashed: None, crashes: 0 });
static TURNS: Condvar = Condvar::new();
static HELD: Mutex<Vec<Weak<Held>>> = Mutex::new(Vec::new());
static MODE: AtomicU8 = AtomicU8::new(SUSTAINED);
static LOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static NOTE: OnceLock<fn(&str)> = OnceLock::new();

/// Restarts of the NPU this run that its models come back from; past these it is left to the CPU and GPU.
const RECOVERIES: u32 = 2;
/// How long the NPU is left alone after a restart before a model opens on it again.
const SETTLE: Duration = Duration::from_millis(1500);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where lines about the NPU's restarts go, as they happen.
pub fn notes_to(sink: fn(&str)) {
    let _ = NOTE.set(sink);
}

fn note(line: &str) {
    NOTE.get().map_or_else(|| lock(&LOADS).push(line.to_owned()), |n| n(line));
}

const SUSTAINED: u8 = 0;
const BALANCED: u8 = 1;
const SAVER: u8 = 2;

/// The mode every part runs in from its next run, loaded ones too, from the system's heat level: sustained when
/// cool, balanced at 2, power saver from 3. Burst is never asked: it holds the NPU's and the bus's clocks at their
/// top for work a song waits on for minutes, and heats the phone a deck plays on.
pub fn set_heat(level: u8) {
    MODE.store(mode_for(level), Ordering::Relaxed);
}

fn mode_for(level: u8) -> u8 {
    match level {
        0 | 1 => SUSTAINED,
        2 => BALANCED,
        _ => SAVER,
    }
}

/// A mode's name as the log and QNN's run option say it.
fn mode_name(mode: u8) -> &'static str {
    match mode {
        SUSTAINED => "sustained_high_performance",
        BALANCED => "balanced",
        _ => "power_saver",
    }
}

/// How each part opened since the last call was loaded, one line each, for the log.
pub fn take_loads() -> Vec<String> {
    std::mem::take(&mut *lock(&LOADS))
}

/// Why the NPU is not used again this run, if it is not: it restarted more often than its models come back from.
pub fn given_up() -> Option<String> {
    let crashes = lock(&NPU).crashes;
    (crashes > RECOVERIES).then(|| format!("the NPU restarted {crashes} times this run, so the CPU and GPU take over"))
}

/// Whether `e`, a load's error, says the NPU's memory is full (QNN 1002 or 1011) rather than that it restarted.
pub fn full(e: &str) -> bool {
    !restarted(e) && given_up().is_none() && (e.contains("Error code: 1002") || e.contains("Error code: 1011"))
}

/// Whether `e` says the NPU's DSP restarted (SSR) under a model, or, after one, that QNN went with it: its context
/// then falls to the CPU's provider, which has no kernel for it, or its binary no longer loads.
fn restarted(e: &str) -> bool {
    let after = lock(&NPU).crashed.is_some();
    e.contains("SSR")
        || e.contains("NPU crashed")
        || e.contains("graph execute error. Error code: 1003")
        || (after && (e.contains("com.microsoft.EPContext") || e.contains("Failed to create context from binary")))
}

/// One run or load on the NPU at a time, process-wide: two graphs at once crashed an S23 Ultra's. Turns go in
/// the order asked, so a small restorer piece waits for at most one piece of each other job.
struct Turn;

fn turn() -> Turn {
    let mut n = lock(&NPU);
    let ticket = n.next;
    n.next += 1;
    while n.serving != ticket {
        n = TURNS.wait(n).unwrap_or_else(PoisonError::into_inner);
    }
    Turn
}

impl Drop for Turn {
    fn drop(&mut self) {
        lock(&NPU).serving += 1;
        TURNS.notify_all();
    }
}

/// The NPU's current life once it settled after a restart; Err once it is given up.
fn settled() -> Result<u64, String> {
    if let Some(why) = given_up() {
        return Err(why);
    }
    let (life, crashed) = {
        let n = lock(&NPU);
        (n.life, n.crashed)
    };
    if let Some(wait) = crashed.and_then(|t| SETTLE.checked_sub(t.elapsed())) {
        std::thread::sleep(wait);
    }
    Ok(life)
}

/// After the NPU restarted in `life` (seen first by `who`): every session goes, QNN's backend with the last of
/// them, so each part opens afresh in the next life.
fn restart(life: u64, who: &str, e: &str) {
    let crashes = {
        let mut n = lock(&NPU);
        if n.life != life {
            return;
        }
        n.life += 1;
        n.crashed = Some(Instant::now());
        n.crashes += 1;
        n.crashes
    };
    let held: Vec<Arc<Held>> = {
        let mut h = lock(&HELD);
        h.retain(|w| w.strong_count() > 0);
        h.iter().filter_map(Weak::upgrade).collect()
    };
    // Sessions are only touched on a turn, which this is, so none is locked now.
    for p in &held {
        if let Ok(mut s) = p.session.try_lock() {
            *s = None;
        }
    }
    note(&if crashes > RECOVERIES {
        format!("the NPU restarted under {who} ({e}); it did {crashes} times this run, so the CPU and GPU take over")
    } else {
        format!(
            "the NPU restarted under {who} ({e}); every model lets go of it and opens again in {} ms ({crashes} of \
             {RECOVERIES})",
            SETTLE.as_millis()
        )
    });
}

impl Part {
    /// `name` in `dir`, with the runtime and QNN libraries; Err where the NPU refuses it, so the CPU takes over.
    /// Each part is published already compiled for its Hexagon generation: the `.onnx` file is a stub naming the
    /// context binary beside it, so there is nothing left to compile or keep, only that binary to load.
    pub fn open(dir: &Path, name: &str) -> Result<Self, String> {
        crate::guard::watched(dir, name, || Self::open_here(dir, name))
    }

    fn open_here(dir: &Path, name: &str) -> Result<Self, String> {
        let _turn = turn();
        let mut tries = 0;
        let (life, session, mode) = loop {
            let life = settled()?;
            match session(dir, name) {
                Ok(s) => break (life, s, MODE.load(Ordering::Relaxed)),
                Err(e) if tries == 0 && restarted(&e) => restart(life, name, &e),
                Err(e) => return Err(e),
            }
            tries += 1;
        };
        use ort::value::TensorElementType::Float16;
        let inputs =
            session.inputs().iter().map(|i| (i.name().to_owned(), i.dtype().tensor_type() == Some(Float16))).collect();
        let outputs = session.outputs().iter().map(|o| o.name().to_owned()).collect();
        let held = Arc::new(Held {
            dir: dir.to_owned(),
            name: name.to_owned(),
            inputs,
            outputs,
            session: Mutex::new(Some((life, session))),
            mode: AtomicU8::new(mode),
        });
        lock(&HELD).push(Arc::downgrade(&held));
        Ok(Part(held))
    }

    /// `f` on the part's session on the NPU's turn, opened afresh after a restart; once more where the NPU
    /// restarted under it.
    /// A loaded part whose mode the heat changed gets run options asking for the new one; QNN keeps it after.
    fn with<R>(&self, mut f: impl FnMut(&mut Session, &RunOptions) -> Result<R, String>) -> Result<R, String> {
        let _turn = turn();
        let held = &*self.0;
        let mut tries = 0;
        loop {
            let life = settled()?;
            let got = {
                let mut slot = lock(&held.session);
                if slot.as_ref().is_some_and(|(l, _)| *l != life) {
                    *slot = None;
                }
                let mut run = || {
                    if slot.is_none() {
                        let mode = MODE.load(Ordering::Relaxed);
                        *slot = Some((life, session(&held.dir, &held.name)?));
                        held.mode.store(mode, Ordering::Relaxed);
                    }
                    let (want, was) = (MODE.load(Ordering::Relaxed), held.mode.load(Ordering::Relaxed));
                    let mut opts = RunOptions::new().map_err(|e| e.to_string())?;
                    if want != was {
                        opts.set("qnn.htp_perf_mode", mode_name(want)).map_err(|e| e.to_string())?;
                    }
                    let got = slot.as_mut().map_or_else(|| Err("no session".to_owned()), |(_, s)| f(s, &opts));
                    if want != was && got.is_ok() {
                        held.mode.store(want, Ordering::Relaxed);
                        note(&format!("{}: now runs in {} mode", held.name, mode_name(want)));
                    }
                    got
                };
                let got = run();
                if got.as_ref().is_err_and(|e| restarted(e)) {
                    *slot = None;
                }
                got
            };
            match got {
                Err(e) if tries == 0 && restarted(&e) => restart(life, &held.name, &e),
                got => return got,
            }
            tries += 1;
        }
    }

    /// The first output for these inputs, each its shape and values.
    pub fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<f32>, String> {
        self.with(|s, opts| {
            let values = inputs
                .iter()
                .map(|(shape, data)| TensorRef::from_array_view((shape.to_vec(), *data)).map(Into::into))
                .collect::<Result<Vec<ort::session::SessionInputValue<'_>>, _>>()
                .map_err(|e| e.to_string())?;
            let out = s.run_with_options(&values[..], opts).map_err(|e| e.to_string())?;
            let (_, all) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            Ok(all.to_vec())
        })
    }

    /// As [`Self::run`], every output in order. A part built in half floats gets and gives them as such.
    pub fn run_all(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        let named: Vec<_> = self.0.inputs.iter().zip(inputs).map(|((n, _), (sh, d))| (n.as_str(), *sh, *d)).collect();
        self.run_named(&named)
    }

    /// The part's output names in the order `run_all` returns them.
    pub fn output_names(&self) -> Result<Vec<String>, String> {
        Ok(self.0.outputs.clone())
    }

    /// Inputs by name (a compiled part may list them in another order), every output in order (it renames those).
    pub fn run_named(&self, inputs: &[(&str, &[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        let half = |name: &str| self.0.inputs.iter().any(|(n, h)| n == name && *h);
        self.with(|s, opts| {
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
            let out = s.run_with_options(values, opts).map_err(|e| e.to_string())?;
            (0..out.len())
                .map(|k| {
                    let o = &out[k];
                    match o.try_extract_tensor::<f16>() {
                        Ok((_, v)) => Ok(v.iter().map(|x| x.to_f32()).collect()),
                        Err(_) => o.try_extract_tensor::<f32>().map(|(_, v)| v.to_vec()).map_err(|e| e.to_string()),
                    }
                })
                .collect()
        })
    }
}

/// A context let go on the NPU's turn: freeing one while another graph runs is no safer than two running.
impl Drop for Part {
    fn drop(&mut self) {
        let _turn = turn();
        *lock(&self.0.session) = None;
    }
}

/// `name` in `dir` opened on the NPU, its load logged: tensors in memory the NPU reads directly first, then copied
/// ones, as older drivers lack that memory's calls.
fn session(dir: &Path, name: &str) -> Result<Session, String> {
    static RUNTIME: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
    let env = RUNTIME.get_or_init(|| runtime(dir)).as_ref().map_err(Clone::clone)?;
    use ort::ep::qnn::PerformanceMode;
    let at = MODE.load(Ordering::Relaxed);
    let mode = [PerformanceMode::SustainedHighPerformance, PerformanceMode::Balanced, PerformanceMode::PowerSaver]
        [usize::from(at.min(SAVER))];
    let said = mode_name(at);
    let began = Instant::now();
    // No EP context sharing: it is for contexts compiled together, and each part here was compiled on its own.
    let open = |direct: bool| -> Result<Session, String> {
        use ort::ep::ArbitrarilyConfigurableExecutionProvider;
        let mut qnn = ort::ep::qnn::QNN::default()
            .with_backend_path(dir.join("libQnnHtp.so").to_string_lossy())
            .with_performance_mode(mode);
        if direct {
            qnn = qnn.with_arbitrary_config("enable_htp_shared_memory_allocator", "1");
        }
        Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_execution_providers([qnn.build().error_on_failure()])
            .map_err(|e| e.to_string())?
            .commit_from_file(dir.join(name))
            .map_err(|e| e.to_string())
    };
    // A driver without the direct memory's calls lacks them for every model and every launch: once refused, a mark
    // beside the models opens them with copied tensors at once. A dlsym of FastRPC from here finds the call where
    // ONNX Runtime's own lookup does not, so only its own try tells.
    static NO_DIRECT: AtomicBool = AtomicBool::new(false);
    let mark = dir.join("no-shared-memory");
    let (session, how) = match NO_DIRECT.load(Ordering::Relaxed) || mark.exists() {
        true => (open(false)?, "tensors copied".to_owned()),
        false => match open(true) {
            Ok(s) => (s, "tensors in the NPU's memory".to_owned()),
            Err(direct) => {
                NO_DIRECT.store(true, Ordering::Relaxed);
                let _ = std::fs::write(&mark, &direct);
                let why = direct.rsplit(" : ").next().unwrap_or(&direct).to_owned();
                (
                    open(false).map_err(|e| format!("{e} (direct memory first: {direct})"))?,
                    format!("tensors copied, as the NPU's shared memory is not had here ({why}), from now on"),
                )
            }
        },
    };
    let mb = std::fs::metadata(dir.join(name).with_extension("bin")).map_or(0, |m| m.len() >> 20);
    let line = format!(
        "{name}: loaded its precompiled context ({mb} MB) in {} ms, {said} mode, {how}",
        began.elapsed().as_millis()
    );
    lock(&LOADS).push(line);
    Ok(session)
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
