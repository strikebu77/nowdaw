//! Whole-arrangement edits. Every source interval is half-open so an event
//! exactly on a cut belongs to the material on its right.
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SectionAction {
    Repeat,
    Insert,
    Delete,
}
impl SectionAction {
    /// Old project intervals and their new starting beats for the preview.
    pub fn layout(self, range: Region) -> impl Iterator<Item = (Region, f64)> {
        pieces(range, self).into_iter().map(|p| {
            (
                Region {
                    start: p.from,
                    end: p.until.min(MAX_BEAT),
                },
                p.target,
            )
        })
    }
}

#[derive(Clone, Copy)]
struct Piece {
    from: f64,
    until: f64,
    target: f64,
}
impl Piece {
    fn contains(self, beat: f64) -> bool {
        self.from <= beat && beat < self.until
    }
    fn at(self, beat: f64) -> f64 {
        if self.target == self.from {
            beat
        } else {
            self.target + (beat - self.from)
        }
    }
    fn crop(self, c: &Clip, source: Timeline<'_>, dest: Timeline<'_>) -> Result<Option<Clip>> {
        let start = self.from.max(c.beat);
        let end = self.until.min(c.end());
        if end - start < MIN_AUDIO_BEAT {
            return Ok(None);
        }
        let mut clip = if start == c.beat && end == c.end() {
            c.clone()
        } else {
            c.slice(start, end, source)
                .with_context(|| format!("the cut on {} would leave less than one tick", c.name))?
        };
        clip.retime(self.at(start), source, dest);
        Ok(Some(clip))
    }
}
fn pieces(range: Region, action: SectionAction) -> Vec<Piece> {
    let Region { start: a, end: b } = range;
    let mut list = Vec::with_capacity(3);
    let mut add = |from, until, target| {
        if until > from {
            list.push(Piece {
                from,
                until,
                target,
            });
        }
    };
    match action {
        SectionAction::Repeat => {
            add(0., b, 0.);
            add(a, b, b);
            add(b, f64::INFINITY, b + range.len());
        }
        SectionAction::Insert => {
            add(0., a, 0.);
            add(a, f64::INFINITY, b);
        }
        SectionAction::Delete => {
            add(0., a, 0.);
            add(b, f64::INFINITY, a);
        }
    }
    list
}

fn clocks(source: &Project, dest: &mut Project, parts: &[Piece]) -> Result<()> {
    let mut tempos = Vec::<TempoPoint>::new();
    let mut meters = Vec::<MeterPoint>::new();
    for &piece in parts {
        let bpm = source.timeline().bpm(piece.from);
        let signature = source.bars().at(piece.from);
        let meter = signature.meter;
        let beat = piece.target;
        if beat == 0. {
            dest.bpm = bpm;
            dest.meter = meter;
        } else {
            let previous = tempos.last().map_or(dest.bpm, |p| p.bpm);
            if previous != bpm || source.tempo_changes.points().any(|p| p.beat == piece.from) {
                tempos.push(TempoPoint { beat, bpm });
            }
            // A downbeat at the old boundary must remain a downbeat even
            // when the edit shortened the preceding bar.
            let previous = meters.last().copied().unwrap_or(MeterPoint {
                beat: 0.,
                meter: dest.meter,
            });
            let phase = (beat - previous.beat) / previous.meter.bar();
            let down = signature.measure(piece.from).start == piece.from;
            if previous.meter != meter
                || (signature.start > 0. && signature.start == piece.from)
                || (down && (phase - phase.round()).abs() > 1e-9)
            {
                meters.push(MeterPoint { beat, meter });
            }
        }
        for point in source
            .tempo_changes
            .points()
            .filter(|p| p.beat > piece.from && p.beat < piece.until)
        {
            tempos.push(TempoPoint {
                beat: piece.at(point.beat),
                ..point
            });
        }
        for point in source
            .meter_changes
            .points()
            .filter(|p| p.beat > piece.from && p.beat < piece.until)
        {
            meters.push(MeterPoint {
                beat: piece.at(point.beat),
                ..point
            });
        }
    }
    dest.tempo_changes = tempos.try_into()?;
    dest.meter_changes = meters.try_into()?;
    Ok(())
}

fn splice_curve(points: &mut Vec<Point>, parts: &[Piece]) {
    let Some(last) = points.last() else {
        return;
    };
    if parts[0].target == 0.
        && parts[0].from == 0.
        && last.beat < parts[0].until
        && parts[1..].iter().all(|s| s.from > last.beat)
    {
        return;
    }
    let mut out = Vec::<Point>::with_capacity(points.len() + 6);
    let mut push = |beat, value| {
        if out.last().is_some_and(|p| p.beat >= beat) {
            out.pop();
        }
        out.push(Point { beat, value });
    };
    for (i, &part) in parts.iter().enumerate() {
        if part.target > 0. || part.from > 0. {
            push(part.target, envelope(points, part.from, 0.));
        }
        for p in points.iter().filter(|p| part.contains(p.beat)) {
            push(part.at(p.beat), p.value);
        }
        if let Some(next) = parts.get(i + 1) {
            let stop = part.at(part.until);
            let value = envelope(points, part.until, 0.);
            // A second point just before a jump prevents the new material
            // from changing the slope of the ramp that leads into it.
            if stop < next.target {
                push(stop, value);
            }
            if value != envelope(points, next.from, 0.) {
                push(next.target.next_down(), value);
            }
        }
    }
    *points = out;
}

fn splice_fx(chain: &mut [Effect], parts: &[Piece]) {
    for fx in chain {
        let controls = fx
            .external
            .iter_mut()
            .flat_map(|x| x.params.iter_mut())
            .map(|p| &mut p.automation);
        for lane in fx.automation.iter_mut().chain(controls) {
            if !lane.is_empty() {
                splice_curve(Arc::make_mut(lane), parts);
            }
        }
    }
}

fn splice_track(
    track: &mut Track,
    parts: &[Piece],
    source: Timeline<'_>,
    dest: Timeline<'_>,
    next: &mut Id,
) -> Result<()> {
    let mut used = HashSet::new();
    let mut assign = |old: Id| {
        if used.insert(old) {
            old
        } else {
            let id = *next;
            *next += 1;
            id
        }
    };
    let clips = std::mem::take(&mut track.clips);
    let takes = std::mem::take(&mut track.takes);
    for &part in parts {
        let mut linked = HashMap::new();
        for set in takes.iter() {
            let mut passes = vec![];
            for pass in &set.passes {
                if let Some(mut item) = part.crop(pass, source, dest)? {
                    item.id = assign(pass.id);
                    linked.insert(pass.id, item.id);
                    passes.push(item);
                }
            }
            if !passes.is_empty() {
                Arc::make_mut(&mut track.takes).push(TakeSet {
                    id: assign(set.id),
                    passes,
                });
            }
        }
        for clip in &clips {
            if let Some(mut item) = part.crop(clip, source, dest)? {
                item.id = assign(clip.id);
                item.take = item.take.and_then(|id| linked.get(&id).copied());
                track.clips.push(item);
            }
        }
    }
    for lane in &mut track.automation {
        splice_curve(lane, parts);
    }
    splice_fx(&mut track.effects, parts);
    Ok(())
}

impl Project {
    /// Repeat a time range directly after itself, insert that much empty
    /// time at its start, or delete it and close the gap across all tracks.
    pub fn arrange(&mut self, range: Region, action: SectionAction) -> Result<()> {
        range.validate()?;
        let parts = pieces(range, action);
        let mut dest = self.clone();
        dest.cycle = if action == SectionAction::Repeat {
            Region {
                start: range.end,
                end: range.end + range.len(),
            }
        } else {
            range
        };
        dest.cycle.validate()?;
        clocks(self, &mut dest, &parts)?;
        let timeline = dest.tempo_changes.timeline(dest.bpm);
        for t in &mut dest.tracks {
            splice_track(t, &parts, self.timeline(), timeline, &mut dest.next_id)?;
        }
        splice_fx(&mut dest.master_fx, &parts);
        dest.markers.clear();
        for part in parts {
            dest.markers.extend(
                self.markers
                    .iter()
                    .filter(|m| part.contains(m.beat))
                    .map(|m| Marker {
                        beat: part.at(m.beat),
                        name: m.name.clone(),
                    }),
            );
        }
        dest.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        ensure!(
            dest.end() <= MAX_BEAT,
            "section would exceed the project length limit"
        );
        dest.validate()?;
        // A series of repeats can grow the manifest exponentially even in
        // a single agent batch. Reject unsavable edits before committing.
        crate::files::check_manifest_size(&dest)?;
        *self = dest;
        Ok(())
    }
}
