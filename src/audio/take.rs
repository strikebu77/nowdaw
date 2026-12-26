use super::*;
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod journal;
use anyhow::{Context, ensure};
use nowdaw_engine::{Channels, ControlChange, Controller, Waveform, controller_slice};
use nowdaw_engine::{Clip, Content, Id, MAX_PASSES, MIN_BEAT, Note, Region, Sample, Session};

#[derive(Default)]
struct Recording {
    frames: Vec<Frame>,
    waveform: Waveform,
}

fn store_pairs(
    p: &mut Project,
    label: &str,
    rate: u32,
    streams: Vec<(u8, Vec<Frame>)>,
) -> Result<[Option<Id>; MAX_INPUT_PAIRS]> {
    let mut ids = [None; MAX_INPUT_PAIRS];
    let number = p.assets.len() + 1;
    let multi = streams.len() > 1;
    for (pair, frames) in streams {
        let mut name = format!("{label} {number:02}");
        if multi {
            name.push_str(&format!(" · Pair {}", pair + 1));
        }
        ids[pair as usize] = Some(p.add_sample(Sample::new(name, rate, frames)?));
    }
    Ok(ids)
}

/// Tracks listening on the same input channel share one recorded performance.
pub struct MidiLane {
    pub notes: Vec<Note>,
    pub controllers: Vec<ControlChange>,
    held: [Option<(f64, u8)>; 128],
    full: bool,
}
impl Default for MidiLane {
    fn default() -> Self {
        Self {
            notes: vec![],
            controllers: vec![],
            held: [None; 128],
            full: false,
        }
    }
}
impl MidiLane {
    /// Include unreleased keys in the live drawing. Positions are relative to
    /// this take, so a held note can extend across multiple loop passes.
    pub fn preview(&self, start: f64, beat: f64) -> impl Iterator<Item = Note> + Clone + '_ {
        let held = self.held.iter().enumerate().filter_map(move |(key, item)| {
            let (at, velocity) = (*item)?;
            let begin = at.max(start);
            (beat > begin).then_some(Note {
                key: key as u8,
                velocity,
                beat: begin - start,
                length: beat - begin,
            })
        });
        self.notes.iter().copied().chain(held)
    }
    fn control(&mut self, start: f64, beat: f64, controller: Controller, value: i16) {
        if !beat.is_finite() || !controller.range().contains(&value) {
            return;
        }
        let beat = (beat - start)
            .max(0.)
            .max(self.controllers.last().map_or(0., |e| e.beat));
        if let Some(e) = self
            .controllers
            .iter_mut()
            .rev()
            .take_while(|e| e.beat == beat)
            .find(|e| e.controller == controller)
        {
            e.value = value;
        } else if self.controllers.len() < 1_000_000 {
            self.controllers.push(ControlChange {
                beat,
                controller,
                value,
            });
        } else {
            self.full = true;
        }
    }
    fn midi(&mut self, start: f64, beat: f64, key: u8, velocity: u8) {
        if key > 127 || velocity > 127 || !beat.is_finite() {
            return;
        }
        if let Some((at, v)) = self.held[key as usize].take()
            && beat > start
        {
            if self.notes.len() >= 1_000_000 {
                self.full = true;
                return;
            }
            let begin = at.max(start);
            self.notes.push(Note {
                key,
                velocity: v,
                beat: begin - start,
                length: (beat - begin).max(MIN_BEAT),
            });
        }
        if velocity != 0 {
            self.held[key as usize] = Some((beat, velocity));
        }
    }
    fn passes(self, region: Region, stop: f64, quantize: Option<f64>) -> Result<Vec<Clip>> {
        let mut midi_passes = vec![];
        if !self.notes.is_empty() {
            let duration = (stop - region.start).max(0.);
            let count = ((duration / region.len()).ceil() as usize).min(MAX_PASSES);
            let mut passes = vec![Vec::<Note>::new(); count];
            for n in self.notes {
                let first = (n.beat / region.len()).floor() as usize;
                let after = (n.end() / region.len()).ceil() as usize;
                for (i, notes) in passes.iter_mut().enumerate().take(after).skip(first) {
                    let at = i as f64 * region.len();
                    let start = n.beat.max(at);
                    let end = n.end().min(at + region.len()).min(duration);
                    if end - start > 1e-9 {
                        notes.push(Note {
                            beat: start - at,
                            length: (end - start).max(MIN_BEAT),
                            ..n
                        });
                    }
                }
            }
            for (i, notes) in passes.into_iter().enumerate() {
                if notes.is_empty() {
                    continue;
                }
                let remaining = duration - i as f64 * region.len();
                let length = if remaining + 1e-9 >= region.len() {
                    region.len()
                } else {
                    remaining.max(MIN_BEAT)
                };
                let mut clip =
                    Clip::midi(0, format!("Pass {:02}", i + 1), region.start, length, notes);
                clip.set_controllers(controller_slice(
                    &self.controllers,
                    i as f64 * region.len(),
                    length,
                ))?;
                if let Some(grid) = quantize {
                    clip.quantize(grid, 1., 0.)?;
                }
                midi_passes.push(clip);
            }
        }
        Ok(midi_passes)
    }
}

/// Keep a take separate from the editable arrangement until the stop command
/// has been acknowledged. All armed destinations commit as one undoable edit.
pub struct Take {
    pub start: f64,
    pub frames: Vec<Frame>,
    pub waveform: nowdaw_engine::Waveform,
    pairs: Vec<u8>,
    additional: Vec<Recording>,
    incoming: Vec<Frame>,
    required_channels: usize,
    lanes: BTreeMap<u8, MidiLane>,
    pub tracks: Vec<(Id, bool)>,
    pub stop: Option<f64>,
    pub drops: u32,
    pub xruns: u32,
    pub limit_reached: bool,
    capacity: usize,
    pub punch: Option<(f64, bool)>,
    pub repeats: Option<Region>,
}
impl Take {
    pub fn new(p: &Project, start: f64) -> Result<Self> {
        let tracks: Vec<_> = p
            .tracks
            .iter()
            .filter(|t| t.armed)
            .map(|t| (t.id, t.is_audio()))
            .collect();
        ensure!(!tracks.is_empty(), "arm a track before recording");
        let mut pairs = Vec::new();
        let mut required_channels = 0;
        for track in p.tracks.iter().filter(|t| t.armed && t.is_audio()) {
            pairs.push(track.input_pair);
            let last =
                track.input_pair as usize * 2 + 1 + usize::from(track.input == Channels::Right);
            required_channels = required_channels.max(last);
        }
        pairs.sort_unstable();
        pairs.dedup();
        let capacity = p.free_frames() / pairs.len().max(1);
        ensure!(
            pairs.is_empty() || capacity > 0,
            "not enough recording space for all inputs"
        );
        Ok(Self {
            start,
            tracks,
            frames: vec![],
            waveform: Default::default(),
            additional: (1..pairs.len()).map(|_| Recording::default()).collect(),
            incoming: vec![],
            pairs,
            required_channels,
            lanes: p
                .tracks
                .iter()
                .filter(|t| t.armed && t.is_instrument())
                .map(|t| (t.midi_channel, MidiLane::default()))
                .collect(),
            stop: None,
            drops: 0,
            xruns: 0,
            limit_reached: false,
            capacity,
            punch: None,
            repeats: None,
        })
    }
    pub fn wants_audio(&self) -> bool {
        !self.pairs.is_empty()
    }
    pub fn prepare(&self, client: &mut Client) -> Result<()> {
        ensure!(
            self.required_channels <= client.input_channels(),
            "Armed tracks need {} input channels. Check Devices and Audio & MIDI.",
            self.required_channels
        );
        let mask = self.pairs.iter().fold(0u8, |mask, pair| mask | (1 << pair));
        client.prepare_capture(mask)
    }
    pub fn audio(&self, pair: u8) -> Option<(&[Frame], &Waveform)> {
        let index = self.pairs.iter().position(|&n| n == pair)?;
        if index == 0 {
            return Some((&self.frames, &self.waveform));
        }
        let source = &self.additional[index - 1];
        Some((&source.frames, &source.waveform))
    }
    pub fn collect_audio(&mut self, client: &mut Client, latency_ms: u32) {
        let skip = (latency_ms as u64 * client.rate as u64 / 1000) as usize;
        let capacity = self.capacity.saturating_add(skip);
        let wants_audio = self.wants_audio();
        if self.pairs.len() < 2 {
            client.capture_into(&mut self.frames, if wants_audio { capacity } else { 0 });
        } else {
            let width = self.pairs.len();
            client.capture_into(
                &mut self.incoming,
                capacity.saturating_sub(self.frames.len()) * width,
            );
            // A drain can happen midway through publishing one frame. Keep
            // the incomplete packet until all its channels have arrived.
            let packets = self.incoming.chunks_exact(width);
            let n = packets.len();
            self.frames.reserve(n);
            for other in &mut self.additional {
                other.frames.reserve(n)
            }
            for packet in packets {
                self.frames.push(packet[0]);
                for (other, &frame) in self.additional.iter_mut().zip(&packet[1..]) {
                    other.frames.push(frame);
                }
            }
            self.incoming.drain(..n * width);
            for other in &mut self.additional {
                other.waveform.extend(&other.frames);
            }
        }
        self.waveform.extend(&self.frames);
        self.limit_reached |= wants_audio && self.frames.len() >= capacity;
    }
    pub fn midi_lane(&self, channel: u8) -> Option<&MidiLane> {
        self.lanes.get(&channel)
    }
    /// Routed events come from the audio thread with sample-clock timestamps.
    pub fn hardware(&mut self, event: MidiActivity) {
        if self.stop.is_some() || !event.recording {
            return;
        }
        if let Some(lane) = self.lanes.get_mut(&event.channel) {
            if let Some((c, v)) = event.controller {
                lane.control(self.start, event.beat, c, v);
            } else {
                lane.midi(self.start, event.beat, event.key, event.velocity);
            }
            self.limit_reached |= lane.full;
        }
    }
    pub fn control(&mut self, beat: f64, controller: Controller, value: i16) {
        if self.stop.is_none() {
            for lane in self.lanes.values_mut() {
                lane.control(self.start, beat, controller, value);
                self.limit_reached |= lane.full;
            }
        }
    }
    /// Computer keyboard and onscreen pads play all armed instruments.
    pub fn midi(&mut self, beat: f64, key: u8, velocity: u8) {
        if self.stop.is_none() {
            for lane in self.lanes.values_mut() {
                lane.midi(self.start, beat, key, velocity);
                self.limit_reached |= lane.full;
            }
        }
    }
    pub fn stop(&mut self, beat: f64) {
        let beat = self.punch.map_or(beat, |(end, _)| beat.min(end));
        for key in 0..128 {
            self.midi(beat, key, 0);
        }
        self.stop = Some(beat);
    }
    pub fn commit(
        self,
        s: &mut Session,
        rate: u32,
        latency_ms: u32,
        quantize: Option<f64>,
    ) -> Result<Vec<Id>> {
        let stop = self.stop.unwrap_or(self.start);
        let skip = (latency_ms as u64 * rate as u64 / 1000) as usize;
        let length_frames = self.frames.len().saturating_sub(skip);
        let mut streams = vec![];
        if length_frames > 0 {
            let all =
                std::iter::once(self.frames).chain(self.additional.into_iter().map(|r| r.frames));
            for (pair, mut frames) in self.pairs.into_iter().zip(all) {
                ensure!(
                    frames.len() == length_frames + skip,
                    "input channels out of sync"
                );
                frames.drain(..skip);
                streams.push((pair, frames));
            }
        }
        let has_notes = self.lanes.values().any(|l| !l.notes.is_empty());
        let has_audio = !streams.is_empty();
        if !has_notes && !has_audio {
            return Ok(vec![]);
        }
        if let Some(region) = self.repeats {
            return s.edit("Record loop takes", move |p| {
                let timeline = p.timeline();
                let loop_frames = (timeline.frame(region.end, rate)
                    - timeline.frame(region.start, rate))
                    as usize;
                ensure!(loop_frames > 0, "empty loop recording");
                let mut audio_passes = Vec::new();
                if has_audio {
                    for (pass, from) in (0..length_frames)
                        .step_by(loop_frames)
                        .take(MAX_PASSES)
                        .enumerate()
                    {
                        let count = (length_frames - from).min(loop_frames);
                        let length = if count == loop_frames {
                            region.len()
                        } else {
                            (timeline.after(region.start, count as f64 / rate as f64)
                                - region.start)
                                .clamp(MIN_BEAT, region.len())
                        };
                        let mut clip = Clip::audio(
                            0,
                            format!("Pass {:02}", pass + 1),
                            region.start,
                            length,
                            0,
                        );
                        if let Content::Audio { seconds, .. } = &mut clip.content {
                            *seconds = (pass * loop_frames) as f64 / rate as f64;
                        }
                        audio_passes.push(clip);
                    }
                }
                let midi_passes = self
                    .lanes
                    .into_iter()
                    .map(|(channel, lane)| Ok((channel, lane.passes(region, stop, quantize)?)))
                    .collect::<Result<BTreeMap<_, _>>>()?;
                let sources = store_pairs(p, "Loop takes", rate, streams)?;
                let mut ids = Vec::new();
                for (id, audio) in self.tracks {
                    let mut passes = if audio {
                        audio_passes.clone()
                    } else {
                        midi_passes
                            .get(&p.track(id)?.midi_channel)
                            .context("MIDI input changed during take")?
                            .clone()
                    };
                    if passes.is_empty() {
                        continue;
                    }
                    if audio {
                        let track = p.track(id)?;
                        let source =
                            sources[track.input_pair as usize].context("missing input pair")?;
                        for c in &mut passes {
                            if let Content::Audio {
                                asset, channels, ..
                            } = &mut c.content
                            {
                                *asset = source;
                                *channels = track.input;
                            }
                        }
                    }
                    let active = passes
                        .iter()
                        .rposition(|c| c.length + 1e-9 >= region.len())
                        .unwrap_or(passes.len() - 1);
                    ids.push(p.add_takes(id, passes, active)?);
                }
                Ok(ids)
            });
        }
        s.edit("Record take", move |p| {
            let mut ids = vec![];
            let replace = self.punch.is_some_and(|(_, replace)| replace);
            let full_punch = self.punch.is_some_and(|(end, _)| end == stop);
            let duration = (stop - self.start).max(MIN_BEAT);
            let audio_duration = if full_punch && skip == 0 && !self.limit_reached {
                duration
            } else {
                (p.timeline()
                    .after(self.start, length_frames as f64 / rate as f64)
                    - self.start)
                    .max(MIN_BEAT)
            };
            let sources = store_pairs(p, "Take", rate, streams)?;
            for (track, is_audio) in self.tracks {
                let lane = if is_audio {
                    if !has_audio {
                        continue;
                    }
                    None
                } else {
                    let lane = self
                        .lanes
                        .get(&p.track(track)?.midi_channel)
                        .context("MIDI input changed during take")?;
                    if lane.notes.is_empty() {
                        continue;
                    }
                    Some(lane)
                };
                if replace {
                    let length = if is_audio { audio_duration } else { duration };
                    p.clear_range(
                        track,
                        Region {
                            start: self.start,
                            end: self.start + length,
                        },
                    )?;
                }
                if let Some(lane) = lane {
                    let id = p.id();
                    let t = p.track_mut(track)?;
                    let label = format!(
                        "{} · {:02}",
                        t.name.chars().take(180).collect::<String>().trim_end(),
                        t.clips.len() + 1
                    );
                    let length = if self.punch.is_some() {
                        duration
                    } else {
                        (duration * 4.).ceil() / 4.
                    };
                    let mut clip = Clip::midi(id, label, self.start, length, lane.notes.clone());
                    clip.set_controllers(controller_slice(&lane.controllers, 0., length))?;
                    if let Some(grid) = quantize {
                        clip.quantize(grid, 1., 0.)?;
                    }
                    t.clips.push(clip);
                    ids.push(id);
                } else {
                    let asset = sources[p.track(track)?.input_pair as usize]
                        .context("missing input pair")?;
                    let route = p.track(track)?.input;
                    let id = p.add_audio(track, self.start, asset)?;
                    p.clip_mut(id)?.length = audio_duration;
                    if let nowdaw_engine::Content::Audio { channels, .. } =
                        &mut p.clip_mut(id)?.content
                    {
                        *channels = route;
                    }
                    ids.push(id);
                }
            }
            Ok(ids)
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use nowdaw_engine::Voice;
    #[test]
    fn armed_destinations_share_take_and_undo_atomically() {
        let mut p = Project::default();
        for v in [Voice::Audio, Voice::Audio, Voice::Bass] {
            let id = p.add_track(v.label(), v);
            p.track_mut(id).unwrap().armed = true;
        }
        let mut take = Take::new(&p, 4.).unwrap();
        take.frames = vec![[0.25, 0.5]; 48000];
        take.midi(3.75, 52, 80);
        take.midi(4.5, 52, 0);
        take.midi(5., 40, 64);
        take.stop(6.);
        let mut s = Session::new(p).unwrap();
        let ids = take.commit(&mut s, 48000, 0, None).unwrap();
        assert_eq!(ids.len(), 3);
        assert_eq!(s.project().assets.len(), 1);
        let notes = s.project().clip(ids[2]).unwrap().notes();
        assert_eq!(notes[0].length, 0.5);
        assert_eq!(notes[1].length, 1.);
        assert!(s.undo());
        assert_eq!(s.project().end(), 0.);
        assert!(s.project().assets.is_empty());
    }
}
