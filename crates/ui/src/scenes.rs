//! The music's pictures, drawn by a pipeline made for each look: a phone's GPU pays for every pixel by the size of
//! the shader that draws it, and one look is a small part of them all. The pipelines are made on a thread of their
//! own as they are first wanted, the one for any look standing in meanwhile, so no frame waits for a compiler.

use std::collections::HashMap;
use std::sync::mpsc;

use crate::kept::Kept;

/// Looks past this are drawn by the pipeline for any look.
const LOOKS: u32 = 20;

/// What makes the quads' pipelines, on whichever thread.
pub(crate) struct Maker {
    pub(crate) device: wgpu::Device,
    pub(crate) layout: wgpu::PipelineLayout,
    pub(crate) module: wgpu::ShaderModule,
    pub(crate) format: wgpu::TextureFormat,
    pub(crate) stride: usize,
    pub(crate) attributes: &'static [wgpu::VertexAttribute],
    pub(crate) kept: Kept,
}

impl Maker {
    /// A pipeline drawing quads with the fragment shader `fs`, for the one `look` given or any.
    pub(crate) fn make(&self, fs: &str, look: Option<u32>) -> wgpu::RenderPipeline {
        let constants = look.map(|n| [("LOOK", f64::from(n))]);
        let fragment_options = wgpu::PipelineCompilationOptions {
            constants: constants.as_ref().map_or(&[], |c| &c[..]),
            ..Default::default()
        };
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

#[derive(Debug)]
pub(crate) struct Scenes {
    any: Option<wgpu::RenderPipeline>,
    /// Each look's own pipeline, or none while it is being made.
    own: HashMap<u32, Option<wgpu::RenderPipeline>>,
    ask: mpsc::Sender<u32>,
    made: mpsc::Receiver<(Option<u32>, wgpu::RenderPipeline)>,
    /// Whether looks get pipelines of their own; off only to compare them with the one for any look.
    pub(crate) own_looks: bool,
}

impl Scenes {
    /// Starts making the pipeline for any look at once, on its own thread, and each look's when asked.
    pub(crate) fn new(maker: Maker) -> Self {
        let (ask, asked) = mpsc::channel::<u32>();
        let (send, made) = mpsc::channel();
        std::thread::spawn(move || {
            let send_kept = |look, pipeline| {
                let sent = send.send((look, pipeline)).is_ok();
                maker.kept.keep();
                sent
            };
            if !send_kept(None, maker.make("fs_scene", None)) {
                return;
            }
            for look in asked {
                if !send_kept(Some(look), maker.make("fs_scene", Some(look))) {
                    return;
                }
            }
        });
        Self { any: None, own: HashMap::new(), ask, made, own_looks: true }
    }

    fn take(&mut self, (look, pipeline): (Option<u32>, wgpu::RenderPipeline)) {
        match look {
            Some(n) => drop(self.own.insert(n, Some(pipeline))),
            None => self.any = Some(pipeline),
        }
    }

    /// The pipeline for `look`: its own once made, else the one for any look, waited for if not yet made.
    pub(crate) fn get(&mut self, look: u32) -> Option<&wgpu::RenderPipeline> {
        while let Ok(m) = self.made.try_recv() {
            self.take(m);
        }
        if self.own_looks && look < LOOKS && !self.own.contains_key(&look) {
            self.own.insert(look, None);
            let _ = self.ask.send(look);
        }
        let own = self.own_looks && self.own.get(&look).is_some_and(Option::is_some);
        if !own {
            while self.any.is_none() {
                let m = self.made.recv().ok()?;
                self.take(m);
            }
            return self.any.as_ref();
        }
        self.own.get(&look).and_then(Option::as_ref)
    }

    /// Waits until every look asked for has its own pipeline.
    #[cfg(test)]
    pub(crate) fn settle(&mut self) {
        while self.any.is_none() || self.own.values().any(Option::is_none) {
            let Ok(m) = self.made.recv() else { return };
            self.take(m);
        }
    }
}
