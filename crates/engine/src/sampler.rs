//! A zone selects a half-open range of native frames. All mappings point
//! at existing immutable sources, including when slicing a loop to a kit.
use crate::dsp::SILENCE;
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub const DRUM_KEYS: [u8; 8] = [36, 38, 39, 41, 42, 46, 51, 49];

#[derive(
    Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Playback {
    #[default]
    Gate,
    OneShot,
    Loop,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SampleZone {
    pub start: usize,
    pub end: Option<usize>,
    pub mode: Playback,
    pub reverse: bool,
    pub tune: f32,
    pub gain_db: f32,
    pub pan: f32,
    pub channels: Channels,
    pub crossfade_ms: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrumPad {
    pub asset: Id,
    pub zone: SampleZone,
}

impl SampleZone {
    pub fn one_shot() -> Self {
        Self {
            mode: Playback::OneShot,
            ..Default::default()
        }
    }
    pub fn end_frame(self, sample: &Sample) -> usize {
        self.end.unwrap_or(sample.frames.len())
    }
    pub fn validate(self, sample: &Sample) -> Result<()> {
        let end = self.end_frame(sample);
        ensure!(
            self.start < end && end <= sample.frames.len(),
            "choose a nonempty range inside the source"
        );
        ensure!(
            (-84.0..=84.).contains(&self.tune)
                && (-90.0..=24.).contains(&self.gain_db)
                && (-1.0..=1.).contains(&self.pan)
                && (0.0..=500.).contains(&self.crossfade_ms),
            "invalid sample controls"
        );
        Ok(())
    }
    pub(crate) fn unchanged(&self) -> bool {
        *self == Self::default()
    }
    pub fn reader(self, sample: &Sample, semitones: f64) -> ZoneReader<'_> {
        let end = self.end_frame(sample).min(sample.frames.len());
        let length = end.saturating_sub(self.start) as f64;
        let rate = sample.rate as f64;
        let gain = dsp::db(self.gain_db);
        ZoneReader {
            sample,
            zone: self,
            length,
            speed: rate * 2f64.powf((semitones + self.tune as f64) / 12.),
            gain: [
                gain * (1. - self.pan.max(0.)),
                gain * (1. + self.pan.min(0.)),
            ],
            overlap: if self.mode == Playback::Loop {
                (self.crossfade_ms as f64 * rate / 1000.).min(length * 0.5)
            } else {
                0.
            },
        }
    }
}

pub struct ZoneReader<'a> {
    sample: &'a Sample,
    pub zone: SampleZone,
    length: f64,
    speed: f64,
    gain: [f32; 2],
    overlap: f64,
}
impl ZoneReader<'_> {
    pub fn duration(&self) -> f64 {
        self.length / self.speed
    }
    fn read(&self, local: f64) -> Frame {
        let last = self.length - 1.;
        let offset = if self.zone.reverse {
            last - local
        } else {
            local
        };
        self.sample
            .at(self.zone.start as f64 + offset.clamp(0., last))
    }
    #[inline]
    fn position(&self, seconds: f64) -> Option<f64> {
        let mut at = seconds * self.speed;
        // Avoid interpolating the wrong neighbor after a frame-to-seconds
        // round trip, particularly on the wrap sample of a sustained loop.
        let nearest = at.round();
        if (at - nearest).abs() < 1e-8 {
            at = nearest;
        }
        if at < 0. || self.length < 1. {
            return None;
        }
        let period = self.length - self.overlap;
        if at >= self.length {
            if self.zone.mode != Playback::Loop {
                return None;
            }
            at = self.overlap + (at - self.length) % period;
        }
        Some(at)
    }
    pub fn playhead(&self, seconds: f64) -> Option<f64> {
        let at = self.position(seconds)?;
        Some(
            self.zone.start as f64
                + if self.zone.reverse {
                    (self.length - 1. - at).max(0.)
                } else {
                    at
                },
        )
    }
    #[inline]
    pub fn frame(&self, seconds: f64) -> Frame {
        let Some(at) = self.position(seconds) else {
            return SILENCE;
        };
        let period = self.length - self.overlap;
        let mut x = self.read(at);
        if self.overlap > 0. && at >= period {
            let other = self.read(at - period);
            let f = ((at - period) / self.overlap) as f32;
            for k in 0..2 {
                x[k] += (other[k] - x[k]) * f;
            }
        }
        let [left, right] = self.zone.channels.map(x);
        [left * self.gain[0], right * self.gain[1]]
    }
}

impl Instrument {
    pub fn mapping(&self, key: u8) -> Option<DrumPad> {
        match self.voice {
            Voice::Drums => self.pads.get(&key).copied(),
            Voice::Sampler => self.sample.map(|asset| DrumPad {
                asset,
                zone: self.zone,
            }),
            _ => None,
        }
    }
    pub fn player<'a>(&self, p: &'a Project, key: u8) -> Option<ZoneReader<'a>> {
        let pad = self.mapping(key)?;
        let offset = if self.voice == Voice::Drums {
            0.
        } else {
            key as f64 - self.root as f64
        };
        Some(pad.zone.reader(p.assets.get(&pad.asset)?, offset))
    }
    /// The pitch wheel and modulation can slow a voice down. Leave room
    /// for the bottom of the bend range before retiring a triggered note.
    pub fn one_shot_tail(&self, p: &Project, key: u8, rate: u32) -> Option<u64> {
        if self.mapping(key)?.zone.mode != Playback::OneShot {
            return None;
        }
        let seconds = self.player(p, key)?.duration();
        Some((seconds * 1.14 * rate as f64).ceil() as u64)
    }
}

impl Project {
    pub fn map_sample(
        &mut self,
        track: Id,
        key: Option<u8>,
        asset: Option<Id>,
        zone: Option<SampleZone>,
    ) -> Result<()> {
        let zone = zone.unwrap_or_else(|| {
            if key.is_some() {
                SampleZone::one_shot()
            } else {
                SampleZone::default()
            }
        });
        if let Some(asset) = asset {
            zone.validate(self.assets.get(&asset).context("unknown audio source")?)?;
        }
        let i = &mut self.track_mut(track)?.instrument;
        if let Some(key) = key {
            ensure!(
                i.voice == Voice::Drums && key <= 127,
                "choose a drum track and a valid MIDI note"
            );
            if let Some(asset) = asset {
                i.pads.insert(key, DrumPad { asset, zone });
            } else {
                i.pads.remove(&key);
            }
        } else {
            ensure!(i.voice == Voice::Sampler, "choose a sampler track");
            i.sample = asset;
            i.zone = if asset.is_some() {
                zone
            } else {
                SampleZone::default()
            };
        }
        Ok(())
    }

    /// Build a playable instrument from the visible part of an audio clip.
    /// The kit receives eight equal source slices and editable trigger notes.
    pub fn sample_clip(&mut self, clip: Id, kit: bool) -> Result<Id> {
        ensure!(self.tracks.len() < MAX_TRACKS, "track limit reached");
        let c = self.clip(clip)?;
        let Content::Audio {
            asset,
            channels,
            speed,
            reverse,
            ..
        } = c.content
        else {
            anyhow::bail!("choose an audio clip");
        };
        let sample = self.assets.get(&asset).context("missing sample")?;
        let timeline = self.timeline();
        let rate = sample.rate as f64;
        let a = c.audio_time(0., timeline) * rate;
        let b = c.audio_time(c.length, timeline) * rate;
        let start = (a.min(b).round() as usize).min(sample.frames.len());
        let end = (a.max(b).round() as usize).min(sample.frames.len());
        let count = if kit { DRUM_KEYS.len() } else { 1 };
        ensure!(
            end - start >= count,
            "choose a longer part of the recording"
        );
        let ratio = speed * 2f64.powf(c.transpose as f64 / 12.);
        let zone = SampleZone {
            start,
            end: Some(end),
            reverse,
            channels,
            gain_db: c.gain_db,
            tune: (ratio.log2() * 12.) as f32,
            ..Default::default()
        };
        zone.validate(sample)?;
        let stem: String = c.name.chars().take(180).collect();
        let name = format!("{stem} · {}", if kit { "Slices" } else { "Sampler" });
        let mut instrument = Instrument::new(if kit { Voice::Drums } else { Voice::Sampler });
        let mut pattern = None;
        if kit {
            let mut notes = Vec::with_capacity(count);
            let total = end - start;
            let lead = if reverse {
                (a - end as f64).max(0.)
            } else {
                (start as f64 - a).max(0.)
            };
            let beat_at =
                |n: usize| timeline.after(c.beat, (lead + n as f64) / rate / ratio) - c.beat;
            for (i, key) in DRUM_KEYS.into_iter().enumerate() {
                let first = i * total / count;
                let last = (i + 1) * total / count;
                let beat = beat_at(first);
                let length = beat_at(last) - beat;
                ensure!(
                    length >= MIN_BEAT && beat < c.length,
                    "slices must be at least one MIDI tick long"
                );
                let (lo, hi) = if reverse {
                    (end - last, end - first)
                } else {
                    (start + first, start + last)
                };
                instrument.pads.insert(
                    key,
                    DrumPad {
                        asset,
                        zone: SampleZone {
                            start: lo,
                            end: Some(hi),
                            mode: Playback::OneShot,
                            ..zone
                        },
                    },
                );
                notes.push(Note {
                    beat,
                    length,
                    key,
                    velocity: 127,
                });
            }
            instrument.attack = 0.;
            pattern = Some(Clip::midi(0, "Slices".into(), c.beat, c.length, notes));
        } else {
            instrument.sample = Some(asset);
            instrument.zone = zone;
        }
        let id = self.add_track(name, instrument.voice);
        if let Some(mut item) = pattern {
            item.id = self.id();
            self.track_mut(id)?.clips.push(item);
            self.clip_mut(clip)?.muted = true;
        }
        self.track_mut(id)?.instrument = instrument;
        Ok(id)
    }
}
