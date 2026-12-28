//! The music's pictures, drawn by a pipeline made for each look: a phone's GPU pays for every pixel by the size of
//! the shader that draws it, and one look is a small part of them all. The pipelines are made on a thread of their
//! own as they are first wanted, the one for any look standing in meanwhile, so no frame waits for a compiler.

use std::collections::HashMap;
use std::sync::mpsc;

#[cfg(feature = "wgpu")]
use crate::kept::Kept;

/// Looks past this are drawn by the pipeline for any look.
const LOOKS: u32 = 20;

/// What makes the music's pictures' pipelines, on the thread of their own.
pub(crate) trait Make: Send + 'static {
    type Pipeline: Send + 'static;
    fn scene(&self, look: Option<u32>) -> Self::Pipeline;
    /// Writes out what the driver compiled, for the next start.
    fn keep(&self);
}

/// What makes the quads' pipelines, on whichever thread.
#[cfg(feature = "wgpu")]
#[derive(Clone)]
pub(crate) struct Maker {
    pub(crate) device: wgpu::Device,
    pub(crate) layout: wgpu::PipelineLayout,
    pub(crate) module: wgpu::ShaderModule,
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) stride: usize,
    pub(crate) attributes: &'static [wgpu::VertexAttribute],
    pub(crate) kept: Kept,
    /// Whether its pictures go to the half-float picture of light.rs, bloomed and tone mapped by their own passes.
    pub(crate) high: bool,
}

#[cfg(feature = "wgpu")]
impl Make for Maker {
    type Pipeline = wgpu::RenderPipeline;

    fn scene(&self, look: Option<u32>) -> wgpu::RenderPipeline {
        self.make("fs_scene", look)
    }

    fn keep(&self) {
        self.kept.keep();
    }
}

#[cfg(feature = "wgpu")]
impl Maker {
    /// A pipeline drawing quads with the fragment shader `fs`, for the one `look` given or any.
    pub(crate) fn make(&self, fs: &str, look: Option<u32>) -> wgpu::RenderPipeline {
        let mut constants: Vec<(&str, f64)> = look.map(|n| ("LOOK", f64::from(n))).into_iter().collect();
        if self.high {
            constants.push(("HDR", 1.0));
        }
        let fragment_options = wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: self.stride as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: self.attributes,
                })],
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.module,
                entry_point: Some(fs),
                compilation_options: fragment_options,
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: self.kept.cache(),
        })
    }
}

/// Puts the calling thread behind the screen's: on Linux and Android each thread has its own nice value.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(unsafe_code, reason = "a libc call, present in every libc")]
fn behind() {
    unsafe extern "C" {
        fn setpriority(which: std::ffi::c_int, who: std::ffi::c_uint, prio: std::ffi::c_int) -> std::ffi::c_int;
    }
    // SAFETY: PRIO_PROCESS (0) and who 0 change only the calling thread's nice value; refused, it stays as it was.
    let _ = unsafe { setpriority(0, 0, 10) };
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn behind() {}

/// A pipeline the worker made: for which look, and how long it took.
type Made<P> = (Option<u32>, P, std::time::Duration);

#[derive(Debug)]
pub(crate) struct Scenes<P> {
    any: Option<P>,
    /// Each look's own pipeline, or none while it is being made.
    own: HashMap<u32, Option<P>>,
    ask: mpsc::Sender<u32>,
    made: mpsc::Receiver<Made<P>>,
    /// Whether looks get pipelines of their own; off only to compare them with the one for any look.
    pub(crate) own_looks: bool,
    /// What the log is to say of the pipelines: how long each took to make, and any frame that waited for one.
    pub(crate) notes: Vec<String>,
    /// The worker, joined on drop: left running, it compiled in the driver while the process exited and the
    /// driver's own statics (Mesa's LLVM) were torn down under it, a crash after every test had passed.
    worker: Option<std::thread::JoinHandle<()>>,
}

impl<P> Drop for Scenes<P> {
    fn drop(&mut self) {
        // Closing both channels ends the worker after the pipeline it is making: its next send or ask fails.
        drop(std::mem::replace(&mut self.ask, mpsc::channel().0));
        drop(std::mem::replace(&mut self.made, mpsc::channel().1));
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl<P: Send + 'static> Scenes<P> {
    /// Starts making the pipeline for any look at once, on its own thread, and each look's when asked.
    pub(crate) fn new<M: Make<Pipeline = P>>(maker: M) -> Self {
        let (ask, asked) = mpsc::channel::<u32>();
        let (send, made) = mpsc::channel();
        let worker = std::thread::Builder::new().name("pictures".into()).spawn(move || {
            let make = |look| {
                let began = std::time::Instant::now();
                let pipeline = maker.scene(look);
                send.send((look, pipeline, began.elapsed())).is_ok()
            };
            if !make(None) {
                return;
            }
            maker.keep();
            // Each look's own pipeline is made ahead, a compiler's work of 0.2 to 1.5 s each on a phone while a song
            // loads: at the screen's priority it took half of the one fast core the screen's thread had (a Dimensity
            // 6100+'s other one plays the sound), and frames took 100 to 600 ms. The pipeline for any look stands in.
            behind();
            let mut next = asked.recv().ok();
            while let Some(look) = next {
                if !make(Some(look)) {
                    return;
                }
                // What was compiled is written out once the looks asked for are made, not after each.
                next = asked.try_recv().ok().or_else(|| {
                    maker.keep();
                    asked.recv().ok()
                });
            }
        });
        Self { any: None, own: HashMap::new(), ask, made, own_looks: true, notes: Vec::new(), worker: worker.ok() }
    }

    fn take(&mut self, (look, pipeline, took): Made<P>) {
        let ms = took.as_millis();
        match look {
            Some(n) => {
                self.notes
                    .push(format!("the pictures' pipeline for look {n} made in {ms} ms, off the screen's thread"));
                drop(self.own.insert(n, Some(pipeline)));
            }
            None => {
                self.notes
                    .push(format!("the pictures' pipeline for any look made in {ms} ms, off the screen's thread"));
                self.any = Some(pipeline);
            }
        }
    }

    fn want(&mut self, look: u32) {
        if self.own_looks && look < LOOKS && !self.own.contains_key(&look) {
            self.own.insert(look, None);
            let _ = self.ask.send(look);
        }
    }

    /// Takes what the worker made. Looks are only made when first drawn, as twenty made ahead at launch took
    /// 1.6 s of a core while one look is shown; the pipeline for any look stands in meanwhile.
    pub(crate) fn ahead(&mut self) {
        while let Ok(m) = self.made.try_recv() {
            self.take(m);
        }
    }

    /// The pipeline for `look`: its own once made, else the one for any look, waited for if not yet made.
    pub(crate) fn get(&mut self, look: u32) -> Option<&P> {
        while let Ok(m) = self.made.try_recv() {
            self.take(m);
        }
        self.want(look);
        let own = self.own_looks && self.own.get(&look).is_some_and(Option::is_some);
        if !own {
            let began = std::time::Instant::now();
            while self.any.is_none() {
                let m = self.made.recv().ok()?;
                self.take(m);
            }
            let waited = began.elapsed().as_millis();
            if waited > 0 {
                self.notes.push(format!("a frame waited {waited} ms for the pictures' pipeline"));
            }
            return self.any.as_ref();
        }
        self.own.get(&look).and_then(Option::as_ref)
    }

    /// Every pipeline made so far, for a backend that lets go of them itself.
    #[cfg(feature = "blade")]
    pub(crate) fn made(&mut self) -> impl Iterator<Item = P> + '_ {
        while let Ok(m) = self.made.try_recv() {
            self.take(m);
        }
        self.any.take().into_iter().chain(self.own.drain().filter_map(|(_, p)| p))
    }

    /// Waits until every look asked for has its own pipeline.
    #[cfg(all(test, feature = "wgpu"))]
    pub(crate) fn settle(&mut self) {
        while self.any.is_none() || self.own.values().any(Option::is_none) {
            let Ok(m) = self.made.recv() else { return };
            self.take(m);
        }
    }
}
