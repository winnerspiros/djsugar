//! Matrix products on the GPU through wgpu (Vulkan, Metal, DX12): the 8-bit weights stay on the GPU, each product
//! sends its input and reads back its output. Used where a product has enough rows to beat the CPU's int8 kernels;
//! software rasterizers (no real GPU) are never used.

use std::sync::{Mutex, OnceLock, PoisonError};

/// Products with fewer rows stay on the CPU: sending and reading back costs more than they save.
pub const MIN_ROWS: usize = 16;
/// Rows and columns each workgroup works out, and values along the inner dimension per step.
const TILE: u32 = 64;

const SHADER: &str = r"
struct Dims { m: u32, n: u32, k4: u32, has_bias: u32 }
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> x: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> w: array<u32>;
@group(0) @binding(3) var<storage, read> scale: array<f32>;
@group(0) @binding(4) var<storage, read> bias: array<f32>;
@group(0) @binding(5) var<storage, read_write> y: array<f32>;

var<workgroup> xs: array<vec4<f32>, 256>;
var<workgroup> ws: array<vec4<f32>, 256>;

fn bytes(p: u32) -> vec4<f32> {
    let v = bitcast<i32>(p);
    return vec4<f32>(f32((v << 24u) >> 24u), f32((v << 16u) >> 24u), f32((v << 8u) >> 24u), f32(v >> 24u));
}

@compute @workgroup_size(16, 16)
fn main(@builtin(local_invocation_id) lid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
    let t = lid.y * 16u + lid.x;
    let lr = t / 4u;
    let lk = t % 4u;
    let xr = wid.y * 64u + lr;
    let wr = wid.x * 64u + lr;
    var acc: array<array<f32, 4>, 4>;
    for (var k0 = 0u; k0 < dims.k4; k0 += 4u) {
        let k = k0 + lk;
        xs[t] = select(vec4<f32>(), x[min(xr, dims.m - 1u) * dims.k4 + min(k, dims.k4 - 1u)], xr < dims.m && k < dims.k4);
        ws[t] = select(vec4<f32>(), bytes(w[min(wr, dims.n - 1u) * dims.k4 + min(k, dims.k4 - 1u)]), wr < dims.n && k < dims.k4);
        workgroupBarrier();
        for (var kk = 0u; kk < 4u; kk++) {
            var b: array<vec4<f32>, 4>;
            for (var j = 0u; j < 4u; j++) { b[j] = ws[(lid.x * 4u + j) * 4u + kk]; }
            for (var i = 0u; i < 4u; i++) {
                let a = xs[(lid.y * 4u + i) * 4u + kk];
                for (var j = 0u; j < 4u; j++) { acc[i][j] += dot(a, b[j]); }
            }
        }
        workgroupBarrier();
    }
    for (var i = 0u; i < 4u; i++) {
        let r = wid.y * 64u + lid.y * 4u + i;
        for (var j = 0u; j < 4u; j++) {
            let c = wid.x * 64u + lid.x * 4u + j;
            if r < dims.m && c < dims.n {
                y[r * dims.n + c] = acc[i][j] * scale[c] + select(0.0, bias[c], dims.has_bias != 0u);
            }
        }
    }
}
";

/// The GPU and the product's pipeline.
pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    pub name: String,
    /// Products run one at a time: the GPU is shared with the screen, and order keeps memory flat.
    turn: Mutex<()>,
}

impl std::fmt::Debug for Gpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// What the GPU and the CPU each took for a layer, when they were measured: for the log.
pub static MEASURED: OnceLock<String> = OnceLock::new();

static USE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The GPU failed a product its weights live for: models loaded from now on stay on the CPU, and the one at work
/// stops (its thread's panic is caught where models are run).
pub fn failed() -> ! {
    set_enabled(false);
    panic!("the GPU failed a product");
}

/// Whether products may go to the GPU, for weights readied from now on.
pub fn set_enabled(on: bool) {
    USE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The GPU, found once; None without a real one (or when turned off).
pub fn get() -> Option<&'static Gpu> {
    static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
    if !USE.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    GPU.get_or_init(|| std::panic::catch_unwind(|| Gpu::open().filter(Gpu::pays)).ok().flatten()).as_ref()
}

impl Gpu {
    fn open() -> Option<Gpu> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .ok()?;
        let info = adapter.get_info();
        // A CPU pretending (lavapipe, WARP) is slower than our own kernels; tests may still ask for one.
        if info.device_type == wgpu::DeviceType::Cpu && std::env::var("DJSUGAR_SOFT_GPU").as_deref() != Ok("1") {
            return None;
        }
        let limits = adapter.limits();
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("speech"),
            required_limits: wgpu::Limits {
                max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
                max_buffer_size: limits.max_buffer_size,
                max_storage_buffers_per_shader_stage: limits.max_storage_buffers_per_shader_stage.min(8),
                ..wgpu::Limits::downlevel_defaults()
            },
            ..Default::default()
        }))
        .ok()?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("int8 product"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("int8 product"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Some(Gpu { device, queue, pipeline, name: format!("{} ({:?})", info.name, info.backend), turn: Mutex::new(()) })
    }

    /// Whether a product the size of a model layer's is done sooner here than by the CPU's own kernels: on many
    /// phones a GPU shared with the screen is the slower, so each machine is measured, once, rather than guessed.
    fn pays(&self) -> bool {
        if std::env::var("DJSUGAR_SOFT_GPU").as_deref() == Ok("1") {
            return true;
        }
        let (out, inp, rows) = (1024, 1024, 256);
        let q: Vec<i8> = (0..out * inp).map(|i| (i * 31 % 255) as i8).collect();
        let scale = vec![1e-3; out];
        let x: Vec<f32> = (0..rows * inp).map(|i| (i % 97) as f32 / 97.0).collect();
        let w = self.weights(&q, out, inp, &scale, None);
        let mut y = Vec::new();
        // Once to warm the pipeline, then timed.
        if self.product(&w, &x, rows, &mut y).is_none() {
            return false;
        }
        let best = |f: &mut dyn FnMut() -> bool| {
            (0..3)
                .map(|_| {
                    let at = std::time::Instant::now();
                    if f() { at.elapsed() } else { std::time::Duration::MAX }
                })
                .min()
                .unwrap_or(std::time::Duration::MAX)
        };
        let gpu = best(&mut || self.product(&w, &x, rows, &mut y).is_some());
        let k = crate::linear::Kernel::default();
        let rows_f: Vec<f32> = q.iter().map(|&v| f32::from(v) * 1e-3).collect();
        let lin = crate::linear::Linear::new(&rows_f, out, inp, None).ready(&k, false);
        let mut s = crate::linear::Scratch::default();
        let cpu = best(&mut || {
            lin.forward(&k, &x, rows, &mut y, &mut s);
            true
        });
        let _ = MEASURED.set(format!("{}: {} us a layer, the CPU {} us", self.name, gpu.as_micros(), cpu.as_micros()));
        gpu < cpu
    }

    fn storage(&self, bytes: &[u8]) -> wgpu::Buffer {
        use wgpu::util::DeviceExt;
        self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: if bytes.is_empty() { &[0; 4] } else { bytes },
            usage: wgpu::BufferUsages::STORAGE,
        })
    }

    /// `[out][inp]` 8-bit weights with a scale per output, padded to whole groups of four along `inp`.
    pub fn weights(&self, q: &[i8], out: usize, inp: usize, scale: &[f32], bias: Option<&[f32]>) -> Weights {
        let k4 = inp.div_ceil(4);
        let mut packed = vec![0u32; out * k4];
        for (row, dst) in q.chunks_exact(inp).zip(packed.chunks_exact_mut(k4)) {
            for (i, &v) in row.iter().enumerate() {
                dst[i / 4] |= u32::from(v as u8) << (8 * (i % 4));
            }
        }
        let le = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        Weights {
            w: self.storage(&packed.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>()),
            scale: self.storage(&le(scale)),
            bias: self.storage(&le(bias.unwrap_or(&[]))),
            has_bias: bias.is_some(),
            out,
            inp,
        }
    }

    /// `y = x Wᵀ · scale + bias` for `rows` rows of `x`; None if the GPU failed (the caller falls back to the CPU).
    pub fn product(&self, wt: &Weights, x: &[f32], rows: usize, y: &mut Vec<f32>) -> Option<()> {
        let (inp, out) = (wt.inp, wt.out);
        let k4 = inp.div_ceil(4);
        let mut input = Vec::with_capacity(rows * k4 * 16);
        for row in x.chunks_exact(inp).take(rows) {
            input.extend(row.iter().flat_map(|f| f.to_le_bytes()));
            input.resize(input.len() + (k4 * 4 - inp) * 4, 0);
        }
        let dims: Vec<u8> =
            [rows as u32, out as u32, k4 as u32, u32::from(wt.has_bias)].iter().flat_map(|v| v.to_le_bytes()).collect();
        let size = (rows * out * 4) as u64;
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        use wgpu::util::DeviceExt;
        let dims = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &dims,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let xb = self.storage(&input);
        let yb = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let back = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = self.pipeline.get_bind_group_layout(0);
        let entries: Vec<wgpu::BindGroupEntry<'_>> = [&dims, &xb, &wt.w, &wt.scale, &wt.bias, &yb]
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() })
            .collect();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &entries,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups((out as u32).div_ceil(TILE), (rows as u32).div_ceil(TILE), 1);
        }
        enc.copy_buffer_to_buffer(&yb, 0, &back, 0, size);
        self.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        back.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).ok()?;
        rx.recv().ok()?.ok()?;
        let data = back.slice(..).get_mapped_range().ok()?;
        y.clear();
        y.extend(data.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)));
        Some(())
    }
}

/// A layer's weights, resident on the GPU.
#[derive(Debug)]
pub struct Weights {
    w: wgpu::Buffer,
    scale: wgpu::Buffer,
    bias: wgpu::Buffer,
    has_bias: bool,
    out: usize,
    inp: usize,
}

fn block_on<F: Future>(f: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = std::pin::pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a GPU, or `DJSUGAR_SOFT_GPU=1` with a software one (lavapipe).
    #[test]
    fn matches_the_cpu_sums() {
        let Some(g) = get() else {
            assert!(std::env::var("DJSUGAR_SOFT_GPU").as_deref() != Ok("1"), "a software GPU was asked for");
            return eprintln!("no GPU");
        };
        for (out, inp, rows) in [(37, 9, 17), (130, 1027, 70), (64, 64, 64)] {
            let q: Vec<i8> = (0..out * inp).map(|i| ((i * 7919) % 255) as i32 - 127).map(|v| v as i8).collect();
            let scale: Vec<f32> = (0..out).map(|i| 0.01 + i as f32 * 1e-4).collect();
            let bias: Vec<f32> = (0..out).map(|i| i as f32 * 0.1).collect();
            let x: Vec<f32> = (0..rows * inp).map(|i| ((i * 104_729) % 97) as f32 / 30.0 - 1.5).collect();
            let wt = g.weights(&q, out, inp, &scale, Some(&bias));
            let mut y = Vec::new();
            g.product(&wt, &x, rows, &mut y).expect("product");
            for r in 0..rows {
                for c in 0..out {
                    let want: f32 =
                        (0..inp).map(|k| x[r * inp + k] * f32::from(q[c * inp + k])).sum::<f32>() * scale[c] + bias[c];
                    let got = y[r * out + c];
                    assert!(
                        (got - want).abs() <= 1e-3 * want.abs().max(1.0),
                        "{out}x{inp}x{rows} at {r},{c}: {got} vs {want}"
                    );
                }
            }
        }
    }
}
