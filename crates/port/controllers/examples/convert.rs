//! Converts controller mappings in bulk, as `cargo xtask controllers` runs it:
//! `convert to-djscon <XML mapping, folder or zip>... <out>` or `convert to-xml <.djscon>... <out>`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use djsugar_controllers::djscon;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(how), Some((out, inputs))) = (args.first(), args.get(1..).and_then(<[String]>::split_last)) else {
        eprintln!("usage: convert to-djscon|to-xml <input>... <out folder>");
        return ExitCode::FAILURE;
    };
    let (out, library) = (PathBuf::from(out), djsugar_controllers::default_mappings_dir().unwrap_or_default());
    let mut taken: djscon::Taken = Vec::new();
    for input in inputs.iter().map(Path::new) {
        match how.as_str() {
            "to-djscon" => taken.extend(djscon::take_in(input, &out, &library)),
            "to-xml" => taken.push((input.display().to_string(), to_xml(input, &out))),
            _ => {
                eprintln!("{how}: to-djscon or to-xml");
                return ExitCode::FAILURE;
            }
        }
    }
    let failed = taken.iter().filter(|(_, r)| r.is_err()).count();
    for (name, r) in &taken {
        match r {
            Ok(p) => println!("{name} -> {}", p.display()),
            Err(why) => println!("{name}: not converted: {why}"),
        }
    }
    println!("{} converted, {failed} not", taken.len() - failed);
    if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn to_xml(input: &Path, out: &Path) -> Result<PathBuf, djscon::Why> {
    let m = djsugar_controllers::Mapping::load(input).map_err(djscon::Why)?;
    let stem = djscon::file_stem(&input.to_string_lossy());
    let to = out.join(format!("{stem}.zip"));
    std::fs::create_dir_all(out).map_err(|e| djscon::Why(e.to_string()))?;
    std::fs::write(&to, djscon::export_xml(&m, &stem)?).map_err(|e| djscon::Why(e.to_string()))?;
    Ok(to)
}
