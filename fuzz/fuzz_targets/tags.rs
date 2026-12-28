//! Any bytes through lofty's probe and the fields the track info panel reads.
#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use lofty::prelude::*;

fuzz_target!(|data: &[u8]| {
    let Ok(probe) = lofty::probe::Probe::new(Cursor::new(data)).guess_file_type() else { return };
    let Ok(file) = probe.read() else { return };
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        let _ = djsugar_engine::tags::fields_of(tag);
    }
});
