//! Translate a block of score and live notes to bounded, sample-timed
//! plugin events. Carry unique note IDs through edits, seeks and loop wraps.
use super::{Curve, Event, LiveNote, Source, Time};
use crate::{Controller, Id};

pub const MAX_PLUGIN_EVENTS: usize = 512;
const MAX_HELD: usize = 192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginNote {
    pub offset: u32,
    pub id: u32,
    pub key: u8,
    /// Zero represents a note-off when there is no controller.
    pub velocity: u8,
    /// Channel-level data uses the same bounded queue and sample clock.
    pub controller: Option<(Controller, i16)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Voice {
    slot: usize,
    origin: i64,
    key: u8,
    live: bool,
}
#[derive(Clone, Copy)]
struct Held {
    voice: Voice,
    id: u32,
}

pub(super) struct Stream {
    active: Vec<Held>,
    carry: Vec<Held>,
    pub events: Vec<PluginNote>,
    next: u32,
    expected: Option<i64>,
    sent: [i16; 3],
}
impl Stream {
    pub fn new() -> Self {
        Self {
            active: Vec::with_capacity(MAX_HELD),
            carry: Vec::with_capacity(MAX_HELD),
            events: Vec::with_capacity(MAX_PLUGIN_EVENTS),
            next: 0,
            expected: None,
            sent: [0, 0, 127],
        }
    }
    pub fn reset(&mut self) {
        self.active.clear();
        self.carry.clear();
        self.events.clear();
        self.expected = None;
    }
    fn emit(&mut self, held: Held, offset: u32, velocity: u8) -> Option<()> {
        if self.events.len() == MAX_PLUGIN_EVENTS {
            return None;
        }
        self.events.push(PluginNote {
            offset,
            id: held.id,
            key: held.voice.key,
            velocity,
            controller: None,
        });
        Some(())
    }
    fn update(
        &mut self,
        voice: Voice,
        velocity: u8,
        begin: i64,
        end: i64,
        frames: i64,
        continuous: bool,
    ) -> Option<()> {
        if begin >= frames || end <= 0 || end <= begin || velocity == 0 {
            return Some(());
        }
        let held = if begin < 0
            && continuous
            && let Some(i) = self.active.iter().position(|v| v.voice == voice)
        {
            self.active.swap_remove(i)
        } else {
            self.next = self.next.wrapping_add(1) & 0x7fff_ffff;
            let v = Held {
                voice,
                id: self.next,
            };
            self.emit(v, begin.max(0) as u32, velocity)?;
            v
        };
        if end < frames {
            self.emit(held, end as u32, 0)?;
        } else {
            if self.carry.len() == MAX_HELD {
                return None;
            }
            self.carry.push(held);
        }
        Some(())
    }
    pub fn prepare(
        &mut self,
        time: Time,
        frames: usize,
        track: Id,
        score: &[Event],
        live: &[LiveNote],
        curve: Option<&Curve>,
    ) -> Option<()> {
        self.events.clear();
        let frames = frames as i64;
        let contiguous = self.expected == Some(time.frame);
        if time.playing {
            let first = score.partition_point(|e| e.through <= time.frame);
            for (slot, e) in score.iter().enumerate().skip(first) {
                if e.first >= time.frame + frames {
                    break;
                }
                if let Source::Note {
                    key,
                    velocity,
                    origin,
                    off,
                } = e.source
                {
                    self.update(
                        Voice {
                            slot,
                            origin,
                            key,
                            live: false,
                        },
                        velocity,
                        e.first - time.frame,
                        off.min(e.end) - time.frame,
                        frames,
                        contiguous,
                    )?;
                }
            }
        }
        self.expected = time.playing.then_some(time.frame + frames);
        let mut playing_live = None;
        for (slot, n) in live
            .iter()
            .enumerate()
            .filter(|(_, n)| n.velocity != 0 && n.track == track)
        {
            if n.end.is_none() {
                playing_live = Some(n.expression.values);
            }
            let origin = n.start as i64;
            let end = n.end.map_or(i64::MAX, |t| t as i64 - time.absolute as i64);
            self.update(
                Voice {
                    slot,
                    origin,
                    key: n.key,
                    live: true,
                },
                n.velocity,
                origin - time.absolute as i64,
                end,
                frames,
                true,
            )?;
        }
        // Anything not held in this block must be released, including notes
        // deleted by an edit and notes sustained across a loop endpoint.
        while let Some(old) = self.active.pop() {
            self.emit(old, 0, 0)?;
        }
        std::mem::swap(&mut self.active, &mut self.carry);
        self.events
            .sort_unstable_by_key(|e| (e.offset, e.velocity != 0, e.id));
        let lane = curve.filter(|c| time.playing && !c.0.is_empty() && playing_live.is_none());
        let mut current = playing_live
            .or_else(|| lane.map(|c| c.at(time.frame).values))
            .unwrap_or([0, 0, 127]);
        if lane.is_none() && self.sent == current && current == [0, 0, 127] {
            return Some(());
        }
        let points = lane.map_or(&[][..], |c| &c.0[..]);
        let mut next = points.partition_point(|(frame, _)| *frame <= time.frame);
        let count = self.events.len();
        let mut i = 0;
        for offset in 0..frames as u32 {
            let mut onset = false;
            while i < count && self.events[i].offset == offset {
                onset |= self.events[i].velocity != 0;
                i += 1;
            }
            while next < points.len() && points[next].0 <= time.frame + offset as i64 {
                current = points[next].1.values;
                next += 1;
            }
            if !onset && self.sent == current {
                continue;
            }
            // Native CLAP expressions target currently sounding notes.
            // Send a non-default value again after each new onset.
            for controller in Controller::ALL {
                let index = controller as usize;
                let value = current[index];
                if self.sent[index] != value || (onset && value != controller.initial()) {
                    if self.events.len() == MAX_PLUGIN_EVENTS {
                        return None;
                    }
                    self.events.push(PluginNote {
                        offset,
                        id: 0,
                        key: 0,
                        velocity: 0,
                        controller: Some((controller, value)),
                    });
                    self.sent[index] = value;
                }
            }
        }
        if self.events.len() != count {
            self.events
                .sort_unstable_by_key(|e| (e.offset, e.controller, e.velocity != 0, e.id));
        }
        Some(())
    }
}
