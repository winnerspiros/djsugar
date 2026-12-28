//! The helper process DJ Sugar runs each audio plugin in (`src/helper.rs`). Phones host no plugins: there it
//! does nothing.

#[cfg(not(target_os = "android"))]
include!("../helper.rs");

#[cfg(target_os = "android")]
fn main() {}
