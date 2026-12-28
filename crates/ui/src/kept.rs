//! The GPU's compiled shaders, kept from one run to the next: a phone's driver takes over a tenth of a second
//! to compile them, and none to take back what it compiled before.

use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Kept {
    cache: Option<wgpu::PipelineCache>,
    file: Option<PathBuf>,
    had: usize,
}

impl Kept {
    /// Opens what was kept in `dir` for this GPU, or starts empty. A GPU that keeps nothing gets nothing.
    pub fn open(device: &wgpu::Device, info: &wgpu::AdapterInfo, dir: Option<&Path>) -> Self {
        let file = dir.zip(wgpu::util::pipeline_cache_key(info)).map(|(d, key)| d.join(key));
        if file.is_none() || !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return Self { cache: None, file: None, had: 0 };
        }
        let data = file.as_ref().and_then(|f| std::fs::read(f).ok());
        let had = data.as_ref().map_or(0, Vec::len);
        let desc = wgpu::PipelineCacheDescriptor { label: None, data: data.as_deref(), fallback: true };
        // SAFETY: the data is what this GPU's driver gave on an earlier run, read from the app's own folder;
        // wgpu checks its header against the driver before handing it over, and starts empty if it differs.
        #[allow(unsafe_code, reason = "wgpu marks a pipeline cache made from stored data unsafe")]
        let cache = unsafe { device.create_pipeline_cache(&desc) };
        Self { cache: Some(cache), file, had }
    }

    pub fn cache(&self) -> Option<&wgpu::PipelineCache> {
        self.cache.as_ref()
    }

    /// Writes the compiled shaders out, when there are more of them than were read.
    pub fn keep(&self) {
        let (Some(cache), Some(file)) = (&self.cache, &self.file) else { return };
        let Some(data) = cache.get_data().filter(|d| d.len() != self.had) else { return };
        let fresh = file.with_extension("new");
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&fresh, &data).is_ok() {
            let _ = std::fs::rename(&fresh, file);
        }
    }
}
