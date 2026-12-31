//! A MIDI output opened by name, for notes sent to a synth.

/// The outputs there are, without the ones DJ Sugar makes itself.
pub fn outputs() -> Vec<String> {
    let Ok(out) = midir::MidiOutput::new("DJ Sugar ports") else { return Vec::new() };
    let mut names: Vec<String> = out.ports().iter().filter_map(|p| out.port_name(p).ok()).collect();
    names.retain(|n| !n.contains("DJ Sugar") && !n.contains("Midi Through"));
    names.sort();
    names.dedup();
    names
}

/// One open output.
pub struct Port(midir::MidiOutputConnection);

impl std::fmt::Debug for Port {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Port")
    }
}

impl Port {
    /// The output called `name`, or, plugged in elsewhere since, the one of the same device.
    pub fn open(name: &str) -> Option<Port> {
        let out = midir::MidiOutput::new("DJ Sugar synths").ok()?;
        let ports = out.ports();
        let named =
            |same: &dyn Fn(&str) -> bool| ports.iter().find(|p| out.port_name(p).is_ok_and(|n| same(&n))).cloned();
        let key = crate::device_key(name);
        let port = named(&|n| n == name).or_else(|| named(&|n| crate::device_key(n) == key))?;
        out.connect(&port, "DJ Sugar notes").ok().map(Port)
    }

    /// Sends one message; false when the port is gone.
    pub fn send(&mut self, bytes: &[u8]) -> bool {
        self.0.send(bytes).is_ok()
    }
}
