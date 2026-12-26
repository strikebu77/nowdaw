//! Musical key guides and deterministic edits on the source notes of a MIDI clip.
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(
    schemars::JsonSchema, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    #[default]
    Major,
    Minor,
    HarmonicMinor,
    MelodicMinor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Locrian,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
}
impl Scale {
    pub const ALL: [Self; 12] = [
        Self::Major,
        Self::Minor,
        Self::HarmonicMinor,
        Self::MelodicMinor,
        Self::Dorian,
        Self::Phrygian,
        Self::Lydian,
        Self::Mixolydian,
        Self::Locrian,
        Self::MajorPentatonic,
        Self::MinorPentatonic,
        Self::Blues,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Major => "Major",
            Self::Minor => "Minor",
            Self::HarmonicMinor => "Harmonic minor",
            Self::MelodicMinor => "Melodic minor",
            Self::Dorian => "Dorian",
            Self::Phrygian => "Phrygian",
            Self::Lydian => "Lydian",
            Self::Mixolydian => "Mixolydian",
            Self::Locrian => "Locrian",
            Self::MajorPentatonic => "Major pentatonic",
            Self::MinorPentatonic => "Minor pentatonic",
            Self::Blues => "Blues",
        }
    }
    pub fn intervals(self) -> &'static [u8] {
        match self {
            Self::Major => &[0, 2, 4, 5, 7, 9, 11],
            Self::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Self::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Self::MelodicMinor => &[0, 2, 3, 5, 7, 9, 11],
            Self::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Self::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Self::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Self::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Self::Locrian => &[0, 1, 3, 5, 6, 8, 10],
            Self::MajorPentatonic => &[0, 2, 4, 7, 9],
            Self::MinorPentatonic => &[0, 3, 5, 7, 10],
            Self::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }
}

#[derive(
    schemars::JsonSchema, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct MusicalKey {
    /// Pitch class from C (0) to B (11).
    pub root: u8,
    pub scale: Scale,
    /// Constrain note entry in the piano roll. Live input stays chromatic.
    #[serde(default)]
    pub snap: bool,
}
impl MusicalKey {
    pub fn contains(self, sounding: u8) -> bool {
        self.scale
            .intervals()
            .contains(&((sounding as i16 - self.root as i16).rem_euclid(12) as u8))
    }
    /// Project to the closest playable key, resolving equal distances down.
    /// Both the sounding pitch and stored note must be in MIDI range.
    pub fn snap_key(self, key: u8, transpose: i8) -> u8 {
        let t = transpose as i16;
        let low = t.max(0);
        let high = (127 + t).min(127);
        if low > high {
            return key;
        }
        let target = (key as i16 + t).clamp(low, high);
        for d in 0..12 {
            for n in [target - d, target + d] {
                if (low..=high).contains(&n) && self.contains(n as u8) {
                    return (n - t) as u8;
                }
            }
        }
        key
    }
    fn shift(self, key: u8, transpose: i8, degrees: i8) -> u8 {
        let mut key = self.snap_key(key, transpose) as i16;
        let step = degrees.signum() as i16;
        for _ in 0..degrees.unsigned_abs() {
            let mut next = key;
            loop {
                next += step;
                let audible = next + transpose as i16;
                if !(0..=127).contains(&next) || !(0..=127).contains(&audible) {
                    return key as u8;
                }
                if self.contains(audible as u8) {
                    key = next;
                    break;
                }
            }
        }
        key as u8
    }
    pub(crate) fn from_midi(fifths: i8, minor: bool) -> Self {
        Self {
            root: (fifths as i16 * 7 + if minor { 9 } else { 0 }).rem_euclid(12) as u8,
            scale: if minor { Scale::Minor } else { Scale::Major },
            snap: false,
        }
    }
    pub(crate) fn midi(self) -> Option<(i8, bool)> {
        let minor = match self.scale {
            Scale::Minor => true,
            Scale::Major => false,
            _ => return None,
        };
        let fifths = (0i8..=6)
            .flat_map(|x| [x, -x])
            .find(|&n| Self::from_midi(n, minor).root == self.root)?;
        Some((fifths, minor))
    }
}

/// Operations work on a selection or on the visible clip when omitted.
/// A zero-degree scale shift fits notes to the project's current scale.
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NoteTransform {
    Transpose {
        semitones: i16,
    },
    Scale {
        #[serde(default)]
        degrees: i8,
    },
    Legato,
    Reverse,
    Velocity {
        percent: u16,
        offset: i16,
    },
    Humanize {
        timing_ms: f64,
        velocity: u8,
        seed: u32,
    },
}

impl Clip {
    pub fn transform_notes<'a>(
        &mut self,
        selection: Option<&[usize]>,
        op: NoteTransform,
        timeline: impl Into<crate::Timeline<'a>>,
        key: Option<MusicalKey>,
    ) -> Result<()> {
        ensure!(self.is_midi(), "select a MIDI clip");
        let timeline = timeline.into();
        let offset = self.offset();
        let origin = self.beat - offset;
        let end = offset + self.length;
        let transpose = self.transpose;
        let source = self.notes();
        for n in source {
            n.validate()?;
        }
        let mut ids = if let Some(selected) = selection {
            let mut selected = selected.to_vec();
            selected.sort_unstable();
            ensure!(
                selected.last().is_none_or(|&i| i < source.len()),
                "note index out of bounds"
            );
            selected.dedup();
            selected
        } else {
            (0..source.len()).collect()
        };
        ids.retain(|&i| source[i].beat < end && source[i].end() > offset);
        ensure!(!ids.is_empty(), "no visible notes to transform");
        ids.sort_by(|&a, &b| source[a].beat.total_cmp(&source[b].beat));
        let notes = self.notes_mut()?;
        use NoteTransform::*;
        match op {
            Transpose { semitones } => {
                ensure!(
                    (-127..=127).contains(&semitones)
                        && ids
                            .iter()
                            .all(|&i| (0..=127).contains(&(notes[i].key as i16 + semitones))),
                    "transposition outside MIDI range"
                );
                for i in ids {
                    notes[i].key = (notes[i].key as i16 + semitones) as u8;
                }
            }
            Scale { degrees } => {
                let key = key.context("choose a project key first")?;
                let mapping: [u8; 128] =
                    std::array::from_fn(|i| key.shift(i as u8, transpose, degrees));
                for i in ids {
                    notes[i].key = mapping[notes[i].key as usize];
                }
            }
            Velocity { percent, offset } => {
                ensure!(
                    percent <= 400 && (-127..=127).contains(&offset),
                    "invalid velocity adjustment"
                );
                for i in ids {
                    let v = (notes[i].velocity as i32 * percent as i32 + 50) / 100 + offset as i32;
                    notes[i].velocity = v.clamp(1, 127) as u8;
                }
            }
            Legato => {
                let (mut onset, mut next) = (end, end);
                for i in ids.into_iter().rev() {
                    let start = notes[i].beat;
                    if start < onset {
                        next = onset;
                        onset = start;
                    }
                    notes[i].length = (next - start).max(MIN_BEAT);
                }
            }
            Reverse => {
                let left = if selection.is_some() {
                    notes[ids[0]].beat.max(offset)
                } else {
                    offset
                };
                let right = if selection.is_some() {
                    ids.iter()
                        .map(|&i| notes[i].end())
                        .fold(left, f64::max)
                        .min(end)
                } else {
                    end
                };
                for i in ids {
                    let n = &mut notes[i];
                    let finish = n.end().min(right);
                    n.length = (finish - n.beat.max(left)).max(MIN_BEAT);
                    n.beat = (left + (right - finish)).max(left);
                }
            }
            Humanize {
                timing_ms,
                velocity,
                seed,
            } => {
                ensure!(
                    (0.0..=200.).contains(&timing_ms)
                        && velocity <= 127
                        && (20.0..=400.0).contains(&timeline.bpm(0.)),
                    "invalid humanize settings"
                );
                // Keep simultaneous keys together. Timing is bounded at the
                // clip edges, and velocity jitter is independent per key.
                let mut state = seed;
                let mut random = || {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    2. * state as f64 / u32::MAX as f64 - 1.
                };
                let mut rest = ids.as_slice();
                while let Some(&first) = rest.first() {
                    let start = notes[first].beat;
                    let count = rest.iter().take_while(|&&i| notes[i].beat == start).count();
                    let (chord, tail) = rest.split_at(count);
                    let latest = chord.iter().map(|&i| notes[i].end()).fold(start, f64::max);
                    let delta = (timeline.after(origin + start, random() * timing_ms / 1000.)
                        - (origin + start))
                        .clamp((offset - start).min(0.), (end - latest).max(0.));
                    for &i in chord {
                        notes[i].beat += delta;
                        notes[i].velocity = (notes[i].velocity as f64 + random() * velocity as f64)
                            .round()
                            .clamp(1., 127.) as u8;
                    }
                    rest = tail;
                }
            }
        }
        Ok(())
    }
}
