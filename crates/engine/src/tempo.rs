//! Step tempo changes in quarter-note beats. Cache elapsed seconds from
//! the first change so both directions take a binary search. The initial
//! tempo stays in the original project field for version-one sessions.
use crate::{Clip, Id, MAX_BEAT, MIN_AUDIO_BEAT, Project};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TempoPoint {
    pub beat: f64,
    pub bpm: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    point: TempoPoint,
    elapsed: f64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(try_from = "Vec<TempoPoint>", into = "Vec<TempoPoint>")]
pub struct TempoMap(Arc<[Segment]>);
impl PartialEq for TempoMap {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}
impl TryFrom<Vec<TempoPoint>> for TempoMap {
    type Error = anyhow::Error;
    fn try_from(points: Vec<TempoPoint>) -> Result<Self> {
        ensure!(
            points.len() <= 16384,
            "at most 16384 tempo changes per project"
        );
        let mut segments = Vec::<Segment>::with_capacity(points.len());
        for point in points {
            ensure!(
                point.beat > 0. && point.beat <= MAX_BEAT && (20.0..=400.0).contains(&point.bpm),
                "tempo changes must follow beat zero and use 20–400 BPM"
            );
            let elapsed = if let Some(prev) = segments.last() {
                ensure!(
                    prev.point.beat < point.beat,
                    "tempo changes must be strictly ordered"
                );
                prev.elapsed + (point.beat - prev.point.beat) * 60. / prev.point.bpm
            } else {
                0.
            };
            segments.push(Segment { point, elapsed });
        }
        Ok(Self(segments.into()))
    }
}
impl From<TempoMap> for Vec<TempoPoint> {
    fn from(map: TempoMap) -> Self {
        map.points().collect()
    }
}
impl TempoMap {
    pub fn points(&self) -> impl ExactSizeIterator<Item = TempoPoint> + DoubleEndedIterator + '_ {
        self.0.iter().map(|s| s.point)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn timeline(&self, bpm: f64) -> Timeline<'_> {
        Timeline {
            initial: bpm,
            bars: Default::default(),
            segments: &self.0,
            intro: self.0.first().map_or(0., |s| s.point.beat * 60. / bpm),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Timeline<'a> {
    initial: f64,
    pub(crate) bars: crate::Bars<'a>,
    segments: &'a [Segment],
    intro: f64,
}
impl From<f64> for Timeline<'static> {
    fn from(initial: f64) -> Self {
        Self {
            initial,
            bars: Default::default(),
            segments: &[],
            intro: 0.,
        }
    }
}
impl Timeline<'_> {
    pub fn bpm(self, beat: f64) -> f64 {
        let n = self.segments.partition_point(|s| s.point.beat <= beat);
        if n == 0 {
            self.initial
        } else {
            self.segments[n - 1].point.bpm
        }
    }
    pub fn seconds(self, beat: f64) -> f64 {
        let n = self.segments.partition_point(|s| s.point.beat <= beat);
        if n == 0 {
            return beat * 60. / self.initial;
        }
        let s = self.segments[n - 1];
        self.intro + s.elapsed + (beat - s.point.beat) * 60. / s.point.bpm
    }
    pub fn beat(self, seconds: f64) -> f64 {
        let n = self
            .segments
            .partition_point(|s| self.intro + s.elapsed <= seconds);
        if n == 0 {
            return seconds * self.initial / 60.;
        }
        let s = self.segments[n - 1];
        s.point.beat + (seconds - (self.intro + s.elapsed)) * s.point.bpm / 60.
    }
    pub fn duration(self, from: f64, to: f64) -> f64 {
        if self.segments.is_empty() {
            (to - from) * 60. / self.initial
        } else {
            self.seconds(to) - self.seconds(from)
        }
    }
    pub fn after(self, from: f64, seconds: f64) -> f64 {
        if self.segments.is_empty() {
            from + seconds * self.initial / 60.
        } else {
            self.beat(self.seconds(from) + seconds)
        }
    }
    pub fn frame(self, beat: f64, rate: u32) -> i64 {
        if self.segments.is_empty() {
            return crate::dsp::beat_frame(beat, self.initial, rate);
        }
        (self.seconds(beat) * rate as f64).round() as i64
    }
    pub fn frame_beat(self, frame: i64, rate: u32) -> f64 {
        if self.segments.is_empty() {
            return crate::dsp::frame_beat(frame, self.initial, rate);
        }
        self.beat(frame as f64 / rate as f64)
    }
    fn boundary(self, s: &Segment, rate: u32) -> i64 {
        ((self.intro + s.elapsed) * rate as f64).round() as i64
    }
    /// Local tempo, beat offset and the next sample at which the tempo changes.
    pub(crate) fn at_frame(self, frame: i64, rate: u32) -> (f64, f64, Option<i64>) {
        if self.segments.is_empty() {
            return (self.initial, 0., None);
        }
        let n = self
            .segments
            .partition_point(|s| self.boundary(s, rate) <= frame);
        let next = self.segments.get(n).map(|s| self.boundary(s, rate));
        if n == 0 {
            return (self.initial, 0., next);
        }
        let s = self.segments[n - 1];
        (
            s.point.bpm,
            s.point.beat - (self.intro + s.elapsed) * s.point.bpm / 60.,
            next,
        )
    }
    pub(crate) fn next_event(self, frame: i64, rate: u32) -> Option<i64> {
        let tempo = self.at_frame(frame, rate).2;
        let end = self.bars.at_frame(self, frame, rate).end;
        if end.is_finite() {
            let meter = self.frame(end, rate);
            Some(tempo.map_or(meter, |t| t.min(meter)))
        } else {
            tempo
        }
    }
}

impl Project {
    pub fn timeline(&self) -> Timeline<'_> {
        Timeline {
            bars: self.bars(),
            ..self.tempo_changes.timeline(self.bpm)
        }
    }
    pub fn timed_clip(&mut self, id: Id) -> Result<(Timeline<'_>, &mut Clip)> {
        let timeline = self.tempo_changes.timeline(self.bpm);
        let clip = self
            .tracks
            .iter_mut()
            .flat_map(|t| &mut t.clips)
            .find(|c| c.id == id)
            .context("clip not found")?;
        Ok((timeline, clip))
    }
    pub fn set_bpm(&mut self, bpm: f64) -> Result<()> {
        self.set_tempo(bpm, self.tempo_changes.clone())
    }
    pub fn set_tempo(&mut self, bpm: f64, changes: TempoMap) -> Result<()> {
        ensure!((20.0..=400.0).contains(&bpm), "tempo must be 20–400 BPM");
        if self.bpm == bpm && self.tempo_changes == changes {
            return Ok(());
        }
        let old = self.tempo_changes.timeline(self.bpm);
        let new = changes.timeline(bpm);
        for t in &mut self.tracks {
            for clip in &mut t.clips {
                clip.retime(clip.beat, old, new);
            }
            if !t.takes.is_empty() {
                for clip in Arc::make_mut(&mut t.takes)
                    .iter_mut()
                    .flat_map(|s| &mut s.passes)
                {
                    clip.retime(clip.beat, old, new);
                }
            }
        }
        self.bpm = bpm;
        self.tempo_changes = changes;
        Ok(())
    }
}

impl Clip {
    /// Keep a recorded region, its origin and both fade slopes fixed in
    /// seconds as its beat position or the project's tempo map changes.
    pub(crate) fn retime(&mut self, beat: f64, old: Timeline<'_>, new: Timeline<'_>) {
        if self.is_midi() {
            self.beat = beat;
            return;
        }
        if old.segments.is_empty() && new.segments.is_empty() {
            let ratio = new.initial / old.initial;
            self.length = (self.length * ratio).max(MIN_AUDIO_BEAT);
            for f in self.fades.iter_mut().chain(&mut self.fade_offsets) {
                *f *= ratio;
            }
            self.beat = beat;
            return;
        }
        let end = new.after(beat, old.duration(self.beat, self.end()));
        for (i, direction) in [1., -1.].into_iter().enumerate() {
            let from = if i == 0 { self.beat } else { self.end() };
            let to = if i == 0 { beat } else { end };
            let zero = from - direction * self.fade_offsets[i];
            let origin = new.after(to, old.duration(from, zero));
            let handle = new.after(origin, old.duration(zero, zero + direction * self.fades[i]));
            self.fade_offsets[i] = if self.fade_offsets[i] == 0. {
                0.
            } else {
                (origin - to).abs()
            };
            self.fades[i] = if self.fades[i] == 0. {
                0.
            } else {
                (handle - origin).abs()
            };
        }
        self.beat = beat;
        self.length = (end - beat).max(MIN_AUDIO_BEAT);
    }
    pub fn relocate(&mut self, beat: f64, timeline: Timeline<'_>) {
        if beat != self.beat {
            self.take = None;
            self.retime(beat, timeline, timeline);
        }
    }
}
