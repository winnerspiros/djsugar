//! Any bytes through the audio decoders, the container named by the first byte.
#![no_main]

use libfuzzer_sys::fuzz_target;

const KINDS: [&str; 7] = ["flac", "mp3", "ogg", "opus", "wav", "m4a", "aiff"];

fuzz_target!(|data: &[u8]| {
    let Some((&kind, rest)) = data.split_first() else { return };
    let _ = sugar_decode::bytes(rest.to_vec(), KINDS[usize::from(kind) % KINDS.len()]);
});
