//! Any text through the controller mapping parser and the MIDI and layer notations it reads.
#![no_main]

use djsugar_controllers::{format, mapping::Mapping};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let _ = Mapping::parse(text, std::path::Path::new("/nonexistent"));
    let _ = format::Midi::parse(text);
    let _ = format::parse_layer(text);
    let _ = format::split_control(text);
});
