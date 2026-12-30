//! MIDI controllers driving the lights: pad grids and fader boxes read into desk actions, learnt by
//! touching a control, with lit-pad feedback sent back so the grid shows what is on.

use serde::{Deserialize, Serialize};

/// One incoming MIDI message the desk cares about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    /// Channel 0..=15, note, velocity (0 means released).
    Note {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    Control {
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// 14-bit pitch bend, as some fader boxes send for their faders.
    Bend {
        channel: u8,
        value: u16,
    },
}

/// Reads one channel message; running status and system messages are left to the caller.
pub fn read(bytes: &[u8]) -> Option<Message> {
    let (&status, rest) = bytes.split_first()?;
    let channel = status & 0x0f;
    let a = *rest.first()? & 0x7f;
    let b = rest.get(1).map(|v| v & 0x7f);
    match status & 0xf0 {
        0x90 => Some(Message::Note { channel, note: a, velocity: b? }),
        0x80 => Some(Message::Note { channel, note: a, velocity: 0 }),
        0xb0 => Some(Message::Control { channel, controller: a, value: b? }),
        0xe0 => Some(Message::Bend { channel, value: u16::from(a) | (u16::from(b?) << 7) }),
        _ => None,
    }
}

/// Which physical control a binding listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    Note { channel: u8, note: u8 },
    Control { channel: u8, controller: u8 },
    Bend { channel: u8 },
}

impl Source {
    fn of(m: Message) -> (Self, f32, bool) {
        match m {
            Message::Note { channel, note, velocity } => {
                (Source::Note { channel, note }, f32::from(velocity) / 127.0, velocity > 0)
            }
            Message::Control { channel, controller, value } => {
                (Source::Control { channel, controller }, f32::from(value) / 127.0, value >= 64)
            }
            Message::Bend { channel, value } => (Source::Bend { channel }, f32::from(value) / 16383.0, value >= 8192),
        }
    }
}

/// What a control does on the desk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// Grand master level.
    Master,
    /// A playback or group fader, by number.
    Fader(usize),
    /// Full while held.
    Flash(usize),
    /// Turns a cue list or scene on and off.
    Toggle(usize),
    Go(usize),
    Back(usize),
    /// Blackout while held.
    Blackout,
    /// Tap tempo.
    Tap,
    /// Fires a special effect pad (the special-effects engine still checks arming).
    Effect(usize),
    /// An attribute level for the selected fixtures, by programmer name.
    Level(String),
}

/// What a message turned into.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Faders and levels: the new 0..=1 value.
    Set(Action, f32),
    /// Buttons: pressed or released.
    Press(Action, bool),
}

/// One control bound to an action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub source: Source,
    pub action: Action,
    /// The velocity sent back to light the pad when on, and when off.
    pub lit: u8,
    pub unlit: u8,
}

fn continuous(a: &Action) -> bool {
    matches!(a, Action::Master | Action::Fader(_) | Action::Level(_))
}

/// A controller's map, with learning: arm an action, touch a control, and the two are bound.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Map {
    pub bindings: Vec<Binding>,
    #[serde(skip)]
    learning: Option<Action>,
}

impl Map {
    pub fn learn(&mut self, action: Action) {
        self.learning = Some(action);
    }

    pub fn learning(&self) -> Option<&Action> {
        self.learning.as_ref()
    }

    /// Handles one message: binds it when learning, else returns what it means.
    pub fn handle(&mut self, bytes: &[u8]) -> Option<Event> {
        let (source, level, down) = Source::of(read(bytes)?);
        if let Some(action) = self.learning.take() {
            self.bindings.retain(|b| b.source != source && b.action != action);
            self.bindings.push(Binding { source, action, lit: 127, unlit: 0 });
            return None;
        }
        let b = self.bindings.iter().find(|b| b.source == source)?;
        Some(if continuous(&b.action) {
            Event::Set(b.action.clone(), level)
        } else {
            Event::Press(b.action.clone(), down)
        })
    }

    /// The message that lights or darkens the pad bound to an action.
    pub fn feedback(&self, action: &Action, on: bool) -> Option<[u8; 3]> {
        let b = self.bindings.iter().find(|b| &b.action == action)?;
        let v = if on { b.lit } else { b.unlit };
        Some(match b.source {
            Source::Note { channel, note } => [0x90 | channel, note, v],
            Source::Control { channel, controller } => [0xb0 | channel, controller, v],
            Source::Bend { .. } => return None,
        })
    }

    /// A grid controller's pads laid out as flash buttons, notes counting up from `first` in rows of `across`.
    pub fn grid(channel: u8, first: u8, across: u8, rows: u8, row_step: u8) -> Self {
        let mut m = Map::default();
        for r in 0..rows {
            for c in 0..across {
                let note = first.saturating_add(r * row_step + c);
                let action = Action::Flash(usize::from(r * across + c));
                m.bindings.push(Binding { source: Source::Note { channel, note }, action, lit: 127, unlit: 0 });
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touched_fader_is_learnt_and_then_moves_its_playback() {
        let mut m = Map::default();
        m.learn(Action::Fader(3));
        assert_eq!(m.handle(&[0xb1, 7, 10]), None);
        assert_eq!(m.handle(&[0xb1, 7, 127]), Some(Event::Set(Action::Fader(3), 1.0)));
        assert_eq!(m.handle(&[0xb2, 7, 127]), None);
    }

    #[test]
    fn a_pad_presses_and_releases_and_lights_up() {
        let mut m = Map::grid(0, 0x24, 8, 8, 8);
        assert_eq!(m.handle(&[0x90, 0x25, 100]), Some(Event::Press(Action::Flash(1), true)));
        assert_eq!(m.handle(&[0x80, 0x25, 0]), Some(Event::Press(Action::Flash(1), false)));
        assert_eq!(m.feedback(&Action::Flash(8), true), Some([0x90, 0x2c, 127]));
    }

    #[test]
    fn learning_again_moves_a_binding_instead_of_doubling_it() {
        let mut m = Map::default();
        m.learn(Action::Blackout);
        m.handle(&[0x90, 1, 1]);
        m.learn(Action::Blackout);
        m.handle(&[0x90, 2, 1]);
        assert_eq!(m.bindings.len(), 1);
        assert_eq!(m.handle(&[0x90, 1, 1]), None);
    }

    #[test]
    fn a_pitch_bend_fader_reads_its_full_travel() {
        assert_eq!(read(&[0xe0, 0x7f, 0x7f]), Some(Message::Bend { channel: 0, value: 16383 }));
        assert_eq!(read(&[0xf8]), None);
    }
}
