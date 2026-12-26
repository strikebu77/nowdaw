//! Incoming MIDI goes directly to the audio clock. Sustain is resolved here
//! so the take, the built-in instruments and CLAP hear the same note lengths.
use nowdaw_engine::Controller;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiEvent {
    channel: u8,
    kind: u8,
    key: u8,
    value: u8,
}
impl MidiEvent {
    pub(super) fn channel(self) -> u8 {
        self.channel + 1
    }
    pub fn parse(msg: &[u8]) -> Option<Self> {
        let &[status, key, value, ..] = msg else {
            return None;
        };
        let kind = status & 0xf0;
        if key > 127
            || value > 127
            || !(matches!(kind, 0x80 | 0x90 | 0xe0)
                || kind == 0xb0 && matches!(key, 1 | 11 | 64 | 120 | 121 | 123))
        {
            return None;
        }
        Some(Self {
            channel: status & 15,
            kind,
            key,
            value,
        })
    }
    pub(super) fn controller(self) -> Option<(Controller, i16)> {
        let value = self.value as i16;
        match (self.kind, self.key) {
            (0xe0, lsb) => Some((Controller::PitchBend, (value << 7) + lsb as i16 - 8192)),
            (0xb0, 1) => Some((Controller::Modulation, value)),
            (0xb0, 11) => Some((Controller::Expression, value)),
            _ => None,
        }
    }
    pub(super) fn reset_controllers(self) -> bool {
        self.kind == 0xb0 && self.key == 121
    }
}
#[derive(Clone, Copy, Debug)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Serialize, serde::Deserialize))]
pub struct MidiActivity {
    /// Destination input lane. Zero is the merged performance.
    pub channel: u8,
    pub controller: Option<(Controller, i16)>,
    pub key: u8,
    pub velocity: u8,
    pub beat: f64,
    pub recording: bool,
}
pub(super) struct State {
    pedal: u16,
    down: [u16; 128],
    latched: [u16; 128],
}
impl Default for State {
    fn default() -> Self {
        Self {
            pedal: 0,
            down: [0; 128],
            latched: [0; 128],
        }
    }
}
impl State {
    // Report releases separately for the source channel and for all-channel
    // listeners. The latter keep sounding while any channel holds this key.
    pub fn accept(&mut self, m: MidiEvent, mut emit: impl FnMut(u8, u8, bool)) {
        let bit = 1 << m.channel;
        let key = m.key as usize;
        match m.kind {
            0x90 if m.value != 0 => {
                self.down[key] |= bit;
                self.latched[key] &= !bit;
                emit(m.key, m.value, true);
            }
            0x80 | 0x90 if self.down[key] & bit != 0 => {
                self.down[key] &= !bit;
                self.latched[key] |= self.pedal & bit;
                if self.latched[key] & bit == 0 {
                    emit(m.key, 0, self.down[key] | self.latched[key] == 0)
                }
            }
            0xb0 if key == 64 && m.value >= 64 => self.pedal |= bit,
            0xb0 => {
                self.pedal &= !bit;
                for i in 0..128 {
                    let before = self.down[i] | self.latched[i];
                    if key == 120 || key == 123 {
                        self.down[i] &= !bit;
                    }
                    self.latched[i] &= !bit;
                    if before & bit != 0 && self.down[i] & bit == 0 {
                        emit(i as u8, 0, self.down[i] | self.latched[i] == 0)
                    }
                }
            }
            _ => (),
        }
    }
}
