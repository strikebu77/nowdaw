//! Loop recordings retain immutable source passes. The audible comp is
//! composed of ordinary editable clips linked back to a source pass.
use crate::{Clip, Id, MAX_BEAT, MIN_BEAT, Project, Region, Track};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

pub const MAX_PASSES: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TakeSet {
    pub id: Id,
    pub passes: Vec<Clip>,
}
impl TakeSet {
    pub fn range(&self) -> Region {
        let start = self.passes.iter().map(|c| c.beat).fold(MAX_BEAT, f64::min);
        let end = self.passes.iter().map(Clip::end).fold(0., f64::max);
        Region { start, end }
    }
    pub fn contains(&self, take: Id) -> bool {
        self.passes.iter().any(|c| c.id == take)
    }
}
impl Track {
    pub fn passes(&self) -> impl Iterator<Item = &Clip> {
        self.takes.iter().flat_map(|set| &set.passes)
    }
    pub(crate) fn duplicate_passes(&mut self, project: &mut Project) {
        if self.takes.is_empty() {
            return;
        }
        let mut ids = BTreeMap::new();
        for set in Arc::make_mut(&mut self.takes) {
            set.id = project.id();
            for c in &mut set.passes {
                let fresh = project.id();
                ids.insert(c.id, fresh);
                c.id = fresh;
            }
        }
        for c in &mut self.clips {
            c.take = c.take.and_then(|id| ids.get(&id).copied());
        }
    }
}

impl Project {
    /// Add a pass set, selecting a single pass in the arrangement without
    /// disturbing unrelated material on the track.
    pub fn add_takes(&mut self, track: Id, mut passes: Vec<Clip>, active: usize) -> Result<Id> {
        ensure!(
            active < passes.len() && passes.len() <= MAX_PASSES,
            "invalid take set"
        );
        let target = self.track(track)?;
        ensure!(
            passes.iter().all(|c| target.accepts(c.is_midi())),
            "take type must match track"
        );
        let id = self.id();
        for c in &mut passes {
            c.id = self.id();
            c.take = None;
        }
        let mut clip = passes[active].clone();
        clip.take = Some(clip.id);
        clip.id = self.id();
        let visible = clip.id;
        let t = self.track_mut(track)?;
        Arc::make_mut(&mut t.takes).push(TakeSet { id, passes });
        t.clips.push(clip);
        Ok(visible)
    }
    pub fn promote_take(&mut self, track: Id, take: Id, range: Option<Region>) -> Result<Id> {
        let set = self
            .track(track)?
            .takes
            .iter()
            .find(|set| set.contains(take))
            .context("unknown take")?;
        let mut clip = set.passes.iter().find(|c| c.id == take).unwrap().clone();
        let region = range.unwrap_or(Region {
            start: clip.beat,
            end: clip.end(),
        });
        region.validate()?;
        ensure!(
            region.start >= clip.beat - 1e-9
                && region.end <= clip.end() + 1e-9
                && region.len() >= MIN_BEAT,
            "choose a section inside the take"
        );
        // Clear only the comp of this recording, including muted fragments.
        // Overdubs and earlier takes at the same time are independent.
        let members: HashSet<_> = set.passes.iter().map(|c| c.id).collect();
        self.clear_matching(track, region, |c| {
            c.take.is_some_and(|id| members.contains(&id))
        })?;
        if range.is_some() {
            clip = clip.slice(region.start, region.end, self.timeline())?;
        }
        let id = self.id();
        clip.id = id;
        clip.take = Some(take);
        self.track_mut(track)?.clips.push(clip);
        Ok(id)
    }
    /// Detach the audible clips. Source audio remains in the media pool.
    pub fn keep_comp(&mut self, track: Id, set: Id) -> Result<()> {
        let t = self.track_mut(track)?;
        let index = t
            .takes
            .iter()
            .position(|g| g.id == set)
            .context("take set not found")?;
        let removed = Arc::make_mut(&mut t.takes).remove(index);
        for c in &mut t.clips {
            if c.take.is_some_and(|id| removed.contains(id)) {
                c.take = None;
            }
        }
        Ok(())
    }
}
