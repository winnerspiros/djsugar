//! The audio drivers each system offers, the one the settings picked, and the cpal host it opens through.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// A way to the sound card, as the settings name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    /// The system's best that opens: on Android as the Low latency switch says, elsewhere the system's own.
    Auto,
    /// The device to ourselves: AAudio exclusive (MMAP) on Android, WASAPI exclusive on Windows, Core Audio
    /// hog mode on macOS.
    Exclusive,
    /// Shared but at the system's least period: AAudio low latency on Android, IAudioClient3 on Windows.
    LowLatency,
    /// Android: AAudio's ordinary path, through the phone's sound effects and equaliser.
    PhoneEffects,
    /// A desktop sound system, by cpal's name for it.
    Host(cpal::HostId),
}

/// The drivers this build offers, with their names in the settings; the first is Auto.
#[cfg(target_os = "android")]
pub const DRIVERS: &[(Driver, &str)] = &[
    (Driver::Auto, "Auto"),
    (Driver::Exclusive, "AAudio exclusive (MMAP)"),
    (Driver::LowLatency, "AAudio low latency"),
    (Driver::PhoneEffects, "AAudio with sound effects"),
    (Driver::Host(cpal::HostId::AAudio), "AAudio (cpal)"),
];
#[cfg(all(target_os = "linux", not(feature = "pipewire")))]
pub const DRIVERS: &[(Driver, &str)] = &[
    (Driver::Auto, "Auto"),
    (Driver::Host(cpal::HostId::Alsa), "ALSA"),
    (Driver::Host(cpal::HostId::Jack), "JACK"),
    (Driver::Host(cpal::HostId::PulseAudio), "PulseAudio"),
];
#[cfg(all(target_os = "linux", feature = "pipewire"))]
pub const DRIVERS: &[(Driver, &str)] = &[
    (Driver::Auto, "Auto"),
    (Driver::Host(cpal::HostId::Alsa), "ALSA"),
    (Driver::Host(cpal::HostId::PipeWire), "PipeWire"),
    (Driver::Host(cpal::HostId::Jack), "JACK"),
    (Driver::Host(cpal::HostId::PulseAudio), "PulseAudio"),
];
#[cfg(all(windows, not(feature = "asio")))]
pub const DRIVERS: &[(Driver, &str)] = &[
    (Driver::Auto, "Auto"),
    (Driver::Exclusive, "WASAPI exclusive (event-driven)"),
    (Driver::LowLatency, "WASAPI low latency (IAudioClient3)"),
    (Driver::Host(cpal::HostId::Wasapi), "WASAPI"),
];
#[cfg(all(windows, feature = "asio"))]
pub const DRIVERS: &[(Driver, &str)] = &[
    (Driver::Auto, "Auto"),
    (Driver::Exclusive, "WASAPI exclusive (event-driven)"),
    (Driver::LowLatency, "WASAPI low latency (IAudioClient3)"),
    (Driver::Host(cpal::HostId::Wasapi), "WASAPI"),
    (Driver::Host(cpal::HostId::Asio), "ASIO"),
];
#[cfg(target_os = "macos")]
pub const DRIVERS: &[(Driver, &str)] = &[
    (Driver::Auto, "Auto"),
    (Driver::Exclusive, "Core Audio hog mode (exclusive)"),
    (Driver::Host(cpal::HostId::CoreAudio), "Core Audio"),
];
#[cfg(all(target_vendor = "apple", not(target_os = "macos")))]
pub const DRIVERS: &[(Driver, &str)] = &[(Driver::Auto, "Auto"), (Driver::Host(cpal::HostId::CoreAudio), "Core Audio")];
#[cfg(not(any(target_os = "android", target_os = "linux", windows, target_vendor = "apple")))]
pub const DRIVERS: &[(Driver, &str)] = &[(Driver::Auto, "Auto")];

/// The picked driver's place in [`DRIVERS`].
static PICKED: AtomicUsize = AtomicUsize::new(0);
/// The picked driver would not open, so Auto is used until the next start.
static FELL_BACK: AtomicBool = AtomicBool::new(false);

/// Picks the driver at `place` in [`DRIVERS`]; a place past them is Auto. Read as the outputs open.
pub fn set_driver(place: usize) {
    PICKED.store(place, Ordering::Relaxed);
    FELL_BACK.store(false, Ordering::Relaxed);
}

/// The driver to open with now.
pub(crate) fn driver() -> Driver {
    if FELL_BACK.load(Ordering::Relaxed) {
        return Driver::Auto;
    }
    DRIVERS.get(PICKED.load(Ordering::Relaxed)).map_or(Driver::Auto, |d| d.0)
}

/// The driver's name in the settings.
pub(crate) fn name(d: Driver) -> &'static str {
    DRIVERS.iter().find(|x| x.0 == d).map_or("Auto", |x| x.1)
}

/// Leaves a picked driver that would not open for Auto, saying why; false when Auto is already in use.
pub(crate) fn fall_back(why: &str) -> bool {
    let d = driver();
    if d == Driver::Auto {
        return false;
    }
    crate::note(&format!("audio output: {} would not open ({why}); Auto instead", name(d)));
    FELL_BACK.store(true, Ordering::Relaxed);
    true
}

/// Whether the driver at `place` in [`DRIVERS`] can run here: our own drivers always may (a refusal falls back
/// to Auto), a cpal host only when its sound system is running (JACK's server, PulseAudio's socket).
pub fn driver_present(place: usize) -> bool {
    static RUNNING: std::sync::OnceLock<Vec<cpal::HostId>> = std::sync::OnceLock::new();
    match DRIVERS.get(place).map(|d| d.0) {
        Some(Driver::Host(id)) => RUNNING.get_or_init(cpal::available_hosts).contains(&id),
        Some(_) => true,
        None => false,
    }
}

/// The sound systems running on this machine, by name, for the log.
pub(crate) fn present() -> String {
    cpal::available_hosts().iter().map(|h| h.name()).collect::<Vec<_>>().join(", ")
}

/// The cpal host devices are listed and opened through: the picked one if it is running, else Auto's.
pub(crate) fn host() -> cpal::Host {
    if let Driver::Host(id) = driver() {
        if let Ok(h) = cpal::host_from_id(id) {
            return h;
        }
    }
    auto_host()
}

/// Auto's host: ALSA on Linux, as before PulseAudio and JACK were offered (they are picked by name), else the
/// system's own.
fn auto_host() -> cpal::Host {
    #[cfg(target_os = "linux")]
    if let Ok(h) = cpal::host_from_id(cpal::HostId::Alsa) {
        return h;
    }
    cpal::default_host()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_comes_first_and_a_place_past_the_drivers_is_auto() {
        assert_eq!(DRIVERS[0].0, Driver::Auto);
        set_driver(DRIVERS.len());
        assert_eq!(driver(), Driver::Auto);
        assert!(!fall_back("test"));
        set_driver(0);
    }
}
