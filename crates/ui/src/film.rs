//! The videos on the GPU. Each new picture is turned to colours once, and its haze for the blurred ground made
//! once at an eighth of its size, so that a frame of the screen only reads them: a video brings 24 to 30
//! pictures a second, the screen draws up to 120 frames.

use crate::VideoFrame;
use crate::timing::Timing;

/// How many times smaller each way the haze is than the picture, as `HAZE` in film.wgsl.
const HAZE: u32 = 8;
const COLOURS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// What a video's picture is drawn from: its planes as decoded, its colours, and its haze, a layer each for the
/// two videos that can be shown at once.
#[derive(Debug)]
struct Sheets {
    luma: wgpu::Texture,
    chroma: wgpu::Texture,
    /// 10-bit pictures' planes, each 16-bit word as two bytes of a texel (`Rg8Unorm` for brightness, `Rgba8Unorm`
    /// for the two colours), read back to its word exactly in film.wgsl: any GPU takes these, where `R16Unorm`
    /// needs a feature phones may lack. A texel in size until a 10-bit picture comes.
    luma16: wgpu::Texture,
    chroma16: wgpu::Texture,
    deep: bool,
    colours: wgpu::Texture,
    haze: wgpu::Texture,
    /// For turning the planes to colours, and for making the haze of the colours.
    turn: wgpu::BindGroup,
    blur: wgpu::BindGroup,
    size: (u32, u32),
}

#[derive(Debug)]
pub(crate) struct Film {
    turn_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    convert: wgpu::RenderPipeline,
    haze: wgpu::RenderPipeline,
    pub(crate) sampler: wgpu::Sampler,
    /// Each layer's picture size and kind, then its black bars, as film.wgsl reads them; pic.wgsl reads the bars too.
    pub(crate) sizes: wgpu::Buffer,
    sheets: Sheets,
    /// The layers whose new picture is copied in but not yet turned to colours and haze.
    due: [bool; 2],
}

fn texture(device: &wgpu::Device, (w, h): (u32, u32), format: wgpu::TextureFormat, drawn: bool) -> wgpu::Texture {
    let usage = if drawn { wgpu::TextureUsages::RENDER_ATTACHMENT } else { wgpu::TextureUsages::COPY_DST };
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 2 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

pub(crate) fn array(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

fn layer(texture: &wgpu::Texture, layer: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2),
        base_array_layer: layer,
        array_layer_count: Some(1),
        ..Default::default()
    })
}

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None }
}

fn planes(filterable: bool) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable },
        view_dimension: wgpu::TextureViewDimension::D2Array,
        multisampled: false,
    }
}

const SIZES: wgpu::BindingType = wgpu::BindingType::Buffer {
    ty: wgpu::BufferBindingType::Uniform,
    has_dynamic_offset: false,
    min_binding_size: None,
};

/// What film.wgsl is told of a picture besides its size: 0 for 8-bit video as phones have always shown it (the
/// shader's first path, untouched); else bits: 1 always, 2 the 10 bits low in the word, 4 BT.2020, 8 PQ, 16 HLG,
/// 32 two bytes a sample.
fn kind(f: &VideoFrame) -> f32 {
    use crate::hdr::Transfer;
    let c = f.colours;
    if f.sample != 2 && !c.wide && c.transfer == Transfer::Sdr {
        return 0.0;
    }
    let deep = f.sample == 2;
    let transfer = match c.transfer {
        Transfer::Sdr => 0,
        Transfer::Pq => 8,
        Transfer::Hlg => 16,
    };
    (1 | u32::from(deep && f.low) << 1 | u32::from(c.wide) << 2 | transfer | u32::from(deep) << 5) as f32
}

impl Film {
    pub(crate) fn new(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Self {
        let turn_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(0, planes(false)),
                entry(1, planes(false)),
                entry(4, SIZES),
                entry(5, planes(false)),
                entry(6, planes(false)),
            ],
        });
        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(2, planes(true)),
                entry(3, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                entry(4, SIZES),
            ],
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("film.wgsl"));
        let make = |layout: &wgpu::BindGroupLayout, fs: &str| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(COLOURS.into())],
                }),
                multiview_mask: None,
                cache,
            })
        };
        let convert = make(&turn_layout, "convert");
        let haze = make(&blur_layout, "haze");
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sizes = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sheets = Self::sheets(device, &turn_layout, &blur_layout, &sampler, &sizes, (HAZE, HAZE), false);
        Self { turn_layout, blur_layout, convert, haze, sampler, sizes, sheets, due: [false; 2] }
    }

    fn sheets(
        device: &wgpu::Device,
        turn_layout: &wgpu::BindGroupLayout,
        blur_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        sizes: &wgpu::Buffer,
        (w, h): (u32, u32),
        deep: bool,
    ) -> Sheets {
        let luma = texture(device, (w, h), wgpu::TextureFormat::R8Unorm, false);
        let chroma = texture(device, (w.div_ceil(2), h.div_ceil(2)), wgpu::TextureFormat::Rg8Unorm, false);
        let (dw, dh) = if deep { (w, h) } else { (1, 1) };
        let luma16 = texture(device, (dw, dh), wgpu::TextureFormat::Rg8Unorm, false);
        let chroma16 = texture(device, (dw.div_ceil(2), dh.div_ceil(2)), wgpu::TextureFormat::Rgba8Unorm, false);
        let colours = texture(device, (w, h), COLOURS, true);
        let haze = texture(device, (w / HAZE, h / HAZE), COLOURS, true);
        let [l, c, k, l16, c16] = [&luma, &chroma, &colours, &luma16, &chroma16].map(array);
        let view = |b, v| wgpu::BindGroupEntry { binding: b, resource: wgpu::BindingResource::TextureView(v) };
        let sizes = wgpu::BindGroupEntry { binding: 4, resource: sizes.as_entire_binding() };
        let turn = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: turn_layout,
            entries: &[view(0, &l), view(1, &c), sizes.clone(), view(5, &l16), view(6, &c16)],
        });
        let blur = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: blur_layout,
            entries: &[
                view(2, &k),
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(sampler) },
                sizes,
            ],
        });
        Sheets { luma, chroma, luma16, chroma16, deep, colours, haze, turn, blur, size: (w, h) }
    }

    /// The videos' colours and their hazes, as the shapes read them.
    pub(crate) fn views(&self) -> [wgpu::TextureView; 2] {
        [array(&self.sheets.colours), array(&self.sheets.haze)]
    }

    /// Copies in the pictures of video new since the last, first making room when one would not fit; true when
    /// the textures were made anew, so that what reads them is bound afresh.
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        videos: &mut [Option<VideoFrame>; 2],
    ) -> bool {
        let (w, h) = videos.iter().flatten().fold((0, 0), |(w, h), f| (w.max(f.width), h.max(f.height)));
        let deeper = !self.sheets.deep && videos.iter().flatten().any(|f| f.sample == 2);
        let grown = w > self.sheets.size.0 || h > self.sheets.size.1 || deeper;
        // With no video the pictures shrink to a texel's worth: a 4K one's are over 100 MB.
        let gone = w == 0 && self.sheets.size != (HAZE, HAZE);
        if grown || gone {
            // A multiple of the haze's own texel, so that the two map onto each other exactly.
            let size = (w.next_multiple_of(64).max(HAZE), h.next_multiple_of(64).max(HAZE));
            let deep = !gone && (self.sheets.deep || deeper);
            let (t, b, s) = (&self.turn_layout, &self.blur_layout, &self.sampler);
            self.sheets = Self::sheets(device, t, b, s, &self.sizes, size, deep);
            videos.iter_mut().flatten().for_each(|f| f.fresh = true);
        }
        for (layer, f) in videos.iter_mut().enumerate() {
            let Some(f) = f.as_mut().filter(|f| f.fresh) else { continue };
            f.fresh = false;
            self.due[layer] = true;
            let at = wgpu::Origin3d { x: 0, y: 0, z: layer as u32 };
            let deep = f.sample == 2;
            let (luma, chroma) = if deep {
                (&self.sheets.luma16, &self.sheets.chroma16)
            } else {
                (&self.sheets.luma, &self.sheets.chroma)
            };
            for (texture, bytes, stride, size) in [
                (luma, &f.luma, f.luma_stride, (f.width, f.height)),
                (chroma, &f.chroma, f.chroma_stride, (f.width.div_ceil(2), f.height.div_ceil(2))),
            ] {
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: at, aspect: wgpu::TextureAspect::All },
                    bytes,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: None },
                    wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                );
            }
            let size = [f.width as f32, f.height as f32, kind(f), f.colours.peak_nits()];
            queue.write_buffer(&self.sizes, layer as u64 * 16, bytemuck::cast_slice(&size));
            queue.write_buffer(&self.sizes, (2 + layer as u64) * 16, bytemuck::cast_slice(&f.bars));
        }
        grown || gone
    }

    /// Bytes of its pictures on the GPU.
    pub(crate) fn bytes(&self) -> u64 {
        let s = &self.sheets;
        [&s.luma, &s.chroma, &s.luma16, &s.chroma16, &s.colours, &s.haze].into_iter().map(crate::render::bytes).sum()
    }

    /// Turns the new pictures to colours and makes their hazes: two passes for each, none when no picture is new.
    pub(crate) fn develop(&mut self, encoder: &mut wgpu::CommandEncoder, timing: Option<&Timing>) -> u32 {
        let mut passes = 0;
        for l in 0..2u32 {
            if !std::mem::take(&mut self.due[l as usize]) {
                continue;
            }
            for (pipeline, bind, onto) in [
                (&self.convert, &self.sheets.turn, &self.sheets.colours),
                (&self.haze, &self.sheets.blur, &self.sheets.haze),
            ] {
                let view = layer(onto, l);
                let mut pass = crate::render::open(encoder, &view, wgpu::LoadOp::Clear(wgpu::Color::BLACK), timing);
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, l..l + 1);
                passes += 1;
            }
        }
        passes
    }

    /// The room the pictures have, as decoded.
    pub(crate) fn size(&self) -> (u32, u32) {
        self.sheets.size
    }

    #[cfg(test)]
    pub(crate) fn haze_size(&self) -> (u32, u32) {
        (self.sheets.haze.width(), self.sheets.haze.height())
    }
}
