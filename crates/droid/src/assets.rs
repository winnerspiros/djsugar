//! Files packed in the APK (`AAssetManager`).

use std::ffi::{CStr, CString};
use std::ptr::NonNull;

use crate::sys;

/// The package's assets; the manager lives as long as the process.
#[derive(Debug, Clone, Copy)]
pub struct AssetManager(pub(crate) NonNull<sys::AAssetManager>);

// SAFETY: AAssetManager is safe to use from any thread.
unsafe impl Send for AssetManager {}
// SAFETY: as above.
unsafe impl Sync for AssetManager {}

/// One asset, read as a stream.
#[derive(Debug)]
pub struct Asset(NonNull<sys::AAsset>);

/// The names of the files in one asset folder.
#[derive(Debug)]
pub struct AssetDir(NonNull<sys::AAssetDir>);

impl AssetManager {
    pub fn open(&self, name: &CStr) -> Option<Asset> {
        // SAFETY: a live manager and a terminated name; the asset is owned by the value returned.
        NonNull::new(unsafe { sys::AAssetManager_open(self.0.as_ptr(), name.as_ptr(), sys::AASSET_MODE_STREAMING) })
            .map(Asset)
    }

    pub fn open_dir(&self, name: &CStr) -> Option<AssetDir> {
        // SAFETY: as above.
        NonNull::new(unsafe { sys::AAssetManager_openDir(self.0.as_ptr(), name.as_ptr()) }).map(AssetDir)
    }
}

impl Asset {
    pub fn length(&self) -> usize {
        // SAFETY: a live asset.
        usize::try_from(unsafe { sys::AAsset_getLength64(self.0.as_ptr()) }).unwrap_or(0)
    }
}

impl std::io::Read for Asset {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // SAFETY: at most `buf.len()` bytes into `buf`.
        let n = unsafe { sys::AAsset_read(self.0.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
        usize::try_from(n).map_err(|_| std::io::Error::other("the asset could not be read"))
    }
}

impl Drop for Asset {
    fn drop(&mut self) {
        // SAFETY: owned, closed once.
        unsafe { sys::AAsset_close(self.0.as_ptr()) };
    }
}

impl Iterator for AssetDir {
    type Item = CString;

    fn next(&mut self) -> Option<CString> {
        // SAFETY: a live folder; the name is its own until the next call, so it is copied.
        let name = unsafe { sys::AAssetDir_getNextFileName(self.0.as_ptr()) };
        // SAFETY: a terminated name when not null.
        (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_owned())
    }
}

impl Drop for AssetDir {
    fn drop(&mut self) {
        // SAFETY: owned, closed once.
        unsafe { sys::AAssetDir_close(self.0.as_ptr()) };
    }
}
