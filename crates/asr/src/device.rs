//! What this machine can do, read before a model is chosen: which int8
//! instructions its cores have, how many of them are fast, and how much
//! memory there is to hold weights.

use std::fmt;

/// The int8 dot-product instructions the matrix kernels can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Int8 {
    /// Widening multiply-adds only (plain NEON, SSE): int8 still beats f32
    /// on memory, not on arithmetic.
    Basic,
    /// AVX2's `vpmaddubsw`, whose 16-bit sums saturate unless the weights
    /// keep to 7 bits.
    Avx2,
    /// Arm `sdot`/`udot`, or x86 VNNI: four int8 products per lane per step.
    Dot,
    /// Arm `smmla` (i8mm) or AVX-512 VNNI: twice that again.
    Matrix,
}

/// The machine, as far as speech recognition cares.
#[derive(Clone, Debug)]
pub struct Device {
    /// Cores worth giving work: the fast cluster on big.LITTLE phones,
    /// physical cores on desktops (SMT siblings share the same units).
    pub fast_cores: usize,
    /// All logical cores.
    pub cores: usize,
    /// Physical memory in bytes, when the system says.
    pub memory: Option<u64>,
    /// Memory free for new work right now, when the system says.
    pub available: Option<u64>,
    pub int8: Int8,
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let gib = |b: Option<u64>| b.map_or("?".into(), |b| format!("{:.1}", b as f64 / (1u64 << 30) as f64));
        write!(
            f,
            "{} of {} cores, {} GiB ({} free), int8 {:?}",
            self.fast_cores,
            self.cores,
            gib(self.memory),
            gib(self.available),
            self.int8
        )
    }
}

impl Device {
    pub fn probe() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let (memory, available) = memory();
        Device { fast_cores: fast_cores().unwrap_or(cores).clamp(1, cores), cores, memory, available, int8: int8() }
    }
}

#[cfg(target_arch = "aarch64")]
fn int8() -> Int8 {
    if std::arch::is_aarch64_feature_detected!("i8mm") {
        Int8::Matrix
    } else if std::arch::is_aarch64_feature_detected!("dotprod") {
        Int8::Dot
    } else {
        Int8::Basic
    }
}

#[cfg(target_arch = "x86_64")]
fn int8() -> Int8 {
    if std::arch::is_x86_feature_detected!("avx512vnni") && std::arch::is_x86_feature_detected!("avx512bw") {
        Int8::Matrix
    } else if std::arch::is_x86_feature_detected!("avxvnni") {
        Int8::Dot
    } else if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        Int8::Avx2
    } else {
        Int8::Basic
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
fn int8() -> Int8 {
    Int8::Basic
}

/// Cores in the fastest cluster(s), one per physical core. Phones mix big
/// and little cores; a matrix split evenly across both waits on the little
/// ones, so only cores within reach of the fastest clock count.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn fast_cores() -> Option<usize> {
    let root = std::path::Path::new("/sys/devices/system/cpu");
    let mut cpus = Vec::new();
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let name = entry.file_name();
        let Some(n) = name.to_str().and_then(|s| s.strip_prefix("cpu")).and_then(|s| s.parse::<usize>().ok()) else {
            continue;
        };
        let read = |p: &str| std::fs::read_to_string(entry.path().join(p)).ok().map(|s| s.trim().to_owned());
        let clock = read("cpufreq/cpuinfo_max_freq").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let siblings = read("topology/thread_siblings_list").unwrap_or_else(|| n.to_string());
        cpus.push((clock, siblings));
    }
    let top = cpus.iter().map(|c| c.0).max()?;
    let mut physical: Vec<&str> =
        cpus.iter().filter(|c| top == 0 || c.0 * 10 >= top * 7).map(|c| c.1.as_str()).collect();
    physical.sort_unstable();
    physical.dedup();
    (!physical.is_empty()).then_some(physical.len())
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn fast_cores() -> Option<usize> {
    // Desktop chips run SMT two ways; Apple's efficiency cores are a third
    // or so of the count and the GEMM threads simply finish late there.
    let n = std::thread::available_parallelism().ok()?.get();
    Some(if cfg!(target_os = "macos") { n.div_ceil(3) * 2 } else { n.div_ceil(2) })
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn memory() -> (Option<u64>, Option<u64>) {
    let Ok(info) = std::fs::read_to_string("/proc/meminfo") else { return (None, None) };
    let field = |key: &str| {
        info.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .map(|kb| kb * 1024)
    };
    (field("MemTotal:"), field("MemAvailable:"))
}

#[cfg(target_os = "macos")]
fn memory() -> (Option<u64>, Option<u64>) {
    let total = std::process::Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse().ok());
    (total, None)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
fn memory() -> (Option<u64>, Option<u64>) {
    (None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_something_sane() {
        let d = Device::probe();
        assert!(d.fast_cores >= 1 && d.fast_cores <= d.cores);
        if let (Some(m), Some(a)) = (d.memory, d.available) {
            assert!(a <= m);
        }
    }
}
