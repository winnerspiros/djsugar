//! Any text through the studio project loader, and a loaded project back out and in again.
#![no_main]

use djsugar_studio::project::Project;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    if let Ok(project) = Project::from_json(text) {
        let _ = Project::from_json(&project.to_json());
    }
});
