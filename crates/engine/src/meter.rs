//! A signature starts a new measure at its exact project beat. A mid-bar
//! change closes the preceding bar early, as in a MIDI pickup measure.
use crate::{MAX_BEAT, Meter, Project, Timeline};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

impl Meter {
    pub fn valid(self) -> bool {
        (1..=32).contains(&self.beats) && matches!(self.unit, 1 | 2 | 4 | 8 | 16 | 32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeterPoint {
    pub beat: f64,
    pub meter: Meter,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Change {
    point: MeterPoint,
    // Relative to the first change. The project's initial meter can be
    // edited independently without invalidating these cumulative counts.
    index: i64,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<MeterPoint>", into = "Vec<MeterPoint>")]
pub struct MeterMap(Arc<[Change]>);

fn count(distance: f64, meter: Meter) -> i64 {
    (distance / meter.bar() - 1e-10).ceil().max(1.) as i64
}

impl TryFrom<Vec<MeterPoint>> for MeterMap {
    type Error = anyhow::Error;
    fn try_from(points: Vec<MeterPoint>) -> Result<Self> {
        ensure!(points.len() <= 16384, "too many time signature changes");
        let mut changes = Vec::<Change>::with_capacity(points.len());
        for point in points {
            ensure!(
                point.beat > 0. && point.beat <= MAX_BEAT && point.meter.valid(),
                "invalid time signature change"
            );
            let index = if let Some(prev) = changes.last() {
                ensure!(
                    point.beat > prev.point.beat,
                    "time signature changes must be strictly ordered"
                );
                prev.index + count(point.beat - prev.point.beat, prev.point.meter)
            } else {
                0
            };
            changes.push(Change { point, index });
        }
        Ok(Self(changes.into()))
    }
}
impl From<MeterMap> for Vec<MeterPoint> {
    fn from(value: MeterMap) -> Self {
        value.points().collect()
    }
}
impl MeterMap {
    pub fn points(&self) -> impl ExactSizeIterator<Item = MeterPoint> + '_ {
        self.0.iter().map(|c| c.point)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn bars(&self, initial: Meter) -> Bars<'_> {
        Bars {
            initial,
            changes: &self.0,
            intro: self.0.first().map_or(0, |c| count(c.point.beat, initial)),
        }
    }
}
impl Project {
    pub fn bars(&self) -> Bars<'_> {
        self.meter_changes.bars(self.meter)
    }
}

#[derive(Clone, Copy, Default)]
pub struct Bars<'a> {
    initial: Meter,
    changes: &'a [Change],
    intro: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Signature {
    pub meter: Meter,
    /// Beat and zero-based bar index of this signature.
    pub start: f64,
    pub index: i64,
    pub end: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct Measure {
    pub meter: Meter,
    pub index: i64,
    pub start: f64,
    pub end: f64,
}

impl Signature {
    pub fn measure(self, beat: f64) -> Measure {
        let width = self.meter.bar();
        let mut n = ((beat - self.start) / width).floor() as i64;
        if self.index > 0 {
            n = n.max(0);
        }
        if self.end.is_finite() {
            n = n.min(count(self.end - self.start, self.meter) - 1);
        }
        self.nth(n)
    }
    fn nth(self, n: i64) -> Measure {
        let start = self.start + n as f64 * self.meter.bar();
        Measure {
            start,
            index: self.index + n,
            meter: self.meter,
            end: (start + self.meter.bar()).min(self.end),
        }
    }
}

impl<'a> Bars<'a> {
    fn segment(self, i: usize) -> Signature {
        let (meter, start, index) = if i > 0 {
            let c = self.changes[i - 1];
            (c.point.meter, c.point.beat, self.intro + c.index)
        } else {
            (self.initial, 0., 0)
        };
        Signature {
            meter,
            start,
            index,
            end: self.changes.get(i).map_or(f64::INFINITY, |c| c.point.beat),
        }
    }
    pub fn at(self, beat: f64) -> Signature {
        self.segment(self.changes.partition_point(|c| c.point.beat <= beat))
    }
    /// Signature sections intersecting the half-open visible range.
    pub fn sections(self, from: f64, until: f64) -> impl Iterator<Item = Signature> + 'a {
        let first = self.changes.partition_point(|c| c.point.beat <= from);
        let last = if until > from {
            self.changes.partition_point(|c| c.point.beat < until) + 1
        } else {
            first
        };
        (first..last).map(move |i| self.segment(i))
    }
    pub fn at_frame(self, timeline: Timeline<'_>, frame: i64, rate: u32) -> Signature {
        self.segment(
            self.changes
                .partition_point(|c| timeline.frame(c.point.beat, rate) <= frame),
        )
    }
    pub fn measure(self, beat: f64) -> Measure {
        self.at(beat).measure(beat)
    }
    pub fn by_index(self, index: i64) -> Measure {
        let s = self.segment(
            self.changes
                .partition_point(|c| self.intro + c.index <= index),
        );
        s.nth(index - s.index)
    }
    pub fn number(self, beat: f64) -> f64 {
        let m = self.measure(beat);
        m.index as f64 + 1. + (beat - m.start) / (m.end - m.start)
    }
    pub fn beat(self, number: f64) -> f64 {
        let m = self.by_index(number.floor() as i64 - 1);
        m.start + (number - number.floor()) * (m.end - m.start)
    }
    pub fn position(self, beat: f64) -> (u64, u64, u64) {
        let m = self.measure(beat.max(0.));
        let ticks = (((beat - m.start).max(0.) / m.meter.pulse()) * 960.).floor() as u64;
        (m.index as u64 + 1, ticks / 960 + 1, ticks % 960)
    }
    pub fn snap(self, beat: f64) -> f64 {
        let m = self.measure(beat);
        if beat - m.start < m.end - beat {
            m.start
        } else {
            m.end
        }
    }
    /// Most recent pulse, next pulse and downbeat flag in the device clock.
    pub fn click(self, timeline: Timeline<'_>, frame: i64, rate: u32) -> (i64, i64, bool) {
        let s = self.at_frame(timeline, frame, rate);
        let pulse = s.meter.pulse();
        let mut i = ((timeline.frame_beat(frame, rate) - s.start) / pulse).floor() as i64;
        let at = |n: i64| timeline.frame(s.start + n as f64 * pulse, rate);
        if at(i + 1) <= frame {
            i += 1;
        }
        let next = if s.end.is_finite() {
            at(i + 1).min(timeline.frame(s.end, rate))
        } else {
            at(i + 1)
        };
        (at(i), next, i % s.meter.beats as i64 == 0)
    }
}
