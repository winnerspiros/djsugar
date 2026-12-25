//! The phones' audio quirks, told from their system properties: how far from the hardware's read position an
//! exclusive queue keeps, and which chips refuse the memory-mapped path. Our own table after Oboe's main branch.

/// Hardware rate the memory-mapped path runs at on nearly every phone.
pub(crate) const NATIVE_RATE: u32 = 48_000;

/// What the phone's chip asks of an output stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Quirks {
    /// Bursts kept queued at least on an exclusive stream, away from where the DSP reads.
    pub(crate) bottom: i32,
    /// Bursts left free at the top of an exclusive stream's capacity.
    pub(crate) top: i32,
    /// The chip opens mono memory-mapped streams that really run in stereo (Exynos 9810 and 850).
    pub(crate) mono_is_stereo: bool,
    /// The chip's memory-mapped path is broken at this Android version (Snapdragon 855 up to Android 9).
    pub(crate) mmap_broken: bool,
}

/// Bursts kept at least on a stream that is not memory-mapped: AAudio's legacy path lets the queue go too low.
pub(crate) const LEGACY_BOTTOM: i32 = 1;

impl Quirks {
    /// The quirks of the phone whose properties `get` reads, at Android API level `sdk`.
    pub(crate) fn read(get: impl Fn(&str) -> String, sdk: u32) -> Self {
        let plain = Quirks { bottom: 0, top: 0, mono_is_stereo: false, mmap_broken: false };
        if get("ro.product.manufacturer") == "samsung" && get("ro.arch").starts_with("exynos") {
            // Exynos glitches when the queue runs close to either end of the DSP's buffer.
            let chip = get("ro.hardware.chipname");
            let mono_is_stereo = chip == "exynos9810" || chip == "exynos850";
            return Quirks { bottom: 2, top: 1, mono_is_stereo, ..plain };
        }
        if get("ro.soc.manufacturer") == "Qualcomm" {
            // Samsung's own phones on Snapdragon land here too.
            let mmap_broken = get("ro.soc.model") == "SDM8150" && sdk <= 28;
            return Quirks { bottom: 1, mmap_broken, ..plain };
        }
        plain
    }

    /// Whether the memory-mapped path can open at `rate` in `channels`: native rate, stereo, or mono where the
    /// chip really plays mono.
    pub(crate) fn mmap_possible(&self, rate: u32, channels: usize) -> bool {
        let mono_ok = channels != 1 || !self.mono_is_stereo;
        !self.mmap_broken && rate == NATIVE_RATE && channels <= 2 && mono_ok
    }

    /// `asked` frames clipped to what the stream holds safely, as Oboe's clipBufferSize does.
    pub(crate) fn clip(&self, asked: i32, burst: i32, capacity: i32, mapped: bool, exclusive: bool) -> i32 {
        let (bottom, top) = match (mapped, exclusive) {
            (true, true) => (self.bottom, self.top),
            (true, false) => (0, 0),
            (false, _) => (LEGACY_BOTTOM, 0),
        };
        let lowest = bottom * burst;
        let highest = (capacity - top * burst).max(lowest);
        asked.clamp(lowest, highest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(props: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> String {
        move |name| props.iter().find(|p| p.0 == name).map_or(String::new(), |p| p.1.to_string())
    }

    #[test]
    fn an_exynos_keeps_two_bursts_from_the_bottom_and_one_from_the_top() {
        let q = Quirks::read(phone(&[("ro.product.manufacturer", "samsung"), ("ro.arch", "exynos9810")]), 34);
        assert_eq!((q.bottom, q.top), (2, 1));
        assert_eq!(q.clip(10, 96, 3072, true, true), 192);
        assert_eq!(q.clip(5000, 96, 3072, true, true), 2976);
        assert_eq!(q.clip(10, 96, 3072, true, false), 10);
    }

    #[test]
    fn exynos_chips_that_play_mono_as_stereo_map_stereo_only() {
        let q = Quirks::read(
            phone(&[
                ("ro.product.manufacturer", "samsung"),
                ("ro.arch", "exynos850"),
                ("ro.hardware.chipname", "exynos850"),
            ]),
            34,
        );
        assert!(!q.mmap_possible(48_000, 1));
        assert!(q.mmap_possible(48_000, 2));
    }

    #[test]
    fn a_snapdragon_keeps_a_burst_and_the_855_drops_mapping_on_old_android() {
        let q = Quirks::read(phone(&[("ro.soc.manufacturer", "Qualcomm"), ("ro.soc.model", "SDM8150")]), 28);
        assert_eq!(q.bottom, 1);
        assert!(!q.mmap_possible(48_000, 2));
        let q = Quirks::read(phone(&[("ro.soc.manufacturer", "Qualcomm"), ("ro.soc.model", "SDM8150")]), 33);
        assert!(q.mmap_possible(48_000, 2));
    }

    #[test]
    fn other_phones_have_no_margins_but_the_legacy_path_keeps_a_burst() {
        let q = Quirks::read(phone(&[]), 34);
        assert_eq!(q, Quirks { bottom: 0, top: 0, mono_is_stereo: false, mmap_broken: false });
        assert_eq!(q.clip(0, 96, 3072, false, false), 96);
        assert!(!q.mmap_possible(44_100, 2));
        assert!(!q.mmap_possible(48_000, 6));
    }
}
