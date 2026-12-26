use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;

const UNDO_DEPTH: usize = 96;

/// Identifies a snapshot within a session, including after undo or redo.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Checkpoint(u64);

struct Snapshot {
    label: String,
    state: u64,
    project: Project,
}

/// A single transaction boundary shared by interactive gestures and machine commands.
/// State IDs identify saved snapshots. Revisions never go backwards, even on undo.
pub struct Session {
    project: Project,
    revision: u64,
    state: u64,
    saved: Option<u64>,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    gesture: Option<Snapshot>,
}
impl Session {
    pub fn new(project: Project) -> Result<Self> {
        project.validate()?;
        Ok(Self {
            project,
            revision: 0,
            state: 0,
            saved: Some(0),
            undo: VecDeque::new(),
            redo: vec![],
            gesture: None,
        })
    }
    pub fn project(&self) -> &Project {
        &self.project
    }
    /// An independent snapshot for background work with the same revision.
    /// Share source recordings and MIDI data without copying the undo history.
    pub fn fork(&self) -> Self {
        Self {
            project: self.project.clone(),
            revision: self.revision,
            state: self.state,
            saved: self.saved,
            undo: VecDeque::new(),
            redo: Vec::new(),
            gesture: None,
        }
    }
    pub fn into_project(self) -> Project {
        self.project
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn dirty(&self) -> bool {
        self.saved != Some(self.state)
    }
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.state);
    }
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint(self.state)
    }
    /// A background write may complete after more edits. Only the snapshot
    /// passed to the writer can be marked clean.
    pub fn saved_checkpoint(&mut self, checkpoint: Checkpoint) {
        self.saved = Some(checkpoint.0);
    }
    pub fn mark_unsaved(&mut self) {
        self.saved = None;
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|s| s.label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }
    pub fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }
    pub fn replace(&mut self, project: Project) -> Result<()> {
        project.validate()?;
        self.project = project;
        self.revision += 1;
        self.state = self.revision;
        self.mark_saved();
        self.gesture = None;
        self.undo.clear();
        self.redo.clear();
        Ok(())
    }
    pub fn edit<T>(
        &mut self,
        label: impl Into<String>,
        op: impl FnOnce(&mut Project) -> Result<T>,
    ) -> Result<T> {
        self.finish();
        let mut next = self.project.clone();
        let result = op(&mut next)?;
        next.validate()?;
        self.begin(label);
        self.install(next);
        self.finish();
        Ok(result)
    }
    pub fn begin(&mut self, label: impl Into<String>) {
        self.finish();
        self.gesture = Some(Snapshot {
            label: label.into(),
            state: self.state,
            project: self.project.clone(),
        });
    }
    /// Recompute a drag from the original, so snapping and rounding never accumulate.
    pub fn preview(&mut self, op: impl FnOnce(&mut Project) -> Result<()>) -> Result<()> {
        let mut next = self
            .gesture
            .as_ref()
            .context("no gesture in progress")?
            .project
            .clone();
        op(&mut next)?;
        next.validate()?;
        self.install(next);
        Ok(())
    }
    fn install(&mut self, project: Project) {
        self.project = project;
        self.revision += 1;
        self.state = self.revision;
    }
    pub fn finish(&mut self) {
        if let Some(before) = self.gesture.take().filter(|s| s.state != self.state) {
            if self.undo.len() == UNDO_DEPTH {
                self.undo.pop_front();
            }
            self.undo.push_back(before);
            self.redo.clear();
        }
    }
    pub fn cancel(&mut self) {
        if let Some(before) = self.gesture.take().filter(|s| s.state != self.state) {
            self.restore(before);
        }
    }
    fn restore(&mut self, mut other: Snapshot) -> Snapshot {
        self.revision += 1;
        std::mem::swap(&mut self.project, &mut other.project);
        std::mem::swap(&mut self.state, &mut other.state);
        other
    }
    pub fn undo(&mut self) -> bool {
        self.finish();
        if let Some(s) = self.undo.pop_back() {
            let other = self.restore(s);
            self.redo.push(other);
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self) -> bool {
        self.finish();
        if let Some(s) = self.redo.pop() {
            let other = self.restore(s);
            self.undo.push_back(other);
            true
        } else {
            false
        }
    }
    pub fn check_revision(&self, revision: Option<u64>) -> Result<()> {
        if let Some(r) = revision {
            ensure!(
                self.revision == r,
                "revision conflict: expected {r}, current {}",
                self.revision
            );
        }
        ensure!(!self.in_gesture(), "interactive edit in progress");
        Ok(())
    }
    pub fn apply(&mut self, batch: &Batch) -> Result<Vec<Option<Id>>> {
        self.apply_ops(
            batch.ops.iter(),
            batch.label.as_deref(),
            batch.if_revision,
            batch.dry_run,
            |p, op, _| op.apply(p),
        )
    }

    pub(crate) fn apply_ops<T>(
        &mut self,
        ops: impl ExactSizeIterator<Item = T>,
        label: Option<&str>,
        if_revision: Option<u64>,
        dry_run: bool,
        apply: impl Fn(&mut Project, T, &[Option<Id>]) -> Result<Option<Id>>,
    ) -> Result<Vec<Option<Id>>> {
        self.check_revision(if_revision)?;
        ensure!(
            (1..=MAX_OPS).contains(&ops.len()),
            "expected between 1 and 4096 operations"
        );
        let run = |p: &mut Project| -> Result<_> {
            let mut ids = Vec::with_capacity(ops.len());
            for (i, op) in ops.enumerate() {
                let id = apply(p, op, &ids).with_context(|| format!("operation {}", i + 1))?;
                ids.push(id);
            }
            Ok(ids)
        };
        if dry_run {
            let mut p = self.project.clone();
            let ids = run(&mut p)?;
            p.validate()?;
            Ok(ids)
        } else {
            self.edit(label.unwrap_or("Agent edit"), run)
        }
    }
}

pub(crate) const MAX_OPS: usize = 4096;

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch<T = Edit> {
    pub ops: Vec<T>,
    #[serde(default)]
    pub if_revision: Option<u64>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(schemars::JsonSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Project {
        name: Option<String>,
        bpm: Option<f64>,
        meter: Option<Meter>,
        cycle: Option<Region>,
        master_db: Option<f32>,
    },
    TempoMap {
        bpm: f64,
        changes: Vec<TempoPoint>,
    },
    MeterMap {
        meter: Meter,
        changes: Vec<MeterPoint>,
    },
    Arrange {
        range: Region,
        action: SectionAction,
    },
    MapSample {
        track: Id,
        key: Option<u8>,
        asset: Option<Id>,
        zone: Option<SampleZone>,
    },
    SampleClip {
        clip: Id,
        #[serde(default)]
        kit: bool,
    },
    Marker {
        beat: f64,
        name: Option<String>,
    },
    AddTrack {
        name: String,
        voice: Voice,
        color: Option<usize>,
    },
    DeleteTrack {
        track: Id,
    },
    Route {
        track: Id,
        output: Id,
    },
    Group {
        tracks: Vec<Id>,
        name: String,
    },
    DuplicateTrack {
        track: Id,
    },
    MoveTrack {
        track: Id,
        index: usize,
    },
    Mix {
        track: Id,
        name: Option<String>,
        color: Option<usize>,
        volume_db: Option<f32>,
        pan: Option<f32>,
        mute: Option<bool>,
        solo: Option<bool>,
        armed: Option<bool>,
        input: Option<Channels>,
        input_pair: Option<u8>,
        /// External MIDI input channel 1–16, or 0 for all.
        midi_channel: Option<u8>,
        reverb: Option<f32>,
        delay: Option<f32>,
    },
    Instrument {
        track: Id,
        voice: Option<Voice>,
        attack: Option<f32>,
        release: Option<f32>,
        tone: Option<f32>,
        detune: Option<f32>,
        sample: Option<Id>,
        root: Option<u8>,
    },
    Midi {
        track: Id,
        beat: f64,
        length: f64,
        name: String,
        #[serde(default)]
        notes: Vec<Note>,
    },
    Audio {
        track: Id,
        beat: f64,
        asset: Id,
    },
    Crossfade {
        clips: Vec<Id>,
        milliseconds: Option<f64>,
        curve: Option<FadeCurve>,
    },
    MidiControllers {
        clip: Id,
        events: Vec<ControlChange>,
    },
    Notes {
        clip: Id,
        notes: Vec<Note>,
        #[serde(default)]
        append: bool,
    },
    KeySignature {
        key: Option<MusicalKey>,
    },
    TransformNotes {
        clip: Id,
        indices: Option<Vec<usize>>,
        transform: NoteTransform,
    },
    Quantize {
        clip: Id,
        grid: f64,
        strength: Option<f64>,
        swing: Option<f64>,
    },
    MoveClip {
        clip: Id,
        track: Option<Id>,
        beat: f64,
        #[serde(default)]
        copy: bool,
    },
    Trim {
        clip: Id,
        start: f64,
        end: f64,
    },
    Split {
        clip: Id,
        beat: f64,
    },
    DeleteClip {
        clip: Id,
    },
    PromoteTake {
        track: Id,
        take: Id,
        range: Option<Region>,
    },
    KeepComp {
        track: Id,
        set: Id,
    },
    Clip {
        clip: Id,
        name: Option<String>,
        gain_db: Option<f32>,
        transpose: Option<i8>,
        fades: Option<[f64; 2]>,
        muted: Option<bool>,
        speed: Option<f64>,
        channels: Option<Channels>,
        reverse: Option<bool>,
    },
    Automation {
        track: Id,
        lane: Lane,
        points: Vec<Point>,
    },
    EffectAutomation {
        track: Id,
        effect: Id,
        control: ControlId,
        points: Vec<Point>,
    },
    AddEffect {
        track: Id,
        kind: FxKind,
        params: Option<[f32; 4]>,
    },
    Effect {
        track: Id,
        effect: Id,
        enabled: Option<bool>,
        params: Option<[f32; 4]>,
    },
    Sidechain {
        track: Id,
        effect: Id,
        source: Option<Id>,
    },
    ResetEffect {
        track: Id,
        effect: Id,
    },
    MoveEffect {
        track: Id,
        effect: Id,
        index: usize,
    },
    DeleteEffect {
        track: Id,
        effect: Id,
    },
    PluginParameter {
        track: Id,
        effect: Id,
        parameter: u32,
        value: f64,
    },
}
fn set<T: Clone>(target: &mut T, value: &Option<T>) {
    if let Some(v) = value {
        *target = v.clone();
    }
}
fn reorder<T>(items: &mut Vec<T>, from: usize, to: usize) -> Result<()> {
    ensure!(from < items.len() && to < items.len(), "invalid index");
    let item = items.remove(from);
    items.insert(to, item);
    Ok(())
}
impl Edit {
    /// Apply to a draft project. Use Session::apply for atomicity and validation.
    pub fn apply(&self, p: &mut Project) -> Result<Option<Id>> {
        let mut created = None;
        match self {
            Self::Project {
                name,
                bpm,
                meter,
                cycle,
                master_db,
            } => {
                set(&mut p.name, name);
                if let Some(b) = bpm {
                    p.set_bpm(*b)?;
                }
                set(&mut p.meter, meter);
                set(&mut p.cycle, cycle);
                set(&mut p.master_db, master_db);
            }
            Self::TempoMap { bpm, changes } => p.set_tempo(*bpm, changes.clone().try_into()?)?,
            Self::MeterMap { meter, changes } => {
                ensure!(meter.valid(), "invalid initial time signature");
                p.meter_changes = changes.clone().try_into()?;
                p.meter = *meter;
            }
            Self::Arrange { range, action } => p.arrange(*range, *action)?,
            Self::MapSample {
                track,
                key,
                asset,
                zone,
            } => p.map_sample(*track, *key, *asset, *zone)?,
            Self::SampleClip { clip, kit } => created = Some(p.sample_clip(*clip, *kit)?),
            Self::Marker { beat, name } => {
                p.markers.retain(|m| (m.beat - beat).abs() >= MIN_BEAT);
                if let Some(name) = name {
                    p.markers.push(Marker {
                        beat: *beat,
                        name: name.clone(),
                    });
                }
                p.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            }
            Self::AddTrack { name, voice, color } => {
                let id = p.add_track(name, *voice);
                set(&mut p.track_mut(id)?.color, color);
                created = Some(id);
            }
            Self::DeleteTrack { track } => p.remove_track(*track)?,
            Self::Route { track, output } => p.route(*track, *output)?,
            Self::Group { tracks, name } => created = Some(p.group(tracks, name)?),
            Self::DuplicateTrack { track } => {
                let mut t = p.track(*track)?.clone();
                t.id = p.id();
                t.armed = false;
                t.solo = false;
                t.name.push_str(" copy");
                t.duplicate_passes(p);
                for c in &mut t.clips {
                    c.id = p.id();
                }
                for f in &mut t.effects {
                    f.id = p.id();
                }
                created = Some(t.id);
                let i = p
                    .tracks
                    .iter()
                    .position(|t| t.id == *track)
                    .context("track not found")?;
                p.tracks.insert(i + 1, t);
            }
            Self::MoveTrack { track, index } => {
                let from = p
                    .tracks
                    .iter()
                    .position(|t| t.id == *track)
                    .context("track not found")?;
                reorder(&mut p.tracks, from, *index)?;
            }
            Self::Mix {
                track,
                name,
                color,
                volume_db,
                pan,
                mute,
                solo,
                armed,
                input,
                input_pair,
                midi_channel,
                reverb,
                delay,
            } => {
                let t = p.track_mut(*track)?;
                set(&mut t.name, name);
                set(&mut t.color, color);
                set(&mut t.volume_db, volume_db);
                set(&mut t.pan, pan);
                set(&mut t.mute, mute);
                set(&mut t.solo, solo);
                set(&mut t.armed, armed);
                ensure!(
                    (input.is_none() && input_pair.is_none()) || t.is_audio(),
                    "input channels require an audio track"
                );
                set(&mut t.input, input);
                set(&mut t.input_pair, input_pair);
                ensure!(
                    midi_channel.is_none() || t.is_instrument(),
                    "MIDI input requires an instrument"
                );
                set(&mut t.midi_channel, midi_channel);
                set(&mut t.sends[0], reverb);
                set(&mut t.sends[1], delay);
            }
            Self::Instrument {
                track,
                voice,
                attack,
                release,
                tone,
                detune,
                sample,
                root,
            } => {
                ensure!(
                    !p.track(*track)?.is_bus() && *voice != Some(Voice::Bus),
                    "create a dedicated mix bus"
                );
                let i = &mut p.track_mut(*track)?.instrument;
                if let Some(v) = voice {
                    *i = Instrument::new(*v);
                }
                set(&mut i.attack, attack);
                set(&mut i.release, release);
                set(&mut i.tone, tone);
                set(&mut i.detune, detune);
                if let Some(s) = sample {
                    i.sample = Some(*s);
                    i.zone = Default::default();
                }
                set(&mut i.root, root);
            }
            Self::Midi {
                track,
                beat,
                length,
                name,
                notes,
            } => {
                let id = p.id();
                p.track_mut(*track)?.clips.push(Clip::midi(
                    id,
                    name.clone(),
                    *beat,
                    *length,
                    notes.clone(),
                ));
                created = Some(id);
            }
            Self::Audio { track, beat, asset } => {
                created = Some(p.add_audio(*track, *beat, *asset)?)
            }
            Self::Crossfade {
                clips,
                milliseconds,
                curve,
            } => p.crossfade(clips, milliseconds.unwrap_or(10.), *curve)?,
            Self::MidiControllers { clip, events } => {
                p.clip_mut(*clip)?.set_controllers(events.clone())?
            }
            Self::Notes {
                clip,
                notes,
                append,
            } => {
                let c = p.clip_mut(*clip)?;
                if *append {
                    c.notes_mut()?.extend(notes);
                } else {
                    ensure!(c.is_midi(), "not a MIDI clip");
                    c.content = Content::Midi {
                        offset: 0.,
                        notes: Arc::new(notes.clone()),
                        controllers: controller_slice(c.controllers(), c.offset(), c.length).into(),
                    };
                }
            }
            Self::KeySignature { key } => p.key = *key,
            Self::TransformNotes {
                clip,
                indices,
                transform,
            } => {
                let key = p.key;
                let (timeline, c) = p.timed_clip(*clip)?;
                c.transform_notes(indices.as_deref(), *transform, timeline, key)?;
            }
            Self::Quantize {
                clip,
                grid,
                strength,
                swing,
            } => p
                .clip_mut(*clip)?
                .quantize(*grid, strength.unwrap_or(1.), swing.unwrap_or(0.))?,
            Self::MoveClip {
                clip,
                track,
                beat,
                copy,
            } => {
                let to = track.unwrap_or(p.owner(*clip)?);
                let id = p.move_clip(*clip, to, *beat, *copy)?;
                if *copy {
                    created = Some(id);
                }
            }
            Self::Trim { clip, start, end } => {
                let (timeline, c) = p.timed_clip(*clip)?;
                c.trim(*start, *end, timeline)?;
            }
            Self::Split { clip, beat } => created = Some(p.split(*clip, *beat)?),
            Self::PromoteTake { track, take, range } => {
                created = Some(p.promote_take(*track, *take, *range)?)
            }
            Self::KeepComp { track, set } => p.keep_comp(*track, *set)?,
            Self::DeleteClip { clip } => {
                let from = p.owner(*clip)?;
                p.track_mut(from)?.clips.retain(|c| c.id != *clip);
            }
            Self::Clip {
                clip,
                name,
                gain_db,
                transpose,
                fades,
                muted,
                speed,
                channels,
                reverse,
            } => {
                let (timeline, c) = p.timed_clip(*clip)?;
                set(&mut c.name, name);
                set(&mut c.gain_db, gain_db);
                set(&mut c.transpose, transpose);
                if let Some(values) = fades {
                    ensure!(
                        values.iter().all(|v| (0.0..=c.length).contains(v)),
                        "fade must fit inside the clip"
                    );
                    c.fades = *values;
                    c.fade_offsets = [0.; 2];
                }
                set(&mut c.muted, muted);
                if let Content::Audio {
                    speed: s,
                    channels: mode,
                    reverse: r,
                    ..
                } = &mut c.content
                {
                    set(s, speed);
                    set(mode, channels);
                    if reverse.is_some_and(|v| v != *r) {
                        c.reverse(timeline)?;
                    }
                } else {
                    ensure!(
                        speed.is_none() && reverse.is_none() && channels.is_none(),
                        "audio controls require an audio clip"
                    );
                }
            }
            Self::Automation {
                track,
                lane,
                points,
            } => p.track_mut(*track)?.automation[*lane as usize] = points.clone(),
            Self::EffectAutomation {
                track,
                effect,
                control,
                points,
            } => {
                *p.effect_mut(*track, *effect)?.curve_mut(*control)? = points.clone();
            }
            Self::AddEffect {
                track,
                kind,
                params,
            } => {
                ensure!(
                    !kind.is_external(),
                    "add external plugins in the desktop app"
                );
                let mut f = Effect::new(p.id(), *kind);
                set(&mut f.params, params);
                created = Some(f.id);
                p.fx_mut(*track)?.push(f);
            }
            Self::Effect {
                track,
                effect,
                enabled,
                params,
            } => {
                let f = p
                    .fx_mut(*track)?
                    .iter_mut()
                    .find(|f| f.id == *effect)
                    .context("insert not found")?;
                set(&mut f.enabled, enabled);
                set(&mut f.params, params);
            }
            Self::Sidechain {
                track,
                effect,
                source,
            } => {
                ensure!(
                    p.effect(*track, *effect)?.kind == FxKind::Compressor,
                    "choose a compressor"
                );
                if let Some(id) = source {
                    ensure!(
                        p.can_sidechain(*track, *id),
                        "invalid or circular sidechain"
                    );
                }
                p.effect_mut(*track, *effect)?.sidechain = *source;
            }
            Self::ResetEffect { track, effect } => {
                let f = p
                    .fx_mut(*track)?
                    .iter_mut()
                    .find(|f| f.id == *effect)
                    .context("insert not found")?;
                f.enabled = true;
                f.params = f.kind.defaults();
                f.sidechain = None;
                if let Some(ext) = &mut f.external {
                    ext.state = None;
                    for param in &mut ext.params {
                        if let Some(value) = param.default_value {
                            param.value = value;
                        }
                    }
                }
            }
            Self::MoveEffect {
                track,
                effect,
                index,
            } => {
                let chain = p.fx_mut(*track)?;
                let from = chain
                    .iter()
                    .position(|f| f.id == *effect)
                    .context("insert not found")?;
                reorder(chain, from, *index)?;
            }
            Self::DeleteEffect { track, effect } => {
                let chain = p.fx_mut(*track)?;
                let at = chain
                    .iter()
                    .position(|f| f.id == *effect)
                    .context("insert not found")?;
                chain.remove(at);
            }
            Self::PluginParameter {
                track,
                effect,
                parameter,
                value,
            } => {
                let ext = p
                    .fx_mut(*track)?
                    .iter_mut()
                    .find(|f| f.id == *effect)
                    .and_then(|f| f.external.as_mut())
                    .context("external insert not found")?;
                let param = ext
                    .params
                    .iter_mut()
                    .find(|p| p.id == *parameter)
                    .context("parameter not found")?;
                param.value = if param.stepped { value.round() } else { *value };
            }
        }
        Ok(created)
    }
}
