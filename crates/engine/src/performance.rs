//! MIDI wheel and expression data live with the notes in source time.
//! A trim keeps the original events and chases the value at the new start.
use crate::{Clip, Content, MAX_BEAT, Track};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Controller {
    PitchBend,
    Modulation,
    Expression,
}

impl Controller {
    pub const ALL: [Self; 3] = [Self::PitchBend, Self::Modulation, Self::Expression];
    pub fn label(self) -> &'static str {
        match self {
            Self::PitchBend => "Pitch bend",
            Self::Modulation => "Modulation",
            Self::Expression => "Expression",
        }
    }
    pub fn range(self) -> std::ops::RangeInclusive<i16> {
        match self {
            Self::PitchBend => -8192..=8191,
            _ => 0..=127,
        }
    }
    pub fn initial(self) -> i16 {
        if self == Self::Expression { 127 } else { 0 }
    }
    pub fn bytes(self, value: i16) -> [u8; 3] {
        match self {
            Self::PitchBend => {
                let v = (value as i32 + 8192).clamp(0, 16383);
                [0xe0, (v & 127) as u8, (v >> 7) as u8]
            }
            Self::Modulation => [0xb0, 1, value.clamp(0, 127) as u8],
            Self::Expression => [0xb0, 11, value.clamp(0, 127) as u8],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlChange {
    pub beat: f64,
    pub controller: Controller,
    pub value: i16,
}
impl ControlChange {
    pub fn validate(self) -> Result<()> {
        ensure!(
            (0.0..=MAX_BEAT).contains(&self.beat) && self.controller.range().contains(&self.value),
            "invalid MIDI controller time or value"
        );
        Ok(())
    }
}

fn ordered(mut events: Vec<ControlChange>) -> Vec<ControlChange> {
    events.sort_by(|a, b| {
        a.beat
            .total_cmp(&b.beat)
            .then(a.controller.cmp(&b.controller))
    });
    events.dedup_by(|later, first| {
        if later.beat == first.beat && later.controller == first.controller {
            first.value = later.value;
            true
        } else {
            false
        }
    });
    events
}

impl Clip {
    pub fn controllers(&self) -> &[ControlChange] {
        match &self.content {
            Content::Midi { controllers, .. } => controllers,
            _ => &[],
        }
    }
    pub fn set_controllers(&mut self, events: Vec<ControlChange>) -> Result<()> {
        let Content::Midi { controllers, .. } = &mut self.content else {
            bail!("choose a MIDI clip")
        };
        ensure!(events.len() <= 1_000_000, "too many MIDI controller events");
        for event in &events {
            event.validate()?;
        }
        *controllers = Arc::new(ordered(events));
        Ok(())
    }
}

/// Return visible events relative to the start, including values carried
/// across a cut or a loop recording boundary.
pub fn controller_slice(events: &[ControlChange], start: f64, length: f64) -> Vec<ControlChange> {
    let first = events.partition_point(|e| e.beat < start);
    let end = events.partition_point(|e| e.beat < start + length);
    let mut result = Vec::new();
    for controller in Controller::ALL {
        if let Some(e) = events[..first]
            .iter()
            .rev()
            .find(|e| e.controller == controller)
            && e.value != controller.initial()
        {
            result.push(ControlChange { beat: 0., ..*e });
        }
    }
    result.extend(events[first..end].iter().map(|e| ControlChange {
        beat: e.beat - start,
        ..*e
    }));
    ordered(result)
}

/// One MIDI channel per track. Reset touched lanes when a part ends, ahead
/// of any newly starting part's controller events at the same sample.
pub(crate) fn played_controllers(track: &Track) -> Vec<ControlChange> {
    let mut changes = Vec::new();
    let mut resets = Vec::new();
    for clip in track
        .clips
        .iter()
        .filter(|c| !c.muted && !c.controllers().is_empty())
    {
        let mut values = [0, 0, 127];
        for mut e in controller_slice(clip.controllers(), clip.offset(), clip.length) {
            values[e.controller as usize] = e.value;
            e.beat += clip.beat;
            changes.push(e);
        }
        for controller in Controller::ALL {
            let value = controller.initial();
            if values[controller as usize] != value {
                resets.push(ControlChange {
                    beat: clip.end(),
                    controller,
                    value,
                });
            }
        }
    }
    resets.extend(changes);
    let mut last = [0, 0, 127];
    let mut result = ordered(resets);
    result.retain(|e| std::mem::replace(&mut last[e.controller as usize], e.value) != e.value);
    result
}
