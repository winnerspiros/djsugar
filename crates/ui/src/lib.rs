#[cfg(not(any(feature = "blade", feature = "wgpu")))]
compile_error!("sugar-ui draws with Blade (the default feature) or wgpu: one of them is needed");

mod behind;
#[cfg(feature = "blade")]
mod blade;
#[cfg(feature = "wgpu")]
mod film;
mod frame;
#[cfg(feature = "wgpu")]
mod glass;
#[cfg(feature = "wgpu")]
mod glow;
pub mod hdr;
mod inks;
#[cfg(feature = "wgpu")]
mod kept;
mod light;
pub mod look;
mod paint;
mod pick;
mod pictures;
mod raster;
#[cfg(feature = "wgpu")]
mod render;
mod scenes;
mod text;
#[cfg(feature = "wgpu")]
mod timing;
mod wave;

pub use frame::{GpuWork, Pixels, Spent, Work};
pub use inks::{Black, Inks};
pub use light::{Tier, Tiers};
#[cfg(target_os = "windows")]
pub use paint::adapter_luid;
pub use paint::{
    Change, Glyph, HardwareFrame, Painter, Pane, Pic, Quad, Style, VJ_ALONE, VJ_BARS, VJ_DIAGONAL, VJ_FADE, VJ_LUMA,
    VJ_PIP, VJ_RADIAL, VJ_SCREEN, VJ_SPLIT, VJ_WIPE, VideoFrame, Vj, mark_in_place_at, rgb, rgba,
    takes_hardware_frames,
};
pub use pick::{BACKENDS, Backend, Early, Renderer, RendererError, SYNCS, Vsync};
pub use pictures::{BIG, CELL, Pictures};
pub use text::{Fonts, Rows, Spare, Weight, balanced, has_letter, slide};
pub use wave::Wave;
