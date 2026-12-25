#[cfg(not(any(feature = "blade", feature = "wgpu")))]
compile_error!("sugar-ui draws with Blade (the default feature) or wgpu: one of them is needed");

mod behind;
#[cfg(feature = "blade")]
mod blade;
#[cfg(not(feature = "blade"))]
mod film;
mod frame;
#[cfg(not(feature = "blade"))]
mod glass;
pub mod hdr;
#[cfg(not(feature = "blade"))]
mod kept;
pub mod look;
mod paint;
mod pictures;
mod raster;
#[cfg(not(feature = "blade"))]
mod render;
mod scenes;
mod text;
#[cfg(not(feature = "blade"))]
mod timing;
mod wave;

#[cfg(feature = "blade")]
pub use blade::{Early, Renderer, RendererError};
pub use frame::{GpuWork, Pixels, Spent, Work};
pub use paint::{
    Change, Glyph, HardwareFrame, Painter, Pane, Pic, Quad, Style, VideoFrame, mark_in_place_at, rgb, rgba,
    takes_hardware_frames,
};
pub use pictures::{BIG, CELL, Pictures};
#[cfg(not(feature = "blade"))]
pub use render::{Early, Renderer, RendererError};
pub use text::{Fonts, Rows, Spare, Weight, balanced, has_letter, slide};
pub use wave::Wave;
