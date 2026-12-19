//! What Prepare, the automix and related songs know about songs: each song's map (sections, singing, places to
//! mix, loops), the chemistry between two songs, and sets built from them. No drawing here.

pub mod chem;
pub mod map;
pub mod set;

pub use chem::{Chem, Curve, Join, Style, Traits};
pub use djsugar_engine::songmap::SongMap;
pub use set::{Set, Sets};

/// The engine's key for a key the library holds.
pub fn key_of(k: sugar_analysis::Key) -> djsugar_engine::key::Key {
    djsugar_engine::key::Key { tonic: k.tonic, minor: k.minor }
}
