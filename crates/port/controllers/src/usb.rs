//! The USB devices that may open the app when plugged in: those a mapping is for, and any class-compliant MIDI one.

use std::path::Path;

/// USB audio's MIDI streaming interface (class 1, subclass 3), which every class-compliant MIDI device has.
pub const MIDI: (u8, u8) = (1, 3);

/// A USB device as the system lists it: its ids and each interface's class and subclass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub vendor: u16,
    pub product: u16,
    pub interfaces: Vec<(u8, u8)>,
}

/// Every vendor and product id the mappings in `dir` are for, sorted, each once.
pub fn known(dir: &Path) -> Vec<(u16, u16)> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mappings = files.filter(|p| {
        let name = p.to_string_lossy();
        name.ends_with(".midi.xml") || name.ends_with(".hid.xml")
    });
    let mut ids: Vec<_> = mappings.flat_map(|p| crate::Mapping::usb_ids(&p)).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Whether plugging in `d` opens the app: a mapping is for it, or it is a class-compliant MIDI device.
pub fn wakes(known: &[(u16, u16)], d: &Device) -> bool {
    known.binary_search(&(d.vendor, d.product)).is_ok() || d.interfaces.contains(&MIDI)
}

/// Android's USB device filter for the same devices, as the `res/xml` file an intent filter points at.
pub fn android_filter(known: &[(u16, u16)]) -> String {
    let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n");
    for (vendor, product) in known {
        xml += &format!("    <usb-device vendor-id=\"{vendor}\" product-id=\"{product}\" />\n");
    }
    xml + &format!("    <usb-device class=\"{}\" subclass=\"{}\" />\n</resources>\n", MIDI.0, MIDI.1)
}

/// The USB devices plugged in, by their place under `root` (Linux's `/sys/bus/usb/devices`).
#[cfg(any(target_os = "linux", test))]
pub fn plugged(root: &Path) -> Vec<(String, Device)> {
    let read = |p: &Path, f: &str| std::fs::read_to_string(p.join(f)).ok().and_then(|s| crate::hid::hex(&s));
    let mut devices: Vec<(String, Device)> = Vec::new();
    let mut faces = Vec::new();
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if let Some((dev, _)) = name.split_once(':') {
            let class = |f| read(&p, f).and_then(|v| u8::try_from(v).ok());
            if let (Some(c), Some(s)) = (class("bInterfaceClass"), class("bInterfaceSubClass")) {
                faces.push((dev.to_owned(), (c, s)));
            }
        } else if let (Some(v), Some(pr)) = (read(&p, "idVendor"), read(&p, "idProduct")) {
            let (vendor, product) = (u16::try_from(v).unwrap_or(0), u16::try_from(pr).unwrap_or(0));
            devices.push((name, Device { vendor, product, interfaces: Vec::new() }));
        }
    }
    for (dev, face) in faces {
        if let Some((_, d)) = devices.iter_mut().find(|(n, _)| *n == dev) {
            d.interfaces.push(face);
        }
    }
    devices.sort_by(|a, b| a.0.cmp(&b.0));
    devices
}

/// The vendor and product ids in a Windows device path such as `\\?\USB#VID_2B73&PID_0035#...`.
#[cfg(any(windows, test))]
pub fn ids_in_path(path: &str) -> Option<(u16, u16)> {
    let upper = path.to_ascii_uppercase();
    let id = |tag: &str| {
        let at = upper.find(tag)? + tag.len();
        u16::from_str_radix(upper.get(at..at + 4)?, 16).ok()
    };
    Some((id("VID_")?, id("PID_")?))
}

/// How many MIDI inputs the system has: one more after an arrival is a MIDI device plugged in.
#[cfg(windows)]
pub fn midi_ports() -> usize {
    midir::MidiInput::new("DJ Sugar watch").map_or(0, |m| m.port_count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../res/controllers")
    }

    #[test]
    #[cfg_attr(miri, ignore = "reads every shipped mapping: hours under Miri")]
    fn the_android_filter_lists_every_mapping_with_known_ids() {
        let known = known(&bundled());
        let filter = android_filter(&known);
        let mut checked = 0;
        for p in std::fs::read_dir(bundled()).unwrap().flatten().map(|e| e.path()) {
            for (v, pr) in crate::Mapping::usb_ids(&p) {
                let line = format!("vendor-id=\"{v}\" product-id=\"{pr}\"");
                assert!(filter.contains(&line), "{} {line}", p.display());
                checked += 1;
            }
        }
        assert!(checked > 20, "{checked}");
        assert!(filter.contains("<usb-device class=\"1\" subclass=\"3\" />"));
        assert!(known.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "reads every shipped mapping: hours under Miri")]
    fn hid_mappings_give_the_ids_the_matcher_uses() {
        let known = known(&bundled());
        for (name, _, products) in crate::hid::list_mappings(&bundled()) {
            for p in products {
                assert!(known.contains(&(p.vendor_id, p.product_id)), "{name}");
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "reads every shipped mapping: hours under Miri")]
    fn the_android_app_ships_the_filter_the_mappings_make() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../platform/android/res/xml/usb_controllers.xml");
        let made = android_filter(&known(&bundled()));
        if std::env::var_os("DJSUGAR_WRITE_USB").is_some() {
            std::fs::write(&file, &made).unwrap();
        }
        let shipped = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(shipped == made, "run this test with DJSUGAR_WRITE_USB=1 to bring {} up to date", file.display());
    }

    #[test]
    fn only_mapped_or_class_compliant_midi_devices_wake_the_app() {
        let known = [(0x17cc, 0x1710), (0x2b73, 0x0035)];
        let dev =
            |vendor, product, interfaces: &[(u8, u8)]| Device { vendor, product, interfaces: interfaces.to_vec() };
        assert!(wakes(&known, &dev(0x2b73, 0x0035, &[])));
        assert!(wakes(&known, &dev(0x1234, 0x5678, &[(1, 1), (1, 3)])));
        assert!(!wakes(&known, &dev(0x1234, 0x5678, &[(1, 1), (1, 2)])));
        assert!(!wakes(&known, &dev(0x046d, 0xc52b, &[(3, 1)])));
    }

    #[test]
    #[cfg_attr(windows, ignore = "sysfs folder names hold a colon that Windows refuses")]
    fn plugged_devices_are_read_with_their_interfaces() {
        let root = std::env::temp_dir().join(format!("djsugar-usb-{}", std::process::id()));
        let put = |dir: &str, file: &str, text: &str| {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(file), text).unwrap();
        };
        put("1-1", "idVendor", "2b73\n");
        put("1-1", "idProduct", "0035\n");
        put("1-1:1.0", "bInterfaceClass", "01\n");
        put("1-1:1.0", "bInterfaceSubClass", "01\n");
        put("1-1:1.1", "bInterfaceClass", "01\n");
        put("1-1:1.1", "bInterfaceSubClass", "03\n");
        put("usb1", "idVendor", "1d6b\n");
        put("usb1", "idProduct", "0002\n");
        let found = plugged(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(found.len(), 2);
        let mut faces = found[0].1.interfaces.clone();
        faces.sort_unstable();
        assert_eq!((found[0].1.vendor, found[0].1.product, faces), (0x2b73, 0x35, vec![(1, 1), (1, 3)]));
        assert!(found[1].1.interfaces.is_empty());
    }

    #[test]
    fn windows_device_paths_give_their_ids() {
        assert_eq!(ids_in_path(r"\\?\USB#VID_2B73&PID_0035&MI_00#7&1a2b#{6994ad04}"), Some((0x2b73, 0x35)));
        assert_eq!(ids_in_path(r"\\?\hid#vid_17cc&pid_1710#x"), Some((0x17cc, 0x1710)));
        assert_eq!(ids_in_path(r"\\?\ROOT#MEDIA#0000"), None);
    }
}
