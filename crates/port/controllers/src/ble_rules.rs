//! What the Bluetooth side decides, kept apart from the calls into Java so it is tested on any machine.

/// What a Bluetooth MIDI device offers.
pub(crate) const MIDI_SERVICE: &str = "03b80e5a-ede8-4b33-a751-6ce34ec4c700";
/// `BluetoothDevice.DEVICE_TYPE_LE`.
pub(crate) const LOW_ENERGY: i32 = 2;
/// `BluetoothDevice.DEVICE_TYPE_DUAL`: a device that speaks both kinds, as many controllers do once paired.
pub(crate) const DUAL: i32 = 3;

/// Whether a paired device of this `kind`, offering these services (`None` when the system does not know them), is
/// handed to the MIDI service. Only one speaking Low Energy and offering MIDI is: headphones and speakers speak only
/// the other kind, and a watch or a tag offers no MIDI.
pub(crate) fn paired_midi(kind: i32, offers: Option<&[String]>) -> bool {
    (kind == LOW_ENERGY || kind == DUAL)
        && offers.is_some_and(|o| o.iter().any(|u| u.eq_ignore_ascii_case(MIDI_SERVICE)))
}

/// How a device asked for before stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// The system has not answered and may still.
    Waiting,
    /// The system has not answered in all the time it is given.
    Silent,
    /// It answered with nothing: it could not be opened.
    Refused,
    /// Open, and the system still lists it.
    Open,
    /// It was open and has gone away.
    Gone,
}

/// Whether a device in this state is asked for again: by itself only once it went away, and after it did not
/// answer or could not be opened only when the user asks (`again`, as on Refresh).
pub(crate) fn ask_again(state: Asked, again: bool) -> bool {
    match state {
        Asked::Waiting | Asked::Open => false,
        Asked::Gone => true,
        Asked::Silent | Asked::Refused => again,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn midi() -> Vec<String> {
        vec!["0000110b-0000-1000-8000-00805f9b34fb".into(), MIDI_SERVICE.to_uppercase()]
    }

    #[test]
    fn a_paired_controller_speaking_both_kinds_is_opened() {
        assert!(paired_midi(DUAL, Some(&midi())));
        assert!(paired_midi(LOW_ENERGY, Some(&midi())));
    }

    #[test]
    fn devices_without_midi_or_low_energy_are_left_alone() {
        assert!(!paired_midi(1, Some(&midi())));
        assert!(!paired_midi(DUAL, Some(&["0000110b-0000-1000-8000-00805f9b34fb".into()])));
        assert!(!paired_midi(LOW_ENERGY, None));
    }

    #[test]
    fn a_device_that_never_answered_is_tried_again_on_refresh() {
        assert!(ask_again(Asked::Silent, true));
        assert!(!ask_again(Asked::Silent, false));
        assert!(!ask_again(Asked::Waiting, true));
        assert!(ask_again(Asked::Refused, true));
        assert!(ask_again(Asked::Gone, false));
        assert!(!ask_again(Asked::Open, true));
    }
}
