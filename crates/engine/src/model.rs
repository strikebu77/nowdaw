use crate::{TempoMap, Timeline};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

pub type Id = u64;
pub type Frame = [f32; 2];
pub const VERSION: u32 = 1;
pub const MAX_TRACKS: usize = 96;
pub const MAX_INPUT_PAIRS: usize = 8;
pub const MAX_BEAT: f64 = 1_000_000.0;
pub const MIN_BEAT: f64 = 1.0 / 960.0;
// At the slowest tempo the shortest supported sample is 8.68e-7 beats.
// Keep sub-frame edges for resampling without permitting zero-width clips.
pub(crate) const MIN_AUDIO_BEAT: f64 = 1e-8;
pub const MAX_INSERTS: usize = 16;
pub const MAX_FRAMES: usize = 100_000_000;
pub const COLORS: [u32; 10] = [
    0xab92ff, 0xff9f71, 0x5de2bd, 0x77b5ff, 0xf385b3, 0xecc769, 0x71d6e7, 0xd0a6ff, 0x9bd876,
    0xff7977,
];

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meter {
    pub beats: u8,
    pub unit: u8,
}
impl Default for Meter {
    fn default() -> Self {
        Self { beats: 4, unit: 4 }
    }
}
impl Meter {
    pub fn bar(self) -> f64 {
        self.beats as f64 * self.pulse()
    }
    pub fn pulse(self) -> f64 {
        4.0 / self.unit as f64
    }
    pub fn position(self, beat: f64) -> (u64, u64, u64) {
        let ticks = ((beat.max(0.0) / self.pulse()) * 960.).floor() as u64;
        (
            ticks / (self.beats as u64 * 960) + 1,
            ticks / 960 % self.beats as u64 + 1,
            ticks % 960,
        )
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub start: f64,
    pub end: f64,
}
impl Region {
    pub fn len(self) -> f64 {
        self.end - self.start
    }
    pub fn is_empty(self) -> bool {
        self.end <= self.start
    }
    pub fn validate(self) -> Result<()> {
        self.validate_span(MIN_BEAT)
    }
    fn validate_span(self, minimum: f64) -> Result<()> {
        ensure!(
            self.start >= 0. && self.end <= MAX_BEAT && self.len() >= minimum,
            "invalid time range"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub beat: f64,
    pub name: String,
}

/// A recording can be shared by two mono tracks without duplicating PCM.
#[derive(
    schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Channels {
    #[default]
    Stereo,
    Left,
    Right,
}
impl Channels {
    #[inline]
    pub fn map(self, input: Frame) -> Frame {
        match self {
            Self::Stereo => input,
            Self::Left => [input[0]; 2],
            Self::Right => [input[1]; 2],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sample {
    pub name: String,
    pub rate: u32,
    #[serde(skip)]
    pub frames: Arc<Vec<Frame>>,
    #[serde(skip)]
    peaks: Arc<crate::Waveform>,
}
impl Sample {
    pub fn new(name: String, rate: u32, frames: Vec<Frame>) -> Result<Self> {
        ensure!((8_000..=384_000).contains(&rate), "unsupported sample rate");
        ensure!(
            !frames.is_empty() && frames.len() <= MAX_FRAMES,
            "empty or oversized audio"
        );
        ensure!(
            frames
                .iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() <= 128.0),
            "invalid PCM sample"
        );
        let mut peaks = crate::Waveform::default();
        peaks.extend(&frames);
        Ok(Self {
            name,
            rate,
            frames: Arc::new(frames),
            peaks: Arc::new(peaks),
        })
    }
    pub fn seconds(&self) -> f64 {
        self.frames.len() as f64 / self.rate as f64
    }
    pub fn peak(&self, a: f64, b: f64) -> [f32; 2] {
        self.peak_for(a, b, Channels::Stereo)
    }
    pub fn peak_for(&self, a: f64, b: f64, channels: Channels) -> [f32; 2] {
        let from = ((a.min(b) * self.rate as f64) as usize).min(self.frames.len());
        let to = ((a.max(b) * self.rate as f64).ceil() as usize).min(self.frames.len());
        self.peaks.peak(&self.frames, from, to, channels)
    }
    #[inline]
    pub fn at(&self, frame: f64) -> Frame {
        if frame < 0. {
            return [0.; 2];
        }
        let i = frame as usize;
        let Some(a) = self.frames.get(i) else {
            return [0.; 2];
        };
        let b = self.frames.get(i + 1).unwrap_or(a);
        let t = (frame - i as f64) as f32;
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub beat: f64,
    pub length: f64,
    pub key: u8,
    pub velocity: u8,
}
impl Note {
    pub fn end(self) -> f64 {
        self.beat + self.length
    }
    pub fn validate(self) -> Result<()> {
        ensure!(
            (0.0..=MAX_BEAT).contains(&self.beat)
                && (MIN_BEAT..=MAX_BEAT).contains(&self.length)
                && self.key <= 127
                && (1..=127).contains(&self.velocity),
            "invalid MIDI note"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Content {
    Midi {
        #[serde(default)]
        offset: f64,
        notes: Arc<Vec<Note>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        controllers: Arc<Vec<crate::ControlChange>>,
    },
    Audio {
        asset: Id,
        #[serde(default)]
        channels: Channels,
        seconds: f64,
        speed: f64,
        reverse: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clip {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take: Option<Id>,
    pub name: String,
    pub beat: f64,
    pub length: f64,
    pub gain_db: f32,
    pub transpose: i8,
    pub fades: [f64; 2],
    #[serde(default, skip_serializing_if = "crate::FadeCurve::defaults")]
    pub fade_curves: [crate::FadeCurve; 2],
    /// Distance from a split edge to the original zero point, in beats.
    /// A cut inside a fade must not change its slope or restart it at zero.
    #[serde(default)]
    pub fade_offsets: [f64; 2],
    pub muted: bool,
    pub content: Content,
}
impl Clip {
    pub fn midi(id: Id, name: String, beat: f64, length: f64, notes: Vec<Note>) -> Self {
        Self {
            id,
            name,
            beat,
            length,
            take: None,
            gain_db: 0.,
            transpose: 0,
            fades: [0.; 2],
            fade_curves: Default::default(),
            fade_offsets: [0.; 2],
            muted: false,
            content: Content::Midi {
                offset: 0.,
                notes: Arc::new(notes),
                controllers: Default::default(),
            },
        }
    }
    pub fn audio(id: Id, name: String, beat: f64, length: f64, asset: Id) -> Self {
        Self {
            content: Content::Audio {
                asset,
                channels: Channels::Stereo,
                seconds: 0.,
                speed: 1.,
                reverse: false,
            },
            ..Self::midi(id, name, beat, length, vec![])
        }
    }
    pub fn end(&self) -> f64 {
        self.beat + self.length
    }
    pub fn is_midi(&self) -> bool {
        matches!(self.content, Content::Midi { .. })
    }
    pub fn minimum_length(&self) -> f64 {
        if self.is_midi() {
            MIN_BEAT
        } else {
            MIN_AUDIO_BEAT
        }
    }
    pub fn set_fade(&mut self, edge: usize, beats: f64) {
        self.fades[edge] = beats.clamp(0., self.length);
        self.fade_offsets[edge] = 0.;
    }
    /// Visible length and normalised levels at the clip edge and handle.
    pub fn fade_line(&self, edge: usize) -> (f64, f32, f32) {
        let duration = self.fades[edge];
        if duration == 0. {
            return (0., 0., 1.);
        }
        let offset = self.fade_offsets[edge];
        let length = (duration - offset).clamp(0., self.length);
        (
            length,
            (offset / duration) as f32,
            ((offset + length) / duration) as f32,
        )
    }
    pub fn notes(&self) -> &[Note] {
        if let Content::Midi { notes, .. } = &self.content {
            notes
        } else {
            &[]
        }
    }
    pub fn notes_mut(&mut self) -> Result<&mut Vec<Note>> {
        if let Content::Midi { notes, .. } = &mut self.content {
            Ok(Arc::make_mut(notes))
        } else {
            anyhow::bail!("expected a MIDI clip")
        }
    }
    pub fn offset(&self) -> f64 {
        match self.content {
            Content::Midi { offset, .. } => offset,
            _ => 0.,
        }
    }
    pub fn audio_time<'a>(&self, local_beat: f64, timeline: impl Into<Timeline<'a>>) -> f64 {
        if let Content::Audio {
            seconds,
            speed,
            reverse,
            ..
        } = self.content
        {
            let rate = speed * 2f64.powf(self.transpose as f64 / 12.);
            seconds
                + timeline.into().duration(self.beat, self.beat + local_beat)
                    * rate
                    * if reverse { -1. } else { 1. }
        } else {
            0.
        }
    }
    pub fn reverse<'a>(&mut self, timeline: impl Into<Timeline<'a>>) -> Result<()> {
        let end = self.audio_time(self.length, timeline);
        if let Content::Audio {
            seconds, reverse, ..
        } = &mut self.content
        {
            *seconds = end;
            *reverse = !*reverse;
            Ok(())
        } else {
            anyhow::bail!("reverse requires audio")
        }
    }
    /// Trim non-destructively. Extending an instrument clip into empty time
    /// shifts its source origin so the newly exposed space is editable.
    pub fn trim<'a>(
        &mut self,
        start: f64,
        end: f64,
        timeline: impl Into<Timeline<'a>>,
    ) -> Result<()> {
        Region { start, end }.validate_span(self.minimum_length())?;
        let delta = start - self.beat;
        let source = self.audio_time(delta, timeline);
        match &mut self.content {
            Content::Audio { seconds, .. } => *seconds = source,
            Content::Midi {
                offset,
                notes,
                controllers,
            } => {
                *offset += delta;
                if *offset < 0. {
                    for n in Arc::make_mut(notes) {
                        n.beat -= *offset;
                    }
                    for e in Arc::make_mut(controllers) {
                        e.beat -= *offset;
                    }
                    *offset = 0.;
                }
            }
        }
        self.beat = start;
        self.length = end - start;
        Ok(())
    }
    /// Extract existing material while retaining the original fade slopes.
    pub(crate) fn slice(&self, start: f64, end: f64, timeline: Timeline<'_>) -> Result<Self> {
        let mut part = self.clone();
        part.trim(start, end, timeline)?;
        for (i, lost) in [start - self.beat, self.end() - end]
            .into_iter()
            .enumerate()
        {
            if lost > 0. {
                part.fade_offsets[i] += lost;
                if part.fade_offsets[i] >= part.fades[i] {
                    part.set_fade(i, 0.);
                }
            }
        }
        Ok(part)
    }

    pub fn quantize(&mut self, grid: f64, strength: f64, swing: f64) -> Result<()> {
        ensure!(
            (MIN_BEAT..=64.).contains(&grid)
                && (0.0..=1.).contains(&strength)
                && (0.0..=0.75).contains(&swing),
            "invalid quantization"
        );
        let offset = self.offset();
        let length = self.length;
        for n in self.notes_mut()? {
            let local = n.beat - offset;
            if !(0.0..length).contains(&local) {
                continue;
            }
            let step = (local / grid).round();
            let target = (step + (step as u64 % 2) as f64 * swing) * grid;
            n.beat = (offset
                + (local + (target - local) * strength).min((length - MIN_BEAT).max(0.)))
            .max(0.);
        }
        Ok(())
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Voice {
    Audio,
    Drums,
    Bass,
    Keys,
    Pad,
    Pluck,
    Lead,
    Sampler,
    Bus,
}
impl Voice {
    pub const ALL: [Voice; 9] = [
        Self::Audio,
        Self::Drums,
        Self::Bass,
        Self::Keys,
        Self::Pad,
        Self::Pluck,
        Self::Lead,
        Self::Sampler,
        Self::Bus,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Drums => "Drum kit",
            Self::Bass => "Sub bass",
            Self::Keys => "Electric piano",
            Self::Pad => "Analog pad",
            Self::Pluck => "Plucked synth",
            Self::Lead => "Synth lead",
            Self::Sampler => "Sampler",
            Self::Bus => "Mix bus",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instrument {
    pub voice: Voice,
    pub attack: f32,
    pub release: f32,
    pub tone: f32,
    pub detune: f32,
    pub sample: Option<Id>,
    pub root: u8,
    #[serde(default, skip_serializing_if = "crate::SampleZone::unchanged")]
    pub zone: crate::SampleZone,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pads: BTreeMap<u8, crate::DrumPad>,
}
impl Instrument {
    pub fn new(voice: Voice) -> Self {
        let (attack, release, tone) = match voice {
            Voice::Pad => (0.18, 0.68, 0.38),
            Voice::Bass => (0.004, 0.055, 0.35),
            Voice::Drums => (0.001, 0.17, 0.61),
            Voice::Keys => (0.005, 0.34, 0.55),
            _ => (0.004, 0.15, 0.6),
        };
        Self {
            voice,
            attack,
            release,
            tone,
            detune: 0.13,
            sample: None,
            root: 60,
            zone: Default::default(),
            pads: Default::default(),
        }
    }
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub beat: f64,
    pub value: f32,
}
#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Volume,
    Pan,
    Reverb,
    Delay,
}
impl Lane {
    pub const ALL: [Self; 4] = [Self::Volume, Self::Pan, Self::Reverb, Self::Delay];
    pub fn label(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Pan => "Pan",
            Self::Reverb => "Reverb",
            Self::Delay => "Delay",
        }
    }
    pub fn range(self) -> [f32; 2] {
        match self {
            Self::Volume => [-60., 6.],
            Self::Pan => [-1., 1.],
            _ => [0., 1.],
        }
    }
}
pub fn envelope(points: &[Point], beat: f64, fallback: f32) -> f32 {
    let i = points.partition_point(|p| p.beat <= beat);
    if i == 0 {
        return points.first().map_or(fallback, |p| p.value);
    }
    let a = points[i - 1];
    if i == points.len() {
        return a.value;
    }
    let b = points[i];
    a.value + (b.value - a.value) * ((beat - a.beat) / (b.beat - a.beat)) as f32
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FxKind {
    Equalizer,
    Compressor,
    Filter,
    Drive,
    Delay,
    Reverb,
    Chorus,
    Limiter,
    Clap,
    Vst3,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Parameter {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub value: f64,
    pub stepped: bool,
    #[serde(default)]
    pub automatable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub automation: Arc<Vec<Point>>,
    #[serde(default)]
    pub default_value: Option<f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct External {
    pub path: String,
    pub identifier: String,
    pub name: String,
    #[serde(default)]
    pub instrument: bool,
    /// Optional base64 plugin state, shared across history snapshots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Arc<str>>,
    pub params: Vec<Parameter>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Effect {
    pub id: Id,
    pub kind: FxKind,
    pub enabled: bool,
    pub params: [f32; 4],
    /// External detector for a compressor, post-insert and pre-fader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain: Option<Id>,
    #[serde(default, skip_serializing_if = "Effect::no_curves")]
    pub automation: [Arc<Vec<Point>>; 4],
    pub external: Option<Box<External>>,
}
impl FxKind {
    pub fn is_external(self) -> bool {
        matches!(self, Self::Clap | Self::Vst3)
    }
    pub const BUILTINS: [Self; 8] = [
        Self::Equalizer,
        Self::Compressor,
        Self::Filter,
        Self::Drive,
        Self::Delay,
        Self::Reverb,
        Self::Chorus,
        Self::Limiter,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Equalizer => "Equalizer",
            Self::Compressor => "Compressor",
            Self::Filter => "Low-pass filter",
            Self::Drive => "Saturation",
            Self::Delay => "Stereo delay",
            Self::Reverb => "Room reverb",
            Self::Chorus => "Chorus",
            Self::Limiter => "Limiter",
            Self::Clap => "CLAP",
            Self::Vst3 => "VST3",
        }
    }
    /// Each parameter is normalized, with the wet/dry control last.
    pub fn labels(self) -> [&'static str; 4] {
        match self {
            Self::Equalizer => ["Low", "Mid", "High", "Mix"],
            Self::Compressor => ["Threshold", "Ratio", "Makeup", "Mix"],
            Self::Filter => ["Cutoff", "Resonance", "Drive", "Mix"],
            Self::Drive => ["Drive", "Bias", "Level", "Mix"],
            Self::Delay => ["Time", "Feedback", "Width", "Mix"],
            Self::Reverb => ["Size", "Decay", "Damping", "Mix"],
            Self::Chorus => ["Rate", "Depth", "Width", "Mix"],
            Self::Limiter => ["Input", "Ceiling", "Release", "Mix"],
            Self::Clap | Self::Vst3 => ["", "", "", "Mix"],
        }
    }
    pub fn defaults(self) -> [f32; 4] {
        match self {
            Self::Equalizer => [0.5, 0.5, 0.5, 1.],
            Self::Compressor => [0.58, 0.28, 0.16, 1.],
            Self::Filter => [0.78, 0.15, 0.1, 1.],
            Self::Drive => [0.24, 0.5, 0.56, 0.65],
            Self::Delay => [0.33, 0.36, 0.8, 0.25],
            Self::Reverb => [0.68, 0.62, 0.46, 0.27],
            Self::Chorus => [0.23, 0.56, 0.8, 0.4],
            Self::Limiter => [0., 0.92, 0.35, 1.],
            Self::Clap | Self::Vst3 => [0., 0., 0., 1.],
        }
    }
}
impl Effect {
    pub fn is_instrument(&self) -> bool {
        self.external.as_ref().is_some_and(|ext| ext.instrument)
    }
    pub fn new(id: Id, kind: FxKind) -> Self {
        Self {
            id,
            kind,
            enabled: true,
            params: kind.defaults(),
            sidechain: None,
            automation: Default::default(),
            external: None,
        }
    }
    pub fn name(&self) -> &str {
        self.external
            .as_ref()
            .map_or(self.kind.label(), |e| &e.name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub color: usize,
    pub instrument: Instrument,
    pub volume_db: f32,
    pub pan: f32,
    pub sends: [f32; 2],
    pub mute: bool,
    pub solo: bool,
    pub armed: bool,
    /// Mix bus ID, or zero to route directly to the master.
    #[serde(default)]
    pub output: Id,
    #[serde(default)]
    pub input: Channels,
    /// Zero-based pair relative to the device's first configured channel.
    #[serde(default)]
    pub input_pair: u8,
    /// External MIDI input, 1 through 16. Zero listens to all channels.
    #[serde(default)]
    pub midi_channel: u8,
    pub clips: Vec<Clip>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub takes: Arc<Vec<crate::TakeSet>>,
    pub effects: Vec<Effect>,
    pub automation: [Vec<Point>; 4],
}
impl Track {
    pub fn new(id: Id, name: String, color: usize, voice: Voice) -> Self {
        Self {
            id,
            name,
            color,
            instrument: Instrument::new(voice),
            volume_db: if voice == Voice::Bus { 0. } else { -6. },
            pan: 0.,
            sends: [0.; 2],
            mute: false,
            solo: false,
            armed: false,
            output: 0,
            input: Channels::Stereo,
            input_pair: 0,
            midi_channel: 0,
            clips: vec![],
            takes: Default::default(),
            effects: vec![],
            automation: Default::default(),
        }
    }
    pub fn is_audio(&self) -> bool {
        self.instrument.voice == Voice::Audio
    }
    pub fn level(&self, lane: Lane) -> f32 {
        match lane {
            Lane::Volume => self.volume_db,
            Lane::Pan => self.pan,
            Lane::Reverb => self.sends[0],
            Lane::Delay => self.sends[1],
        }
    }
    pub fn value(&self, lane: Lane, beat: f64) -> f32 {
        envelope(&self.automation[lane as usize], beat, self.level(lane))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub bpm: f64,
    #[serde(default, skip_serializing_if = "TempoMap::is_empty")]
    pub tempo_changes: TempoMap,
    pub meter: Meter,
    #[serde(default, skip_serializing_if = "crate::MeterMap::is_empty")]
    pub meter_changes: crate::MeterMap,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<crate::MusicalKey>,
    pub cycle: Region,
    pub markers: Vec<Marker>,
    pub tracks: Vec<Track>,
    pub master_db: f32,
    pub master_fx: Vec<Effect>,
    pub assets: BTreeMap<Id, Sample>,
    pub(crate) next_id: Id,
}
impl Default for Project {
    fn default() -> Self {
        Self {
            version: VERSION,
            name: "Untitled".into(),
            bpm: 120.,
            tempo_changes: TempoMap::default(),
            meter: Meter::default(),
            meter_changes: Default::default(),
            key: None,
            cycle: Region {
                start: 0.,
                end: 16.,
            },
            markers: vec![],
            tracks: vec![],
            master_db: 0.,
            master_fx: vec![Effect::new(1, FxKind::Limiter)],
            assets: BTreeMap::new(),
            next_id: 2,
        }
    }
}
impl Project {
    pub fn id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    pub fn track(&self, id: Id) -> Result<&Track> {
        self.tracks
            .iter()
            .find(|t| t.id == id)
            .context("track not found")
    }
    pub fn track_mut(&mut self, id: Id) -> Result<&mut Track> {
        self.tracks
            .iter_mut()
            .find(|t| t.id == id)
            .context("track not found")
    }
    pub fn clip(&self, id: Id) -> Result<&Clip> {
        self.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .find(|c| c.id == id)
            .context("clip not found")
    }
    pub fn clip_mut(&mut self, id: Id) -> Result<&mut Clip> {
        self.tracks
            .iter_mut()
            .flat_map(|t| &mut t.clips)
            .find(|c| c.id == id)
            .context("clip not found")
    }
    pub fn owner(&self, clip: Id) -> Result<Id> {
        self.tracks
            .iter()
            .find(|t| t.clips.iter().any(|c| c.id == clip))
            .map(|t| t.id)
            .context("clip not found")
    }
    pub fn fx(&self, track: Id) -> Result<&[Effect]> {
        if track == 0 {
            Ok(&self.master_fx)
        } else {
            Ok(&self.track(track)?.effects)
        }
    }
    pub fn fx_mut(&mut self, track: Id) -> Result<&mut Vec<Effect>> {
        if track == 0 {
            Ok(&mut self.master_fx)
        } else {
            Ok(&mut self.track_mut(track)?.effects)
        }
    }
    pub fn add_track(&mut self, name: impl Into<String>, voice: Voice) -> Id {
        let id = self.id();
        self.tracks.push(Track::new(
            id,
            name.into(),
            self.tracks.len() % COLORS.len(),
            voice,
        ));
        id
    }
    pub fn free_frames(&self) -> usize {
        MAX_FRAMES.saturating_sub(self.assets.values().map(|s| s.frames.len()).sum::<usize>())
    }
    pub fn add_sample(&mut self, sample: Sample) -> Id {
        let id = self.id();
        self.assets.insert(id, sample);
        id
    }
    pub fn add_audio(&mut self, track: Id, beat: f64, asset: Id) -> Result<Id> {
        let id = self.id();
        let sample = self.assets.get(&asset).context("sample not found")?;
        let clip = Clip::audio(
            id,
            sample.name.clone(),
            beat,
            (self.timeline().after(beat, sample.seconds()) - beat).max(MIN_AUDIO_BEAT),
            asset,
        );
        self.track_mut(track)?.clips.push(clip);
        Ok(id)
    }
    pub fn split(&mut self, id: Id, beat: f64) -> Result<Id> {
        let track = self.owner(id)?;
        let new_id = self.id();
        let (timeline, c) = self.timed_clip(id)?;
        ensure!(
            beat - c.beat >= c.minimum_length() && c.end() - beat >= c.minimum_length(),
            "split must be inside the clip"
        );
        let mut right = c.slice(beat, c.end(), timeline)?;
        right.id = new_id;
        *c = c.slice(c.beat, beat, timeline)?;
        self.track_mut(track)?.clips.push(right);
        Ok(new_id)
    }
    /// Keep the parts outside a replacement take, including both halves of
    /// spanning clips. Source recordings and MIDI data remain non-destructive.
    pub fn clear_range(&mut self, track: Id, range: Region) -> Result<()> {
        self.clear_matching(track, range, |c| !c.muted)
    }
    pub(crate) fn clear_matching(
        &mut self,
        track: Id,
        range: Region,
        applies: impl Fn(&Clip) -> bool,
    ) -> Result<()> {
        range.validate()?;
        let Region { start, end } = range;
        let clips: Vec<_> = self
            .track(track)?
            .clips
            .iter()
            .filter(|c| applies(c) && c.beat < end && c.end() > start)
            .map(|c| (c.id, c.beat, c.end(), c.minimum_length()))
            .collect();
        let mut removed = HashSet::new();
        for (mut id, a, b, min) in clips {
            if start - a >= min {
                if b - start < min {
                    let (timeline, c) = self.timed_clip(id)?;
                    c.trim(a, start, timeline)?;
                    continue;
                }
                id = self.split(id, start)?;
            }
            if b - end >= min {
                if end - self.clip(id)?.beat < min {
                    let (timeline, c) = self.timed_clip(id)?;
                    c.trim(end, b, timeline)?;
                    continue;
                }
                self.split(id, end)?;
            }
            removed.insert(id);
        }
        self.track_mut(track)?
            .clips
            .retain(|c| !removed.contains(&c.id));
        Ok(())
    }
    pub fn move_clip(&mut self, id: Id, track: Id, beat: f64, copy: bool) -> Result<Id> {
        let from = self.owner(id)?;
        let mut clip = self.clip(id)?.clone();
        ensure!(
            self.track(track)?.accepts(clip.is_midi()),
            "incompatible destination track"
        );
        if copy || track != from {
            clip.take = None;
        }
        if copy {
            clip.id = self.id()
        } else {
            self.track_mut(from)?.clips.retain(|c| c.id != id);
        }
        clip.relocate(beat, self.timeline());
        let id = clip.id;
        self.track_mut(track)?.clips.push(clip);
        Ok(id)
    }
    pub fn end(&self) -> f64 {
        self.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .map(Clip::end)
            .fold(0., f64::max)
    }
    pub fn solo(&self) -> bool {
        self.tracks.iter().any(|t| t.solo)
    }
    pub fn bar(&self) -> f64 {
        self.meter.bar()
    }
    pub fn asset_usage(&self) -> BTreeMap<Id, usize> {
        let mut usage = BTreeMap::new();
        for t in &self.tracks {
            if let Some(id) = t.instrument.sample {
                *usage.entry(id).or_default() += 1;
            }
            for pad in t.instrument.pads.values() {
                *usage.entry(pad.asset).or_default() += 1;
            }
            for c in t.clips.iter().chain(t.passes()) {
                if let Content::Audio { asset, .. } = c.content {
                    *usage.entry(asset).or_default() += 1;
                }
            }
        }
        usage
    }
    pub fn retain_used_audio(&mut self) {
        let usage = self.asset_usage();
        self.assets.retain(|id, _| usage.contains_key(id));
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION,
            "unsupported project version {}",
            self.version
        );
        ensure!(
            self.next_id > 0 && self.next_id < 1 << 53,
            "invalid ID counter"
        );
        let mut used = HashSet::new();
        let mut check = |id| {
            ensure!(
                id > 0 && id < self.next_id && used.insert(id),
                "invalid or duplicate ID {id}"
            );
            Ok::<(), anyhow::Error>(())
        };
        let name = |s: &str| !s.trim().is_empty() && s.len() <= 1024;
        ensure!(
            name(&self.name) && (20.0..=400.0).contains(&self.bpm),
            "invalid name or tempo"
        );
        ensure!(self.meter.valid(), "invalid time signature");
        ensure!(
            self.key.is_none_or(|k| k.root < 12),
            "key root must be between 0 and 11"
        );
        self.cycle.validate()?;
        for m in &self.markers {
            ensure!(
                (0.0..=MAX_BEAT).contains(&m.beat) && name(&m.name),
                "invalid marker"
            );
        }
        ensure!(
            self.tracks.len() <= MAX_TRACKS,
            "up to {MAX_TRACKS} tracks supported"
        );
        crate::routing::Routing::new(self)?;
        ensure!(
            (-90.0..=12.0).contains(&self.master_db),
            "master level out of range"
        );
        ensure!(
            self.assets.values().map(|a| a.frames.len()).sum::<usize>() <= MAX_FRAMES,
            "session audio exceeds memory limit"
        );
        for (id, a) in &self.assets {
            check(*id)?;
            ensure!(
                name(&a.name) && (8_000..=384_000).contains(&a.rate) && !a.frames.is_empty(),
                "invalid asset {id}"
            );
        }
        for (fx, accepts_notes) in std::iter::once((&self.master_fx, false))
            .chain(self.tracks.iter().map(|t| (&t.effects, t.is_instrument())))
        {
            ensure!(
                fx.len() <= MAX_INSERTS,
                "up to {MAX_INSERTS} inserts per channel"
            );
            for (index, f) in fx.iter().enumerate() {
                ensure!(
                    !f.is_instrument() || (accepts_notes && index == 0),
                    "a plugin instrument needs the first slot on a MIDI track"
                );
                check(f.id)?;
                ensure!(
                    f.params.iter().all(|v| (0.0..=1.).contains(v)),
                    "effect control out of range"
                );
                ensure!(
                    f.kind.is_external() == f.external.is_some(),
                    "invalid external insert"
                );
                for (i, curve) in f.automation.iter().enumerate() {
                    ensure!(
                        curve.is_empty() || f.external.is_none() || i == 3,
                        "invalid insert knob"
                    );
                    crate::automation::validate_curve(curve, [0., 1.])?;
                }
                if let Some(e) = &f.external {
                    ensure!(
                        name(&e.name)
                            && !e.path.is_empty()
                            && !e.identifier.is_empty()
                            && e.state.as_ref().is_none_or(|s| s.len() <= 12 * 1024 * 1024)
                            && e.params.len() <= 65536,
                        "invalid external insert"
                    );
                    let mut unique = HashSet::new();
                    for p in &e.params {
                        ensure!(unique.insert(p.id), "duplicate plugin parameter");
                        ensure!(
                            p.automatable || p.automation.is_empty(),
                            "plugin parameter does not allow automation"
                        );
                        crate::automation::validate_curve(&p.automation, [0., 1.])?;
                        ensure!(
                            p.min.is_finite()
                                && p.max.is_finite()
                                && p.max > p.min
                                && (p.max - p.min).is_finite()
                                && p.id != u32::MAX
                                && p.default_value.is_none_or(|v| (p.min..=p.max).contains(&v))
                                && (p.min..=p.max).contains(&p.value),
                            "invalid plugin parameter"
                        );
                    }
                }
            }
        }
        for t in &self.tracks {
            check(t.id)?;
            ensure!(
                !t.is_bus() || (!t.armed && t.clips.is_empty() && t.instrument.sample.is_none()),
                "mix buses cannot be armed or contain clips or samples"
            );
            ensure!(name(&t.name) && t.color < COLORS.len(), "invalid track");
            ensure!(
                (-90.0..=12.).contains(&t.volume_db)
                    && (-1.0..=1.).contains(&t.pan)
                    && t.sends.iter().all(|v| (0.0..=1.).contains(v)),
                "invalid mix levels"
            );
            let i = &t.instrument;
            ensure!(
                (t.input_pair as usize) < MAX_INPUT_PAIRS,
                "invalid input pair"
            );
            ensure!(
                t.midi_channel == 0 || (t.midi_channel <= 16 && t.is_instrument()),
                "MIDI input requires an instrument and a channel from 1 to 16, or 0 for all"
            );
            ensure!(
                (0.0..=5.).contains(&i.attack)
                    && (0.0..=10.).contains(&i.release)
                    && (0.0..=1.).contains(&i.tone)
                    && (0.0..=1.).contains(&i.detune)
                    && i.root <= 127,
                "invalid instrument"
            );
            if let Some(sample) = i.sample {
                i.zone
                    .validate(self.assets.get(&sample).context("missing sampler source")?)?;
            } else {
                ensure!(i.zone.unchanged(), "sample region has no source");
            }
            for (&key, pad) in &i.pads {
                ensure!(
                    i.voice == Voice::Drums && key <= 127,
                    "invalid drum mapping"
                );
                pad.zone
                    .validate(self.assets.get(&pad.asset).context("missing drum source")?)?;
            }
            for lane in Lane::ALL {
                crate::automation::validate_curve(&t.automation[lane as usize], lane.range())?;
            }
            let mut passes = HashSet::new();
            for set in t.takes.iter() {
                check(set.id)?;
                ensure!(
                    !set.passes.is_empty() && set.passes.len() <= crate::MAX_PASSES,
                    "invalid take count"
                );
                for pass in &set.passes {
                    ensure!(pass.take.is_none(), "invalid take source");
                    passes.insert(pass.id);
                }
            }
            for c in t.clips.iter().chain(t.passes()) {
                check(c.id)?;
                ensure!(
                    c.take.is_none_or(|id| passes.contains(&id)),
                    "missing take source"
                );
                ensure!(
                    name(&c.name)
                        && c.beat >= 0.
                        && c.length >= c.minimum_length()
                        && c.end() <= MAX_BEAT,
                    "invalid clip position or length"
                );
                ensure!(t.accepts(c.is_midi()), "incompatible clip and track");
                ensure!(
                    (-90.0..=24.).contains(&c.gain_db)
                        && (-48..=48).contains(&c.transpose)
                        && c.fades
                            .iter()
                            .zip(c.fade_offsets)
                            .all(|(&duration, offset)| {
                                (0.0..=MAX_BEAT).contains(&duration)
                                    && (0.0..=duration).contains(&offset)
                            }),
                    "invalid clip controls"
                );
                match &c.content {
                    Content::Midi {
                        offset,
                        notes,
                        controllers,
                    } => {
                        ensure!(
                            offset.abs() <= MAX_BEAT
                                && notes.len() <= 1_000_000
                                && controllers.len() <= 1_000_000,
                            "invalid MIDI clip"
                        );
                        for n in notes.iter() {
                            n.validate()?;
                        }
                        for e in controllers.iter() {
                            e.validate()?;
                        }
                        ensure!(
                            controllers.is_sorted_by(|a, b| a.beat < b.beat
                                || (a.beat == b.beat && a.controller < b.controller)),
                            "MIDI controller events must be ordered and unique"
                        );
                    }
                    Content::Audio {
                        asset,
                        seconds,
                        speed,
                        ..
                    } => ensure!(
                        self.assets.contains_key(asset)
                            && seconds.is_finite()
                            && (0.125..=8.).contains(speed),
                        "invalid audio source"
                    ),
                }
            }
        }
        Ok(())
    }
}
