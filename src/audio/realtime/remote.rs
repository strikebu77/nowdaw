//! Two instances of the same WASM module. The UI hands commands to a worker
//! while an AudioWorklet exchanges a fixed pool of buffers with that worker.
//! The audio clock must not depend on rendering the editor or receiving RAF.
use super::*;
use crate::audio::{InputSender, Settings};
use js_sys::Float32Array;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;
use web_time::Instant;

#[wasm_bindgen(module = "/web/bridge.js")]
extern "C" {
    fn sendProject(json: &str, reset: bool);
    fn sendSource(id: u64, name: &str, rate: u32, pcm: Float32Array);
    fn sendControls(json: &str, target: u64);
}

#[derive(Serialize, Deserialize)]
struct Report {
    frame: i64,
    beat: f64,
    record_beat: f64,
    ack: u64,
    playing: bool,
    recording: bool,
    drops: u32,
    fault: bool,
    load: f32,
    preview: Option<(Id, u64)>,
    input: Frame,
    peaks: Vec<Frame>,
    master: Frame,
    midi: Vec<MidiActivity>,
}
fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}

/// Main thread end of the realtime client's queues. PCM transfers only when
/// the Arc changes. Editing a fader or a note never resends the recordings.
pub(in crate::audio) struct Bridge {
    rt: Realtime,
    target: Id,
    initialized: bool,
    capture: Vec<Frame>,
}
impl Bridge {
    pub fn new(rt: Realtime) -> Self {
        Self {
            rt,
            target: 0,
            initialized: false,
            capture: Vec::new(),
        }
    }
    pub fn disconnect(&mut self) {
        self.rt.audible = self.rt.shared.frame.load(Acquire);
        self.rt.frame = self.rt.audible;
        self.rt.playing = false;
        self.rt.pending_ack = self.rt.shared.ack.load(Acquire);
    }
    pub fn simulate(&mut self, seconds: f64) {
        let mut buffer = [SILENCE; BLOCK];
        let mut left = (seconds * self.rt.graph.rate() as f64) as usize;
        while left > 0 {
            let n = left.min(BLOCK);
            self.rt.process(&mut buffer[..n]);
            left -= n;
        }
    }
    pub fn flush(&mut self) -> Result<()> {
        let mut next = None;
        let mut reset = !self.initialized;
        while let Ok(change) = self.rt.changes.pop() {
            if let Change::Graph(graph, replace) = change {
                next = Some(graph);
                reset |= replace;
            }
        }
        let current = self.rt.graph.project();
        if let Some(project) = next
            .as_ref()
            .map(|g| g.project())
            .or((!self.initialized).then_some(current))
        {
            for (&id, s) in &project.assets {
                if self.initialized
                    && current.assets.get(&id).is_some_and(|old| {
                        old.rate == s.rate
                            && old.name == s.name
                            && Arc::ptr_eq(&old.frames, &s.frames)
                    })
                {
                    continue;
                }
                sendSource(
                    id,
                    &s.name,
                    s.rate,
                    Float32Array::from(s.frames.as_flattened()),
                );
            }
            sendProject(&serde_json::to_string(project)?, reset);
            self.initialized = true;
        }
        if let Some(graph) = next {
            self.rt.graph = graph;
        }
        let target = self.rt.shared.midi_target.load(Acquire);
        if !self.rt.control.is_empty() || self.target != target {
            let mut messages = vec![];
            while let Ok(message) = self.rt.control.pop() {
                messages.push(message);
            }
            sendControls(&serde_json::to_string(&messages)?, target);
            self.target = target;
        }
        Ok(())
    }
    pub fn receive(&mut self, json: &str, data: Float32Array) -> Result<()> {
        let report: Report = serde_json::from_str(json)?;
        if data.length() > 0 {
            self.capture.resize(data.length() as usize / 2, SILENCE);
            data.copy_to(self.capture.as_flattened_mut());
            for &sample in &self.capture {
                self.rt.record_frame(sample);
            }
        }
        let shared = &self.rt.shared;
        shared.captured.store(self.rt.produced, Release);
        for event in report.midi {
            if self.rt.activity.push(event).is_err() {
                shared.errors.fetch_add(1, Relaxed);
            }
        }
        let (asset, position) = report.preview.unwrap_or_default();
        shared.preview_position.store(position, Relaxed);
        shared.preview_asset.store(asset, Release);
        for (m, peak) in shared.inputs[0].iter().zip(report.input) {
            m.fetch_max(peak.to_bits(), Relaxed);
        }
        for (i, peaks) in report
            .peaks
            .into_iter()
            .enumerate()
            .chain([(MAX_TRACKS, report.master)])
        {
            for (dst, s) in shared.peaks[i].iter().zip(peaks) {
                dst.fetch_max(s.to_bits(), Relaxed);
            }
        }
        shared.load.store(report.load.to_bits(), Relaxed);
        shared.plugin_fault.store(report.fault, Relaxed);
        shared.drops.fetch_add(report.drops, Relaxed);
        shared.beat.store(report.beat.to_bits(), Release);
        shared
            .record_beat
            .store(report.record_beat.to_bits(), Release);
        shared.frame.store(report.frame, Release);
        shared.playing.store(report.playing, Release);
        // Receipt of stop is only visible after the final capture packets.
        shared.ack.store(report.ack, Release);
        Ok(())
    }
}

/// Worker-only entry point. The Rust renderer, MIDI handling and transport
/// are shared with the native hardware callback and the engine tests.
#[wasm_bindgen]
pub struct AudioRenderer {
    client: Client,
    rt: Realtime,
    sources: BTreeMap<Id, Sample>,
    midi: Producer<MidiEvent>,
    input: Option<InputSender>,
    settings: Settings,
    frames: [Frame; 512],
    captured: Vec<Frame>,
    load: f32,
}
#[wasm_bindgen]
impl AudioRenderer {
    #[wasm_bindgen(constructor)]
    pub fn new(rate: u32, settings: &str) -> Result<AudioRenderer, JsValue> {
        let graph = Graph::new(&Project::default(), rate).map_err(js_error)?;
        let (mut client, rt) = pair(graph);
        let midi = client.take_midi_input().expect("MIDI producer");
        Ok(Self {
            client,
            rt,
            sources: BTreeMap::new(),
            midi,
            input: None,
            settings: serde_json::from_str(settings).map_err(js_error)?,
            frames: [SILENCE; 512],
            captured: Vec::with_capacity(4096),
            load: 0.,
        })
    }
    pub fn source(
        &mut self,
        id: u64,
        name: &str,
        rate: u32,
        data: Float32Array,
    ) -> Result<(), JsValue> {
        let mut pcm = vec![SILENCE; data.length() as usize / 2];
        data.copy_to(pcm.as_flattened_mut());
        self.sources
            .insert(id, Sample::new(name.into(), rate, pcm).map_err(js_error)?);
        Ok(())
    }
    pub fn project(&mut self, json: &str, reset: bool) -> Result<(), JsValue> {
        let mut project: Project = serde_json::from_str(json).map_err(js_error)?;
        self.sources.retain(|id, _| project.assets.contains_key(id));
        for (id, s) in &mut project.assets {
            *s = self
                .sources
                .get(id)
                .ok_or_else(|| js_error("missing source"))?
                .clone();
        }
        let graph = Graph::new(&project, self.client.rate).map_err(js_error)?;
        // This runs between callbacks on the worker. Consume the graph now,
        // even while the audio context is suspended, to keep the queue bounded.
        self.client.update(graph, reset).map_err(js_error)?;
        self.rt.apply();
        self.client.collect();
        Ok(())
    }
    pub fn controls(&mut self, json: &str, target: Id) -> Result<(), JsValue> {
        self.client.target(target);
        for c in serde_json::from_str::<Vec<Control>>(json).map_err(js_error)? {
            self.client.send(c).map_err(js_error)?;
        }
        self.rt.apply();
        Ok(())
    }
    pub fn midi(&mut self, status: u8, key: u8, value: u8) {
        if let Some(event) = MidiEvent::parse(&[status, key, value])
            && self.midi.push(event).is_err()
        {
            self.client.all_off();
        }
    }
    pub fn input(&mut self, on: bool) -> Result<(), JsValue> {
        let rx = if on {
            let (sender, rx) = InputSender::new(&self.client, self.client.rate, 1);
            self.input = Some(sender);
            Some(rx)
        } else {
            self.input = None;
            None
        };
        self.client.input(rx).map_err(js_error)?;
        self.rt.apply();
        self.client.collect();
        Ok(())
    }
    pub fn render(&mut self, packet: Float32Array, missed: u32) {
        let start = Instant::now();
        if let Some(sender) = &mut self.input {
            packet.copy_to(self.frames.as_flattened_mut());
            for frame in &self.frames {
                sender.feed(&[if self.settings.stereo {
                    *frame
                } else {
                    [frame[self.settings.channel.min(1)]; 2]
                }]);
            }
            self.rt.shared.drops.fetch_add(missed, Relaxed);
        }
        self.rt.process(&mut self.frames);
        packet.copy_from(self.frames.as_flattened());
        self.load =
            0.9 * self.load + 0.1 * start.elapsed().as_secs_f32() * self.client.rate as f32 / 512.;
    }
    pub fn capture(&mut self) -> Float32Array {
        self.captured.clear();
        self.client.captured(&mut self.captured);
        Float32Array::from(self.captured.as_flattened())
    }
    pub fn report(&mut self) -> Result<String, JsValue> {
        let mut midi = vec![];
        while let Some(event) = self.client.next_midi() {
            midi.push(event);
        }
        let report = Report {
            frame: self.rt.audible,
            // The UI owns transport sequence numbers. The worker's client
            // only forwards them, so its speculative cursor is never current.
            beat: self.rt.audible_beat(),
            record_beat: self.rt.capture_beat(),
            ack: self.rt.pending_ack,
            playing: self.rt.playing,
            recording: self.rt.record_at.is_some_and(|at| self.rt.audible >= at),
            drops: self.client.drops(),
            fault: self.client.plugin_fault(),
            load: self.load,
            preview: self.rt.preview,
            input: self.client.input_levels(0),
            peaks: (0..self.rt.graph.project().tracks.len())
                .map(|i| self.client.peek(i))
                .collect(),
            master: self.client.peek(MAX_TRACKS),
            midi,
        };
        serde_json::to_string(&report).map_err(js_error)
    }
}
