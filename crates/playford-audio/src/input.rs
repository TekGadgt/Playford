//! Keys from a MIDI keyboard, for step entry.

/// A key pressed or let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    On { key: u8, velocity: u8 },
    Off { key: u8 },
}

impl KeyEvent {
    /// The key event in a MIDI message, if it is one: note-on, or note-off (which
    /// is also a note-on with no velocity), on any channel.
    pub fn parse(bytes: &[u8]) -> Option<KeyEvent> {
        match *bytes {
            [status, key, velocity, ..] if status & 0xF0 == 0x90 && velocity > 0 => {
                Some(KeyEvent::On { key, velocity })
            }
            [status, key, _, ..] if status & 0xF0 == 0x90 || status & 0xF0 == 0x80 => {
                Some(KeyEvent::Off { key })
            }
            _ => None,
        }
    }
}

/// A connection to a MIDI input port. Dropping it closes the connection.
pub struct MidiIn {
    _conn: midir::MidiInputConnection<()>,
}

impl MidiIn {
    /// Listens to the input port with this name (see [`midi_inputs`]), calling
    /// `on_key` on MIDI's own thread for each key pressed or let go.
    pub fn open(
        port: &str,
        mut on_key: impl FnMut(KeyEvent) + Send + 'static,
    ) -> Result<MidiIn, String> {
        let input = midir::MidiInput::new("Playford").map_err(|e| e.to_string())?;
        let found = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| n == port))
            .ok_or_else(|| format!("no MIDI input called {port:?}"))?;
        let conn = input
            .connect(
                &found,
                "Playford step entry",
                move |_, bytes, _| {
                    if let Some(k) = KeyEvent::parse(bytes) {
                        on_key(k);
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        Ok(MidiIn { _conn: conn })
    }
}

/// The names of the MIDI input ports there are now.
pub fn midi_inputs() -> Vec<String> {
    let Ok(input) = midir::MidiInput::new("Playford") else {
        return Vec::new();
    };
    input
        .ports()
        .iter()
        .filter_map(|p| input.port_name(p).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::KeyEvent;

    #[test]
    fn note_ons_and_offs_are_read_on_any_channel() {
        assert_eq!(
            KeyEvent::parse(&[0x93, 60, 100]),
            Some(KeyEvent::On {
                key: 60,
                velocity: 100
            })
        );
        assert_eq!(
            KeyEvent::parse(&[0x90, 60, 0]),
            Some(KeyEvent::Off { key: 60 })
        );
        assert_eq!(
            KeyEvent::parse(&[0x85, 61, 64]),
            Some(KeyEvent::Off { key: 61 })
        );
        assert_eq!(KeyEvent::parse(&[0xB0, 64, 127]), None, "the sustain pedal");
        assert_eq!(KeyEvent::parse(&[0xF8]), None, "a clock tick");
    }
}
