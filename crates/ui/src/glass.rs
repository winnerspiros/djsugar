//! Glass that shows what lies behind it. Where panes come, the scene so far is blurred by halving it three times and
//! doubling it back once, and the panes bend and tint the result; a clear pane looks at the scene as it is. A
//! screen that cannot be looked at gets the frame from a picture of its own, copied over when it is done.

use crate::Pane;
use crate::timing::{Kind, Timing};

/// How often the scene is halved: a light frost, about twelve pixels wide.
const HALVES: usize = 3;
/// Which of the halved pictures the panes look through, after the smaller ones were doubled back into it.
const SEEN: usize = 1;

const PANE_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    0 => Float32x4, 1 => Float32x4, 2 => Uint32, 3 => Uint32, 4 => Float32x4, 5 => Float32x4
];

/// A picture to draw into and to look at.
#[derive(Debug)]
struct Sheet {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    seen: wgpu::BindGroup,
}

/// The scene and its halved copies, for one size of window.
#[derive(Debug)]
struct Behind {
    size: (u32, u32),
    scene: Sheet,
    /// The scene as it was when a clear pane came, for that pane to look at.
    clear: Sheet,
    halved: Vec<Sheet>,
}

/// How many texels round the part looked at are copied from the screen too: the halving reads one beyond it.
const MARGIN: u32 = 12;

/// How far beyond its edge a pane looks: its bend, and the width of the frost.
const REACH: f32 = 40.0;

/// The part of a window of `size` that `panes` look at, as x, y, width and height in whole pixels.
fn looked_at(panes: &[Pane], (w, h): (u32, u32)) -> [u32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0.0f32, 0.0f32);
    for p in panes {
        let reach = REACH + p.bend;
        // A pane's drops lie outside its own edge.
        let drops = p.drops.iter().filter(|d| d[2] > 0.0);
        let boxes = drops.map(|d| [d[0] - d[2], d[1] - d[2], d[2] * 2.0, d[2] * 2.0]).chain([p.rect]);
        for [x, y, pw, ph] in boxes {
            (x0, y0) = (x0.min(x - reach), y0.min(y - reach));
            (x1, y1) = (x1.max(x + pw + reach), y1.max(y + ph + reach));
        }
    }
    let (x0, y0) = ((x0.max(0.0) as u32).min(w), (y0.max(0.0) as u32).min(h));
    let (x1, y1) = ((x1.max(0.0).ceil() as u32).min(w), (y1.max(0.0).ceil() as u32).min(h));
    [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

/// `part` of the window, in the pixels of a picture halved `times` and of `size`, a few more taken on each side.
fn halved([x, y, w, h]: [u32; 4], times: u32, size: (u32, u32)) -> [u32; 4] {
    let (x0, y0) = ((x >> times).saturating_sub(2), (y >> times).saturating_sub(2));
    let (x1, y1) = ((((x + w) >> times) + 3).min(size.0), (((y + h) >> times) + 3).min(size.1));
    [x0.min(size.0), y0.min(size.1), x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

#[derive(Debug)]
pub(crate) struct Glass {
    format: wgpu::TextureFormat,
    looked: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    copy: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    panes: wgpu::RenderPipeline,
    /// Lays a smaller picture over the scene, stretched to the scene's size.
    stretch: wgpu::RenderPipeline,
    /// The picture the music's pictures are drawn into when drawn smaller, and its size.
    small: Option<((u32, u32), Sheet)>,
    instances: wgpu::Buffer,
    behind: Option<Behind>,
    /// Since when no frame had a pane: the pictures are kept a while, as glass comes and goes with a page's sheets.
    unused: Option<std::time::Instant>,
    /// Bind groups made since the renderer last counted them.
    pub(crate) bound: u32,
}

/// How long the pictures behind glass are kept with no pane: making them again is four pictures the size of the
/// screen, a stall of a frame or more on a phone.
const KEPT: std::time::Duration = std::time::Duration::from_secs(20);

impl Glass {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        shapes: &wgpu::BindGroupLayout,
        cache: Option<&wgpu::PipelineCache>,
    ) -> Self {
        let looked = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let blur = device.create_shader_module(wgpu::include_wgsl!("blur.wgsl"));
        let whole = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&looked)],
            immediate_size: 0,
        });
        let over = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(shapes), Some(&looked)],
            immediate_size: 0,
        });
        let make = |layout: &wgpu::PipelineLayout,
                    shader: &wgpu::ShaderModule,
                    fragment: &str,
                    buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                    blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        let pane = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let per_pane = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Pane>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &PANE_ATTRIBUTES,
        })];
        Self {
            format,
            copy: make(&whole, &blur, "copy", &[], None),
            down: make(&whole, &blur, "down", &[], None),
            up: make(&whole, &blur, "up", &[], None),
            panes: make(&over, &pane, "fs", &per_pane, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            stretch: make(&whole, &blur, "copy", &[], Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)),
            small: None,
            instances: crate::render::instance_buffer(device, 16 * size_of::<Pane>()),
            looked,
            sampler,
            behind: None,
            unused: None,
            bound: 0,
        }
    }

    fn sheet(&mut self, device: &wgpu::Device, width: u32, height: u32) -> Sheet {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        self.bound += 1;
        let seen = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.looked,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        Sheet { texture, view, seen }
    }

    /// Makes ready for a frame with panes: the pictures at the window's size, the panes sent to the GPU. A screen
    /// that can be copied from (`on_screen`) is drawn on as it is; otherwise returns the picture to draw the frame into.
    pub(crate) fn begin(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        panes: &[Pane],
        on_screen: bool,
    ) -> Option<wgpu::TextureView> {
        self.unused = None;
        if self.behind.as_ref().is_none_or(|b| b.size != size) {
            let scene = self.sheet(device, size.0, size.1);
            let halved = (1..=HALVES).map(|n| self.sheet(device, size.0 >> n, size.1 >> n)).collect();
            let clear = self.sheet(device, size.0, size.1);
            self.behind = Some(Behind { size, scene, clear, halved });
        }
        crate::render::upload(device, queue, &mut self.instances, bytemuck::cast_slice(panes));
        if on_screen {
            return None;
        }
        self.behind.as_ref().map(|b| b.scene.view.clone())
    }

    /// A picture of `size` to draw the music's pictures into, kept from frame to frame.
    pub(crate) fn small(&mut self, device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
        match &self.small {
            Some((had, sheet)) if *had == size => sheet.view.clone(),
            _ => {
                let sheet = self.sheet(device, size.0, size.1);
                let view = sheet.view.clone();
                self.small = Some((size, sheet));
                view
            }
        }
    }

    /// Lays the small picture over the part `within` of the scene, as x, y, width and height in pixels.
    pub(crate) fn stretch(&self, pass: &mut wgpu::RenderPass<'_>, [x, y, w, h]: [u32; 4], size: (u32, u32)) {
        let Some((_, small)) = &self.small else { return };
        if w == 0 || h == 0 {
            return;
        }
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&self.stretch);
        pass.set_bind_group(0, &small.seen, &[]);
        pass.draw(0..3, 0..1);
        pass.set_scissor_rect(0, 0, size.0, size.1);
    }

    /// Lets go of the small picture, when no frame draws into it.
    pub(crate) fn unshrink(&mut self) {
        self.small = None;
    }

    /// Lets go of the pictures once frames have gone without a pane for a while.
    pub(crate) fn rest(&mut self) {
        if self.unused.get_or_insert_with(std::time::Instant::now).elapsed() >= KEPT {
            self.behind = None;
        }
    }

    /// Fills the part `within` of `to` (all of it when none is given) with what `of` shows there.
    fn fill(
        encoder: &mut wgpu::CommandEncoder,
        to: &wgpu::TextureView,
        with: &wgpu::RenderPipeline,
        of: &Sheet,
        within: Option<[u32; 4]>,
        timed: Option<(&Timing, Kind)>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: to,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timed.and_then(|(t, kind)| t.pass(kind)),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some([x, y, w, h]) = within {
            if w == 0 || h == 0 {
                return;
            }
            pass.set_scissor_rect(x, y, w, h);
        }
        pass.set_pipeline(with);
        pass.set_bind_group(0, &of.seen, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Blurs the scene as drawn so far, between two passes over it; for clear panes it is only copied. Only the
    /// part `panes` look at is worked on: a bar of glass at the foot of the page costs a bar's worth, not a page's.
    pub(crate) fn blur(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        panes: &[Pane],
        clear: bool,
        timing: Option<&Timing>,
        screen: Option<&wgpu::Texture>,
    ) {
        let timed = timing.map(|t| (t, Kind::Frost));
        let Some(b) = &self.behind else { return };
        let seen = looked_at(panes, b.size);
        if let Some(screen) = screen {
            Self::copy_in(encoder, screen, b, seen);
        }
        if clear {
            return Self::fill(encoder, &b.clear.view, &self.copy, &b.scene, Some(seen), timed);
        }
        let part = |n: usize| Some(halved(seen, n as u32 + 1, (b.size.0 >> (n + 1), b.size.1 >> (n + 1))));
        let mut from = &b.scene;
        for (n, to) in b.halved.iter().enumerate() {
            Self::fill(encoder, &to.view, &self.down, from, part(n), timed);
            from = to;
        }
        for n in (SEEN..HALVES - 1).rev() {
            Self::fill(encoder, &b.halved[n].view, &self.up, &b.halved[n + 1], part(n), timed);
        }
    }

    /// Copies the part of the screen that is looked at into the scene's own picture, with the texels the first
    /// halving samples round its edge: a copy is no bind group made anew for each frame's screen, as a look at it is.
    fn copy_in(encoder: &mut wgpu::CommandEncoder, screen: &wgpu::Texture, b: &Behind, [x, y, w, h]: [u32; 4]) {
        let (x0, y0) = (x.saturating_sub(MARGIN), y.saturating_sub(MARGIN));
        let (x1, y1) = ((x + w + MARGIN).min(b.size.0), (y + h + MARGIN).min(b.size.1));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo { origin: wgpu::Origin3d { x: x0, y: y0, z: 0 }, ..screen.as_image_copy() },
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x: x0, y: y0, z: 0 },
                ..b.scene.texture.as_image_copy()
            },
            wgpu::Extent3d { width: x1 - x0, height: y1 - y0, depth_or_array_layers: 1 },
        );
    }

    /// Draws `panes` of those sent, in a pass over the scene.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, panes: std::ops::Range<u32>, clear: bool) {
        let Some(b) = &self.behind else { return };
        pass.set_pipeline(&self.panes);
        pass.set_bind_group(1, if clear { &b.clear.seen } else { &b.halved[SEEN].seen }, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..4, panes);
    }

    /// Copies the finished scene to the screen.
    pub(crate) fn show(&self, encoder: &mut wgpu::CommandEncoder, screen: &wgpu::TextureView, timing: Option<&Timing>) {
        if let Some(b) = &self.behind {
            Self::fill(encoder, screen, &self.copy, &b.scene, None, timing.map(|t| (t, Kind::Copy)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(rect: [f32; 4]) -> Pane {
        Pane { rect, radius: 20.0, there: 1.0, bend: 16.0, curve: 10.0, tint: 0, shade: 0, drops: [[0.0; 4]; 2] }
    }

    #[test]
    fn a_bar_of_glass_is_blurred_as_a_bar() {
        let seen = looked_at(&[pane([100.0, 1800.0, 800.0, 120.0])], (1080, 2400));
        assert_eq!(seen, [44, 1744, 912, 232]);
        // Halved, it still covers what the pane looks at, and stays within the picture.
        let [x, y, w, h] = halved(seen, 2, (270, 600));
        assert!(x * 4 <= 44 && (x + w) * 4 >= 44 + 912 && y * 4 <= 1744 && (y + h) * 4 >= 1744 + 232);
        assert!(x + w <= 270 && y + h <= 600);
    }

    #[test]
    fn glass_at_the_edge_stays_on_the_page() {
        assert_eq!(looked_at(&[pane([-30.0, 2300.0, 1200.0, 200.0])], (1080, 2400)), [0, 2244, 1080, 156]);
        assert_eq!(looked_at(&[], (1080, 2400))[2..], [0, 0]);
    }
}
