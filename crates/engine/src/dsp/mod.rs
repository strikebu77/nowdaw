//! Compile immutable session data into sample-addressed events on the control thread.
//! Rendering is allocation-free. Both hardware playback and file export drive the same graph.
mod analysis;
pub use analysis::Analysis;
mod effects;
mod expression;
use expression::Curve;
pub use expression::Expression;
mod notes;
mod print;
mod stretch;
pub use notes::{MAX_PLUGIN_EVENTS, PluginNote};
pub use print::{bounce_track, consolidate};
pub use stretch::stretch_audio;
pub mod synth;
use crate::*;
use anyhow::{Context, Result, ensure};
pub use effects::Plugin;
use effects::{Alignment, Slot};
use std::io::Write;

pub const BLOCK: usize = 256;
pub const LIVE_VOICES: usize = 64;
pub const SILENCE: Frame = [0.; 2];
#[inline]
pub fn db(db: f32) -> f32 {
    if db <= -90. {
        0.
    } else {
        10f32.powf(db * 0.05)
    }
}
pub fn to_db(amp: f32) -> f32 {
    20. * amp.abs().max(0.00001).log10()
}
pub fn beat_frame(beat: f64, bpm: f64, rate: u32) -> i64 {
    (beat * (60. * rate as f64 / bpm)).round() as i64
}
pub fn frame_beat(frame: i64, bpm: f64, rate: u32) -> f64 {
    frame as f64 * bpm / (60. * rate as f64)
}

#[derive(Debug, Clone, Copy)]
pub struct Time {
    pub frame: i64,
    pub absolute: u64,
    pub rate: u32,
    pub bpm: f64,
    pub beat_offset: f64,
    pub meter: Meter,
    pub bar_anchor: (f64, i64),
    pub playing: bool,
}
impl Time {
    pub fn beat(self) -> f64 {
        self.beat_at(self.frame)
    }
    pub fn beat_at(self, frame: i64) -> f64 {
        frame_beat(frame, self.bpm, self.rate) + self.beat_offset
    }
    /// Beat of the current downbeat and zero-based bar number.
    pub fn downbeat(self) -> (f64, i64) {
        let (start, index) = self.bar_anchor;
        let mut delta = ((self.beat() - start) / self.meter.bar()).floor() as i64;
        // A musical boundary can land just after its nearest sample. Use
        // the same rounding as the click when publishing host transport.
        let next = start + (delta + 1) as f64 * self.meter.bar();
        if beat_frame(next - self.beat_offset, self.bpm, self.rate) <= self.frame {
            delta += 1;
        }
        if index > 0 {
            delta = delta.max(0)
        }
        (start + delta as f64 * self.meter.bar(), index + delta)
    }
    fn delayed(mut self, delay: usize, timeline: Timeline<'_>) -> Self {
        if delay > 0 {
            self.frame -= delay as i64;
            (self.bpm, self.beat_offset, _) = timeline.at_frame(self.frame, self.rate);
            let section = timeline.bars.at_frame(timeline, self.frame, self.rate);
            self.meter = section.meter;
            self.bar_anchor = (section.start, section.index);
        }
        self
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub struct LiveNote {
    pub track: Id,
    /// Retain the input route until release, even if the track is reassigned.
    pub input_channel: u8,
    pub key: u8,
    pub velocity: u8,
    pub start: u64,
    pub end: Option<u64>,
    pub expression: Expression,
}

#[derive(Clone, Copy)]
enum Source {
    Note {
        origin: i64,
        off: i64,
        key: u8,
        velocity: u8,
    },
    Audio {
        asset: Id,
        channels: Channels,
        from: f64,
        step: f64,
    },
}
#[derive(Clone, Copy)]
struct Event {
    first: i64,
    end: i64,
    through: i64,
    fade_start: i64,
    fade_end: i64,
    fade: [i64; 2],
    curves: [FadeCurve; 2],
    gain: f32,
    source: Source,
}
impl Event {
    fn compile(p: &Project, t: &Track, rate: u32) -> Vec<Self> {
        let mut events = vec![];
        let timeline = p.timeline();
        let frame = |b| timeline.frame(b, rate);
        let external = t
            .effects
            .first()
            .is_some_and(|fx| fx.enabled && fx.is_instrument());
        if external {
            for n in midi::played_notes(t, true) {
                let first = frame(n.start);
                let end = frame(n.end).max(first + 1);
                events.push(Event {
                    first,
                    end,
                    through: end,
                    fade_start: first,
                    fade_end: end,
                    fade: [0; 2],
                    curves: Default::default(),
                    gain: 1.,
                    source: Source::Note {
                        origin: first,
                        off: end,
                        key: n.key,
                        velocity: n.velocity,
                    },
                });
            }
        }
        for c in t.clips.iter().filter(|c| !external && !c.muted) {
            let start = frame(c.beat);
            let stop = frame(c.end());
            let mut add = |first: i64, end: i64, source: Source| {
                let first = first.max(start);
                let end = end.min(stop);
                if first < end {
                    events.push(Event {
                        first,
                        end,
                        through: end,
                        fade_start: frame(c.beat - c.fade_offsets[0]),
                        fade_end: frame(c.end() + c.fade_offsets[1]),
                        curves: c.fade_curves,
                        fade: {
                            let a = c.beat - c.fade_offsets[0];
                            let b = c.end() + c.fade_offsets[1];
                            [
                                frame(a + c.fades[0]) - frame(a),
                                frame(b) - frame(b - c.fades[1]),
                            ]
                        },
                        gain: db(c.gain_db),
                        source,
                    });
                }
            };
            match &c.content {
                Content::Midi { notes, offset, .. } => {
                    let tail = (t.instrument.release.max(0.002) * rate as f32).ceil() as i64;
                    for n in notes.iter() {
                        let origin = frame(c.beat + n.beat - offset);
                        let off = frame(c.beat + n.end() - offset);
                        let key = (n.key as i16 + c.transpose as i16).clamp(0, 127) as u8;
                        let end = t
                            .instrument
                            .one_shot_tail(p, key, rate)
                            .map_or(off + tail, |len| origin + len as i64);
                        add(
                            origin,
                            end,
                            Source::Note {
                                origin,
                                off,
                                key,
                                velocity: n.velocity,
                            },
                        );
                    }
                }
                Content::Audio {
                    asset,
                    channels,
                    seconds,
                    speed,
                    reverse,
                } => {
                    let sr = p.assets[asset].rate as f64;
                    let step = sr / rate as f64 * speed * 2f64.powf(c.transpose as f64 / 12.);
                    // Snap the original source origin once. Rounding each edit
                    // independently moves the waveform at fractional-frame cuts.
                    let base = if *reverse {
                        p.assets[asset].frames.len() as f64
                    } else {
                        0.
                    };
                    let step = if *reverse { -step } else { step };
                    let timeline = timeline.seconds(c.beat) * rate as f64;
                    let origin = (timeline - (seconds * sr - base) / step).round();
                    let from = base - u8::from(*reverse) as f64 + (start as f64 - origin) * step;
                    add(
                        start,
                        stop,
                        Source::Audio {
                            asset: *asset,
                            channels: *channels,
                            from,
                            step,
                        },
                    );
                }
            }
        }
        events.sort_by_key(|e| e.first);
        let mut max_end = i64::MIN;
        for e in &mut events {
            max_end = max_end.max(e.end);
            e.through = max_end;
        }
        events
    }
    fn render(&self, time: Time, buffer: &mut [Frame], p: &Project, t: &Track, curve: &Curve) {
        let start = time.frame.max(self.first);
        let end = (time.frame + buffer.len() as i64).min(self.end);
        if start >= end {
            return;
        }
        let dst = &mut buffer[(start - time.frame) as usize..(end - time.frame) as usize];
        let mut mix = |index: usize, x: Frame| {
            let at = start + index as i64;
            let mut amp = self.gain;
            if self.fade[0] > 0 && at - self.fade_start < self.fade[0] {
                amp *= self.curves[0].sample(at - self.fade_start, self.fade[0]);
            }
            if self.fade[1] > 0 && self.fade_end - at <= self.fade[1] {
                amp *= self.curves[1].sample(self.fade_end - at - 1, self.fade[1]);
            }
            dst[index][0] += x[0] * amp;
            dst[index][1] += x[1] * amp;
        };
        match self.source {
            Source::Note {
                origin,
                off,
                key,
                velocity,
            } => {
                let held = (off - origin) as f64 / time.rate as f64;
                let sample = t.instrument.player(p, key);
                let osc =
                    synth::Oscillator::new(&t.instrument, sample, time.rate as f64, key, velocity);
                let rate = time.rate as f64;
                if curve.0.is_empty() {
                    for i in 0..(end - start) as usize {
                        mix(
                            i,
                            osc.frame((start - origin + i as i64) as f64 / rate, held),
                        );
                    }
                } else {
                    let initial = curve.at(origin).phase(origin, time.rate);
                    let mut state = curve.at(start);
                    let mut next = curve.0.partition_point(|(at, _)| *at <= start);
                    for at in start..end {
                        while next < curve.0.len() && curve.0[next].0 <= at {
                            state = curve.0[next].1;
                            next += 1;
                        }
                        let age = (at - origin) as f64 / rate;
                        let pitched = (state.phase(at, time.rate) - initial) / rate;
                        mix(
                            (at - start) as usize,
                            osc.expressive(age, held, pitched, state.gain),
                        );
                    }
                }
            }
            Source::Audio {
                asset,
                channels,
                from,
                step,
            } => {
                let sample = &p.assets[&asset];
                for i in 0..(end - start) as usize {
                    mix(
                        i,
                        channels
                            .map(sample.at(from + (start - self.first + i as i64) as f64 * step)),
                    );
                }
            }
        }
    }
}

type Tap = Option<Box<[Frame; BLOCK]>>;
struct Chain(Vec<(Id, Slot)>);
impl Chain {
    fn new(fx: &[Effect], rate: u32, tracks: &[Track]) -> Self {
        Self(
            fx.iter()
                .map(|f| {
                    let mut slot = Slot::new(f.kind, rate);
                    if f.enabled
                        && let Some(id) = f.sidechain
                    {
                        slot.detector = tracks.iter().position(|t| t.id == id).map(|i| (i, id));
                    }
                    (f.id, slot)
                })
                .collect(),
        )
    }
    // Predict latency and detector buffer sizes without changing a running
    // graph. Reject an over-budget plugin before allocating any delay lines.
    fn arrival(
        &self,
        mut at: usize,
        ends: &[usize],
        update: (Id, usize),
        key_cost: &mut usize,
    ) -> usize {
        for (id, slot) in &self.0 {
            if let Some((source, _)) = slot.detector {
                *key_cost = key_cost.saturating_add(at.saturating_sub(ends[source]));
                at = at.max(ends[source]);
            }
            at = at.saturating_add(if *id == update.0 {
                update.1
            } else {
                slot.dry.len()
            });
        }
        at
    }
    fn prepare(&mut self, mut at: usize, ends: &[usize]) {
        for (_, slot) in &mut self.0 {
            if let Some((source, _)) = slot.detector {
                let key = ends[source];
                slot.main_delay.prepare(key.saturating_sub(at));
                slot.key_delay.prepare(at.saturating_sub(key));
                at = at.max(key);
            }
            at += slot.dry.len();
        }
    }
    fn inherit(&mut self, old: &mut Self) {
        for (id, s) in &mut self.0 {
            if let Some((_, prev)) = old.0.iter_mut().find(|(i, _)| i == id) {
                s.inherit(prev);
            }
        }
    }
    fn run(
        &mut self,
        samples: &mut [Frame],
        fx: &[Effect],
        mut time: Time,
        notes: &[PluginNote],
        timeline: Timeline<'_>,
        keys: &[Tap],
    ) -> bool {
        let mut ok = true;
        for ((_, slot), f) in self.0.iter_mut().zip(fx) {
            let key = slot
                .detector
                .and_then(|(i, _)| keys[i].as_ref().map(|b| &b[..samples.len()]));
            slot.main_delay.apply(samples);
            time = time.delayed(slot.main_delay.len(), timeline);
            ok &= slot.run(samples, f, time, notes, timeline, key);
            time = time.delayed(slot.dry.len(), timeline);
        }
        ok
    }
    fn reset(&mut self) {
        for (_, s) in &mut self.0 {
            s.reset();
        }
    }
}
struct Channel {
    id: Id,
    events: Vec<Event>,
    expression: Curve,
    chain: Chain,
    alignment: Alignment,
    input_latency: usize,
    send_alignment: Alignment,
    notes: Option<notes::Stream>,
    awake: bool,
}
impl Channel {
    fn reset(&mut self) {
        if let Some(stream) = &mut self.notes {
            stream.reset();
        }
        self.chain.reset();
        self.alignment.reset();
        self.send_alignment.reset();
        self.awake = false;
    }
}

pub struct Graph {
    project: Project,
    rate: u32,
    playback_end: i64,
    routing: routing::Routing,
    buses: Vec<Tap>,
    keys: Vec<Tap>,
    external_slots: Vec<(usize, usize)>,
    updated: bool,
    channels: Vec<Channel>,
    master: Chain,
    track_latency: usize,
    tempo_offsets: Vec<usize>,
    latency: usize,
    returns: [Slot; 2],
    pub peaks: [Frame; MAX_TRACKS + 1],
    pub plugin_fault: bool,
}
impl Graph {
    pub fn new(project: &Project, rate: u32) -> Result<Self> {
        project.validate()?;
        ensure!(
            (8000..=384000).contains(&rate),
            "invalid render sample rate"
        );
        let channels = project
            .tracks
            .iter()
            .map(|t| Channel {
                id: t.id,
                events: Event::compile(project, t, rate),
                expression: Curve::new(t, project.timeline(), rate),
                chain: Chain::new(&t.effects, rate, &project.tracks),
                alignment: Default::default(),
                input_latency: 0,
                send_alignment: Default::default(),
                notes: t
                    .effects
                    .first()
                    .is_some_and(|fx| fx.enabled && fx.is_instrument())
                    .then(notes::Stream::new),
                awake: false,
            })
            .collect();
        let master = Chain::new(&project.master_fx, rate, &project.tracks);
        let routing = routing::Routing::new(project)?;
        let returns = [
            Slot::new(FxKind::Reverb, rate),
            Slot::new(FxKind::Delay, rate),
        ];
        Ok(Self {
            project: project.clone(),
            rate,
            playback_end: project.timeline().frame(
                (project.end() + project.bars().at(project.end()).meter.bar())
                    .max(project.cycle.end),
                rate,
            ),
            keys: routing.key[..project.tracks.len()]
                .iter()
                .map(|&needed| needed.then(|| Box::new([SILENCE; BLOCK])))
                .collect(),
            routing,
            buses: project
                .tracks
                .iter()
                .map(|t| t.is_bus().then(|| Box::new([SILENCE; BLOCK])))
                .collect(),
            external_slots: project
                .tracks
                .iter()
                .map(|t| &t.effects)
                .chain([&project.master_fx])
                .enumerate()
                .flat_map(|(channel, fx)| {
                    fx.iter()
                        .enumerate()
                        .filter(|(_, f)| f.enabled && f.external.is_some())
                        .map(move |(slot, _)| (channel, slot))
                })
                .collect(),
            updated: true,
            channels,
            master,
            track_latency: 0,
            tempo_offsets: vec![0],
            latency: 0,
            returns,
            peaks: [SILENCE; MAX_TRACKS + 1],
            plugin_fault: false,
        })
    }
    pub fn project(&self) -> &Project {
        &self.project
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn playback_end(&self) -> i64 {
        self.playback_end
    }
    pub fn service_plugins(&mut self) -> bool {
        let mut wake = false;
        for &(channel, index) in &self.external_slots {
            let (effects, chain) = if channel == self.channels.len() {
                (&self.project.master_fx, &mut self.master)
            } else {
                (
                    &self.project.tracks[channel].effects,
                    &mut self.channels[channel].chain,
                )
            };
            if let Some(plugin) = &mut chain.0[index].1.plugin
                && let Some(ext) = &effects[index].external
            {
                wake |= plugin.service(&ext.params, self.updated);
            }
        }
        self.updated = false;
        wake
    }
    pub fn time(&self, frame: i64, absolute: u64, playing: bool) -> Time {
        let timeline = self.project.timeline();
        let (bpm, beat_offset, _) = timeline.at_frame(frame, self.rate);
        let section = timeline.bars.at_frame(timeline, frame, self.rate);
        Time {
            frame,
            absolute,
            rate: self.rate,
            bpm,
            beat_offset,
            meter: section.meter,
            bar_anchor: (section.start, section.index),
            playing,
        }
    }
    /// A generation token identifies a particular loaded instance. A pending
    /// token with no processor inherits the ongoing instance at the next swap.
    pub fn attach(
        &mut self,
        id: Id,
        generation: u64,
        plugin: Option<Box<dyn Plugin>>,
    ) -> Result<()> {
        self.attach_timed(id, generation, plugin, 0)
    }
    /// Host latency, in frames. The realtime graph is causal. Offline bounces
    /// trim this many leading frames and flush the same number at the end.
    pub fn latency(&self) -> usize {
        self.latency
    }
    pub fn attach_timed(
        &mut self,
        id: Id,
        generation: u64,
        plugin: Option<Box<dyn Plugin>>,
        latency: usize,
    ) -> Result<()> {
        let effect = self
            .project
            .master_fx
            .iter()
            .chain(self.project.tracks.iter().flat_map(|t| &t.effects))
            .find(|f| f.id == id)
            .context("insert not found")?;
        ensure!(effect.kind.is_external(), "expected an external insert");
        let latency = if effect.enabled { latency } else { 0 };
        // Find the latest input arrival at each summing point before
        // allocating delay lines. Sends bypass downstream buses, so their
        // alignment accounts for all remaining latency up to the master.
        let mut key_cost = 0;
        let mut ends = [0usize; MAX_TRACKS];
        let mut arrivals = [0usize; MAX_TRACKS + 1];
        for &idx in &self.routing.order {
            let at = self.channels[idx].chain.arrival(
                arrivals[idx],
                &ends,
                (id, latency),
                &mut key_cost,
            );
            ends[idx] = at;
            let dest = self.routing.output[idx].unwrap_or(MAX_TRACKS);
            arrivals[dest] = arrivals[dest].max(at);
        }
        let track_delay = arrivals[MAX_TRACKS];
        let total = self
            .master
            .arrival(track_delay, &ends, (id, latency), &mut key_cost);
        let master_delay = total - track_delay;
        ensure!(
            total <= self.rate as usize * 2
                && (track_delay * self.channels.len() + master_delay).saturating_add(key_cost)
                    <= 8_000_000,
            "plugin compensation exceeds two seconds or the delay memory budget"
        );
        let slot = self
            .channels
            .iter_mut()
            .flat_map(|ch| &mut ch.chain.0)
            .chain(&mut self.master.0)
            .find(|(i, _)| *i == id)
            .context("insert not found")?;
        slot.1.generation = generation;
        slot.1.plugin = plugin;
        slot.1.dry.prepare(latency);
        self.track_latency = track_delay;
        self.latency = total;
        self.master.prepare(track_delay, &ends);
        for (idx, ch) in self.channels.iter_mut().enumerate() {
            let destination = arrivals[self.routing.output[idx].unwrap_or(MAX_TRACKS)];
            ch.input_latency = arrivals[idx];
            ch.chain.prepare(ch.input_latency, &ends);
            ch.alignment.prepare(destination - ends[idx]);
            ch.send_alignment.prepare(track_delay - destination);
        }
        // Each plugin gets one tempo per process call. Split the signal
        // path at the exact sample a tempo event reaches each delay tap.
        if !self.project.tempo_changes.is_empty() {
            self.tempo_offsets.clear();
            self.tempo_offsets.push(0);
            for (chain, mut delay) in self
                .channels
                .iter()
                .map(|ch| (&ch.chain, ch.input_latency))
                .chain([(&self.master, self.track_latency)])
            {
                self.tempo_offsets.push(delay);
                for (_, slot) in &chain.0 {
                    delay += slot.main_delay.len() + slot.dry.len();
                    self.tempo_offsets.push(delay);
                }
            }
            self.tempo_offsets.sort_unstable();
            self.tempo_offsets.dedup();
        }
        Ok(())
    }
    pub fn inherit(&mut self, old: &mut Self) {
        if self.rate != old.rate {
            return;
        }
        for ch in &mut self.channels {
            if let Some(prev) = old.channels.iter_mut().find(|t| t.id == ch.id) {
                if ch.notes.is_some()
                    && prev.notes.is_some()
                    && ch.chain.0[0].0 == prev.chain.0[0].0
                    && ch.chain.0[0].1.generation == prev.chain.0[0].1.generation
                {
                    std::mem::swap(&mut ch.notes, &mut prev.notes);
                }
                ch.awake = prev.awake;
                ch.chain.inherit(&mut prev.chain);
                if ch.alignment.len() == prev.alignment.len() {
                    std::mem::swap(&mut ch.alignment, &mut prev.alignment);
                }
                if ch.send_alignment.len() == prev.send_alignment.len() {
                    std::mem::swap(&mut ch.send_alignment, &mut prev.send_alignment);
                }
            }
        }
        self.master.inherit(&mut old.master);
        std::mem::swap(&mut self.returns, &mut old.returns);
    }
    pub fn reset(&mut self) {
        for ch in &mut self.channels {
            ch.reset();
        }
        self.master.reset();
        for r in &mut self.returns {
            r.reset();
        }
        self.peaks.fill(SILENCE);
        self.plugin_fault = false;
    }
    pub fn render(&mut self, frame: i64, buffer: &mut [Frame]) {
        for (i, b) in buffer.chunks_mut(BLOCK).enumerate() {
            let at = frame + (i * BLOCK) as i64;
            self.block(self.time(at, at.max(0) as u64, true), b, &[], None);
        }
    }
    /// The caller splits at loop boundaries. `input` is monitored on armed audio tracks.
    pub fn block(
        &mut self,
        time: Time,
        out: &mut [Frame],
        live: &[LiveNote],
        input: Option<&[Frame]>,
    ) {
        self.block_with_punch(time, out, live, input, false)
    }
    /// Silence the existing performance on armed channels while punching in.
    /// Live input, metering and all inserts still run.
    pub fn block_with_punch(
        &mut self,
        time: Time,
        out: &mut [Frame],
        live: &[LiveNote],
        input: Option<&[Frame]>,
        mute_armed: bool,
    ) {
        self.block_with_inputs(time, out, live, &[input.unwrap_or_default()], mute_armed)
    }

    /// Device pairs are planar slices of stereo frames. Each armed track
    /// monitors only its assigned pair, including across tempo boundaries.
    pub fn block_with_inputs(
        &mut self,
        time: Time,
        out: &mut [Frame],
        live: &[LiveNote],
        inputs: &[&[Frame]],
        mute_armed: bool,
    ) {
        debug_assert!(out.len() <= BLOCK);
        if !time.playing
            || (self.project.tempo_changes.is_empty() && self.project.meter_changes.is_empty())
        {
            self.mix_block(time, out, live, inputs, 0, mute_armed);
            return;
        }
        let mut start = 0;
        while start < out.len() {
            let frame = time.frame + start as i64;
            let mut end = out.len();
            for &delay in &self.tempo_offsets {
                let position = frame - delay as i64;
                if let Some(next) = self.project.timeline().next_event(position, self.rate)
                    && next - position < (end - start) as i64
                {
                    end = start + (next - position) as usize;
                }
            }
            let at = self.time(frame, time.absolute + start as u64, true);
            self.mix_block(at, &mut out[start..end], live, inputs, start, mute_armed);
            start = end;
        }
    }
    fn mix_block(
        &mut self,
        time: Time,
        out: &mut [Frame],
        live: &[LiveNote],
        inputs: &[&[Frame]],
        start: usize,
        mute_armed: bool,
    ) {
        out.fill(SILENCE);
        let p = &self.project;
        let timeline = p.timeline();
        let mix_time = time.delayed(self.track_latency, timeline);
        let mut returns = [[SILENCE; BLOCK]; 2];
        let mut temp = [SILENCE; BLOCK];
        let data = &mut temp[..out.len()];
        for bus in self.buses.iter_mut().flatten() {
            bus[..out.len()].fill(SILENCE);
        }
        for &idx in &self.routing.order {
            let ch = &mut self.channels[idx];
            let t = &p.tracks[idx];
            if !self.routing.process[idx] {
                if ch.awake {
                    ch.reset();
                }
                continue;
            }
            ch.awake = true;
            if let Some(bus) = &self.buses[idx] {
                data.copy_from_slice(&bus[..out.len()]);
            } else {
                data.fill(SILENCE);
            }
            let play_score = !(mute_armed && t.armed);
            if let Some(stream) = &mut ch.notes {
                if stream
                    .prepare(
                        time,
                        out.len(),
                        t.id,
                        if play_score { &ch.events } else { &[] },
                        live,
                        play_score.then_some(&ch.expression),
                    )
                    .is_none()
                {
                    self.plugin_fault = true;
                    if let Some(key) = &mut self.keys[idx] {
                        key[..out.len()].fill(SILENCE);
                    }
                    ch.reset();
                    continue;
                }
            } else if time.playing && play_score {
                let first = ch.events.partition_point(|e| e.through <= time.frame);
                for e in &ch.events[first..] {
                    if e.first >= time.frame + out.len() as i64 {
                        break;
                    }
                    e.render(time, data, p, t, &ch.expression);
                }
            }
            if t.is_audio() {
                if t.armed
                    && let Some(input) = inputs
                        .get(t.input_pair as usize)
                        .and_then(|pair| pair.get(start..))
                {
                    for (dst, s) in data.iter_mut().zip(input) {
                        let s = t.input.map(*s);
                        dst[0] += s[0];
                        dst[1] += s[1];
                    }
                }
            } else if ch.notes.is_none() && !t.is_bus() {
                for n in live.iter().filter(|n| n.track == t.id && n.velocity > 0) {
                    let sample = t.instrument.player(p, n.key);
                    let osc = synth::Oscillator::new(
                        &t.instrument,
                        sample,
                        time.rate as f64,
                        n.key,
                        n.velocity,
                    );
                    let held = n.end.map_or(f64::INFINITY, |end| {
                        end.saturating_sub(n.start) as f64 / time.rate as f64
                    });
                    for (i, d) in data.iter_mut().enumerate() {
                        let Some(age) = (time.absolute + i as u64).checked_sub(n.start) else {
                            continue;
                        };
                        let phase = n.expression.phase(age as i64, time.rate);
                        let x = osc.expressive(
                            age as f64 / time.rate as f64,
                            held,
                            phase / time.rate as f64,
                            n.expression.gain,
                        );
                        d[0] += x[0];
                        d[1] += x[1];
                    }
                }
            }
            let notes = ch.notes.as_ref().map_or(&[][..], |s| s.events.as_slice());
            let input_time = time.delayed(ch.input_latency, timeline);
            self.plugin_fault |= !ch
                .chain
                .run(data, &t.effects, input_time, notes, timeline, &self.keys);
            if let Some(key) = &mut self.keys[idx] {
                key[..out.len()].copy_from_slice(data);
            }
            ch.alignment.apply(data);
            let audible = self.routing.audible[idx];
            // A hidden bus may need its own inputs to build a detector
            // signal. Never route a hidden detector into an audible bus.
            let mix = audible
                || (!t.mute
                    && self.routing.output[idx]
                        .is_some_and(|parent| !self.routing.audible[parent]));
            let fixed = t.automation.iter().all(Vec::is_empty);
            let mut gain = balance(t.volume_db, t.pan);
            let mut send = t.sends;
            let destination = if let Some(parent) = self.routing.output[idx] {
                &mut self.buses[parent].as_mut().expect("validated bus")[..out.len()]
            } else {
                &mut *out
            };
            let delta = ch.send_alignment.len() as i64;
            for (i, (dst, s)) in destination.iter_mut().zip(data.iter()).enumerate() {
                if !fixed {
                    let frame = mix_time.frame + if time.playing { i as i64 } else { 0 };
                    let at = timeline.frame_beat(frame + delta, time.rate);
                    let send_at = if delta == 0 {
                        at
                    } else {
                        timeline.frame_beat(frame, time.rate)
                    };
                    gain = balance(t.value(Lane::Volume, at), t.value(Lane::Pan, at));
                    send = [
                        t.value(Lane::Reverb, send_at),
                        t.value(Lane::Delay, send_at),
                    ];
                }
                let post = [s[0] * gain[0], s[1] * gain[1]];
                let wet = ch.send_alignment.next(post);
                for k in 0..2 {
                    if mix {
                        dst[k] += post[k];
                    }
                    if audible {
                        self.peaks[idx][k] = self.peaks[idx][k].max(post[k].abs());
                        returns[0][i][k] += wet[k] * send[0];
                        returns[1][i][k] += wet[k] * send[1];
                    }
                }
            }
        }
        for (i, ret) in returns.iter_mut().enumerate() {
            let params = if i == 0 {
                [0.72, 0.68, 0.5, 1.]
            } else {
                [
                    ((45. / mix_time.bpm as f32 - 0.025) / 0.94).clamp(0., 1.),
                    0.40,
                    0.62,
                    1.,
                ]
            };
            self.returns[i].builtin(&mut ret[..out.len()], params, self.rate as f32, None);
            for (y, r) in out.iter_mut().zip(ret) {
                y[0] += r[0];
                y[1] += r[1];
            }
        }
        let gain = db(p.master_db);
        for y in out.iter_mut() {
            y[0] *= gain;
            y[1] *= gain;
        }
        self.plugin_fault |=
            !self
                .master
                .run(out, &p.master_fx, mix_time, &[], timeline, &self.keys);
        for s in out.iter_mut() {
            for (x, peak) in s.iter_mut().zip(&mut self.peaks[MAX_TRACKS]) {
                if !x.is_finite() {
                    *x = 0.;
                }
                *peak = peak.max(x.abs());
            }
        }
    }
}
fn balance(level: f32, pan: f32) -> Frame {
    let gain = db(level);
    [
        gain * (1. - pan.max(0.)).sqrt(),
        gain * (1. + pan.min(0.)).sqrt(),
    ]
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounce {
    pub rate: u32,
    pub format: WavFormat,
    pub range: Option<Region>,
    pub tail: f64,
}
impl Default for Bounce {
    fn default() -> Self {
        Self {
            rate: 48000,
            format: WavFormat::Pcm24,
            range: None,
            tail: 1.5,
        }
    }
}
impl Bounce {
    pub fn bounds(self, p: &Project) -> Result<(i64, u64)> {
        ensure!(
            (0.0..=60.).contains(&self.tail) && (8000..=384000).contains(&self.rate),
            "invalid bounce settings"
        );
        let r = self.range.unwrap_or(Region {
            start: 0.,
            end: p.end(),
        });
        r.validate().context("nothing to export")?;
        let first = p.timeline().frame(r.start, self.rate);
        let last = p.timeline().frame(r.end, self.rate);
        ensure!(last > first, "empty export range");
        Ok((
            first,
            (last - first) as u64 + (self.tail * self.rate as f64).round() as u64,
        ))
    }
    pub fn write<W: Write>(
        self,
        graph: &mut Graph,
        out: W,
        progress: impl FnMut(f32) -> bool,
    ) -> Result<W> {
        self.write_gain(graph, out, 0., progress)
    }
    /// Apply a constant trim after the master chain, before dithering.
    pub fn write_gain<W: Write>(
        self,
        graph: &mut Graph,
        out: W,
        gain_db: f64,
        progress: impl FnMut(f32) -> bool,
    ) -> Result<W> {
        ensure!(
            (-96.0..=36.0).contains(&gain_db),
            "export gain must be −96 to +36 dB"
        );
        let (_, n) = self.bounds(graph.project())?;
        let mut writer = WavWriter::new(out, self.rate, n, self.format)?;
        let gain = 10f64.powf(gain_db / 20.) as f32;
        let mut scaled = [SILENCE; BLOCK];
        self.stream(graph, progress, |data| {
            if gain == 1. {
                return writer.write(data);
            }
            let result = &mut scaled[..data.len()];
            for (dst, src) in result.iter_mut().zip(data) {
                *dst = src.map(|v| v * gain);
                ensure!(dst.iter().all(|v| v.is_finite()), "export gain overflow");
            }
            writer.write(result)
        })?;
        writer.finish()
    }
    /// Send post-fader stereo frames to a file, analysis pass or track print.
    /// Latency and effect tails are handled identically for all destinations.
    pub fn stream(
        self,
        graph: &mut Graph,
        mut progress: impl FnMut(f32) -> bool,
        mut consume: impl FnMut(&[Frame]) -> Result<()>,
    ) -> Result<()> {
        ensure!(graph.rate() == self.rate, "render rate mismatch");
        let (first, n) = self.bounds(graph.project())?;
        let last = graph.project().timeline().frame(
            self.range.map_or_else(|| graph.project().end(), |r| r.end),
            self.rate,
        );
        graph.reset();
        let mut frames = [SILENCE; BLOCK];
        let mut offset = 0;
        let skip = graph.latency() as u64;
        let processed = n + skip;
        while offset < processed {
            let at = first + offset as i64;
            let playing = at < last;
            let mut count = (processed - offset).min(BLOCK as u64) as usize;
            if playing {
                count = count.min((last - at) as usize);
            }
            let data = &mut frames[..count];
            graph.block(graph.time(at, offset, playing), data, &[], None);
            ensure!(
                !graph.plugin_fault,
                "missing or failed external plugin, bypass it before bouncing"
            );
            let begin = skip.saturating_sub(offset).min(count as u64) as usize;
            if begin < count {
                consume(&data[begin..])?;
            }
            offset += count as u64;
            ensure!(
                progress(offset as f32 / processed as f32),
                "export cancelled"
            );
        }
        Ok(())
    }
}
