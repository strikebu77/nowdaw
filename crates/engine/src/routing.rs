//! Audio outputs and compressor detectors form an acyclic signal graph.
//! Sources precede consumers, including the inputs of a bus used as a key.
use crate::{Effect, FxKind, Id, MAX_TRACKS, Project, Track, Voice};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;

pub(crate) struct Routing {
    pub output: [Option<usize>; MAX_TRACKS],
    pub order: Vec<usize>,
    pub audible: [bool; MAX_TRACKS],
    pub process: [bool; MAX_TRACKS],
    pub key: [bool; MAX_TRACKS],
}
const _: () = assert!(MAX_TRACKS <= u128::BITS as usize);

fn sources(tracks: &[Track], effects: &[Effect], only_enabled: bool) -> Result<u128> {
    let mut keys = 0;
    for fx in effects {
        if let Some(id) = fx.sidechain {
            ensure!(
                fx.kind == FxKind::Compressor,
                "only compressors have sidechain inputs"
            );
            let i = tracks
                .iter()
                .position(|t| t.id == id)
                .context("missing sidechain source")?;
            if fx.enabled || !only_enabled {
                keys |= 1u128 << i;
            }
        }
    }
    Ok(keys)
}

impl Routing {
    pub fn new(p: &Project) -> Result<Self> {
        let tracks = &p.tracks;
        ensure!(tracks.len() <= MAX_TRACKS, "too many tracks");
        let mut output = [None; MAX_TRACKS];
        let mut depth = [0; MAX_TRACKS];
        let mut audible = [false; MAX_TRACKS];
        let mut inputs = [0u128; MAX_TRACKS];
        let mut detectors = [0u128; MAX_TRACKS];
        for (i, t) in tracks.iter().enumerate() {
            detectors[i] = sources(tracks, &t.effects, false)?;
            if t.output != 0 {
                let j = tracks
                    .iter()
                    .position(|bus| bus.id == t.output && bus.is_bus())
                    .context("track output must be a mix bus or the master")?;
                output[i] = Some(j);
                inputs[j] |= 1u128 << i;
            }
        }
        let solo = tracks.iter().any(|t| t.solo);
        for (i, t) in tracks.iter().enumerate() {
            let mut active = !solo || t.solo;
            let mut muted = t.mute;
            let mut current = output[i];
            while let Some(j) = current {
                depth[i] += 1;
                ensure!(depth[i] < tracks.len(), "feedback loop in bus routing");
                active |= tracks[j].solo;
                muted |= tracks[j].mute;
                current = output[j];
            }
            if active && !muted {
                audible[i] = true;
                // Solo needs the entire output path, but must not unmute
                // unrelated siblings on a shared bus.
                let mut current = output[i];
                while let Some(j) = current {
                    audible[j] = true;
                    current = output[j];
                }
            }
        }
        let mut pending: Vec<_> = (0..tracks.len()).collect();
        pending.sort_by_key(|&i| std::cmp::Reverse(depth[i]));
        let mut ready = 0u128;
        let mut order = Vec::with_capacity(tracks.len());
        while !pending.is_empty() {
            let before = pending.len();
            pending.retain(|&i| {
                if (inputs[i] | detectors[i]) & !ready != 0 {
                    return true;
                }
                ready |= 1u128 << i;
                order.push(i);
                false
            });
            ensure!(
                before != pending.len(),
                "feedback loop in sidechain routing"
            );
        }
        // Tap after inserts, before mute, pan and sends. A muted key can
        // drive a compressor without leaking into a solo or printed stem.
        let mut process = audible;
        let mut keys = sources(tracks, &p.master_fx, true)?;
        let mut key = [false; MAX_TRACKS];
        for &i in order.iter().rev() {
            key[i] = keys & (1u128 << i) != 0;
            process[i] |= key[i]
                || output[i]
                    .is_some_and(|parent| process[parent] && !audible[parent] && !tracks[i].mute);
            if process[i] && detectors[i] != 0 {
                keys |= sources(tracks, &tracks[i].effects, true)?;
            }
        }
        Ok(Self {
            output,
            order,
            audible,
            process,
            key,
        })
    }
}
impl Track {
    pub fn is_bus(&self) -> bool {
        self.instrument.voice == Voice::Bus
    }
    pub fn is_instrument(&self) -> bool {
        !self.is_audio() && !self.is_bus()
    }
    pub fn accepts(&self, midi: bool) -> bool {
        !self.is_bus() && self.is_audio() != midi
    }
}

impl Project {
    /// Audibility by track index, including upstream mutes and bus solos.
    pub fn audibility(&self) -> [bool; MAX_TRACKS] {
        Routing::new(self).map_or([false; MAX_TRACKS], |r| r.audible)
    }

    /// Check the entire proposed output path, including malformed projects.
    pub fn can_route(&self, track: Id, output: Id) -> bool {
        self.track(track).is_ok()
            && (output == 0
                || (self.track(output).is_ok_and(Track::is_bus) && !self.depends_on(track, output)))
    }

    pub fn can_sidechain(&self, target: Id, source: Id) -> bool {
        self.track(source).is_ok()
            && (target == 0 || (self.track(target).is_ok() && !self.depends_on(source, target)))
    }

    fn depends_on(&self, from: Id, wanted: Id) -> bool {
        let mut pending = vec![from];
        let mut visited = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if id == wanted {
                return true;
            }
            if visited.insert(id)
                && let Ok(t) = self.track(id)
            {
                pending.extend(t.effects.iter().filter_map(|f| f.sidechain));
                if t.is_bus() {
                    pending.extend(self.tracks.iter().filter(|t| t.output == id).map(|t| t.id));
                }
            }
        }
        false
    }

    pub fn route(&mut self, track: Id, output: Id) -> Result<()> {
        ensure!(
            self.can_route(track, output),
            "choose a mix bus or the master without creating a feedback loop"
        );
        self.track_mut(track)?.output = output;
        Ok(())
    }

    /// Insert a unity-gain bus between sibling tracks and their shared output.
    pub fn group(&mut self, tracks: &[Id], name: &str) -> Result<Id> {
        let id = *tracks.first().context("select tracks to group")?;
        let output = self.track(id)?.output;
        let mut ids = BTreeSet::new();
        for &id in tracks {
            ensure!(ids.insert(id), "duplicate group member");
            ensure!(
                self.track(id)?.output == output,
                "group tracks that share an output"
            );
        }
        ensure!(self.tracks.len() < MAX_TRACKS, "no room for a new bus");
        let bus = self.add_track(name, Voice::Bus);
        self.track_mut(bus)?.output = output;
        for &id in tracks {
            self.track_mut(id)?.output = bus;
        }
        let last = self
            .tracks
            .iter()
            .rposition(|t| ids.contains(&t.id))
            .unwrap();
        let track = self.tracks.pop().unwrap();
        self.tracks.insert(last + 1, track);
        Ok(bus)
    }

    pub fn remove_track(&mut self, track: Id) -> Result<()> {
        let output = self.track(track)?.output;
        self.tracks.retain(|t| t.id != track);
        for fx in self
            .tracks
            .iter_mut()
            .flat_map(|t| &mut t.effects)
            .chain(&mut self.master_fx)
        {
            if fx.sidechain == Some(track) {
                fx.sidechain = None;
            }
        }
        for t in &mut self.tracks {
            if t.output == track {
                t.output = output;
            }
        }
        Ok(())
    }

    /// Retain the selected channel and its upstream subtree. For a stem or
    /// solo export include the downstream bus chain as well. A bounce in
    /// place stops at the selected channel and rejoins the same bus later.
    pub fn isolate(&mut self, track: Id, include_parents: bool) -> Result<()> {
        let routes = Routing::new(self)?;
        let selected = self
            .tracks
            .iter()
            .position(|t| t.id == track)
            .context("track not found")?;
        let mut keep = [false; MAX_TRACKS];
        keep[selected] = true;
        for &i in routes.order.iter().rev() {
            if let Some(parent) = routes.output[i] {
                keep[i] |= keep[parent];
            }
        }
        if !include_parents {
            self.tracks[selected].output = 0;
        }
        let mut next = Some(selected);
        while let Some(i) = next {
            keep[i] = true;
            self.tracks[i].mute = false;
            next = routes.output[i].filter(|_| include_parents);
        }
        let mut extra = sources(&self.tracks, &self.master_fx, false)?;
        for &i in routes.order.iter().rev() {
            if routes.output[i].is_some_and(|j| extra & (1u128 << j) != 0 && !keep[j]) {
                extra |= 1u128 << i;
            }
            if keep[i] || extra & (1u128 << i) != 0 {
                extra |= sources(&self.tracks, &self.tracks[i].effects, false)?;
            }
        }
        let mut index = 0;
        self.tracks.retain_mut(|t| {
            let hidden = !keep[index] && extra & (1u128 << index) != 0;
            let retain = keep[index] || hidden;
            if hidden && routes.output[index].is_none_or(|i| keep[i] || extra & (1u128 << i) == 0) {
                t.mute = true;
                t.output = 0;
            }
            index += 1;
            t.solo = false;
            retain
        });
        Ok(())
    }
}
