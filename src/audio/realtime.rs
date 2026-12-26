//! Single-producer queues pair the UI with the audio callback. A graph or
//! device queue displaced in the callback always returns to the UI for drop.
#[cfg(target_arch = "wasm32")]
pub(super) mod remote;
use super::{MidiActivity, MidiEvent, Monitor, midi_input, monitor};
use anyhow::{Result, bail, ensure};
use nowdaw_engine::{dsp::*, *};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::*},
};

pub(super) struct Shared {
    frame: AtomicI64,
    beat: AtomicU64,
    record_beat: AtomicU64,
    ack: AtomicU64,
    playing: AtomicBool,
    pub errors: AtomicU32,
    #[cfg(not(target_arch = "wasm32"))]
    pub output_lost: AtomicBool,
    pub xruns: AtomicU32,
    pub drops: AtomicU32,
    captured: AtomicU64,
    plugin_fault: AtomicBool,
    midi_target: AtomicU64,
    preview_asset: AtomicU64,
    preview_position: AtomicU64,
    peaks: [[AtomicU32; 2]; MAX_TRACKS + 1],
    inputs: [[AtomicU32; 2]; MAX_INPUT_PAIRS],
    pub load: AtomicU32,
}
impl Shared {
    fn new() -> Self {
        Self {
            frame: 0.into(),
            beat: 0.into(),
            record_beat: 0.into(),
            ack: 0.into(),
            playing: false.into(),
            errors: 0.into(),
            #[cfg(not(target_arch = "wasm32"))]
            output_lost: false.into(),
            xruns: 0.into(),
            drops: 0.into(),
            captured: 0.into(),
            plugin_fault: false.into(),
            midi_target: 0.into(),
            preview_asset: 0.into(),
            preview_position: 0.into(),
            peaks: std::array::from_fn(|_| [0.into(), 0.into()]),
            inputs: std::array::from_fn(|_| [0.into(), 0.into()]),
            load: 0.into(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Serialize, serde::Deserialize))]
pub struct Flags {
    pub cycle: bool,
    pub click: bool,
    pub monitor: bool,
}
#[derive(Clone, Copy)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Serialize, serde::Deserialize))]
enum Control {
    Transport {
        seq: u64,
        beat: f64,
        playing: bool,
        record: Option<f64>,
        until: Option<f64>,
        replace: bool,
        repeats: Option<Region>,
        capture_mask: u8,
    },
    Flags(Flags),
    Monitor(Monitor),
    Preview(Option<DrumPad>),
    Note {
        track: Id,
        key: u8,
        velocity: u8,
    },
    AllOff,
}
enum Change {
    Graph(Box<Graph>, bool),
    Input(Option<(Consumer<Frame>, usize)>),
    Capture(Producer<Recorded>),
}
// Position counts every input frame, even when the editor cannot drain
// the queue in time. Keep this count monotonic across successive takes.
#[derive(Clone, Copy)]
struct Recorded {
    position: u64,
    frame: Frame,
}

pub struct Client {
    pub rate: u32,
    pub(super) shared: Arc<Shared>,
    control: Producer<Control>,
    changes: Producer<Change>,
    retired: Consumer<Change>,
    recorded: Consumer<Recorded>,
    device_channels: usize,
    capture_mask: u8,
    received: u64,
    midi_tx: Option<Producer<MidiEvent>>,
    performed: Consumer<MidiActivity>,
    seq: u64,
    requested: f64,
    playing: bool,
    flags: Flags,
    monitor: Monitor,
}
pub struct Realtime {
    shared: Arc<Shared>,
    control: Consumer<Control>,
    changes: Consumer<Change>,
    retired: Producer<Change>,
    capture: Producer<Recorded>,
    produced: u64,
    midi_rx: Consumer<MidiEvent>,
    activity: Producer<MidiActivity>,
    keyboard: midi_input::State,
    expression: [Expression; 17],
    input: Option<(Consumer<Frame>, usize)>,
    capture_mask: u8,
    mic: Box<[[Frame; BLOCK]; MAX_INPUT_PAIRS]>,
    graph: Box<Graph>,
    flags: Flags,
    output: monitor::Output,
    frame: i64,
    // Transport, click and recording follow the sound leaving the graph.
    // 'frame' is the read-ahead cursor feeding latency-bearing processors.
    audible: i64,
    priming: usize,
    absolute: u64,
    playing: bool,
    record_at: Option<i64>,
    record_until: Option<i64>,
    repeats: Option<Region>,
    pass: usize,
    replace_score: bool,
    live: [LiveNote; LIVE_VOICES],
    preview: Option<(Id, u64)>,
    cue_zone: SampleZone,
    tail: u32,
    muted: bool,
    pending_ack: u64,
}

pub fn pair(graph: Graph) -> (Client, Realtime) {
    let rate = graph.rate();
    let shared = Arc::new(Shared::new());
    let (control, commands) = RingBuffer::new(1024);
    let (plans, changes) = RingBuffer::new(4);
    let (retired, garbage) = RingBuffer::new(8);
    let (midi_tx, midi_rx) = RingBuffer::new(2048);
    let (activity, performed) = RingBuffer::new(4096);
    let (capture, recorded) = RingBuffer::new(rate as usize * 4);
    (
        Client {
            rate,
            shared: shared.clone(),
            control,
            changes: plans,
            retired: garbage,
            recorded,
            device_channels: 0,
            capture_mask: 1,
            received: 0,
            midi_tx: Some(midi_tx),
            performed,
            seq: 0,
            requested: 0.,
            playing: false,
            flags: Flags::default(),
            monitor: Monitor::default(),
        },
        Realtime {
            shared,
            control: commands,
            changes,
            retired,
            capture,
            produced: 0,
            midi_rx,
            activity,
            keyboard: Default::default(),
            expression: Default::default(),
            input: None,
            capture_mask: 1,
            mic: Box::new([[SILENCE; BLOCK]; MAX_INPUT_PAIRS]),
            graph: Box::new(graph),
            flags: Flags::default(),
            output: monitor::Output::default(),
            frame: 0,
            audible: 0,
            priming: 0,
            absolute: 0,
            playing: false,
            record_at: None,
            record_until: None,
            repeats: None,
            pass: 0,
            replace_score: false,
            live: [LiveNote::default(); LIVE_VOICES],
            preview: None,
            cue_zone: SampleZone::default(),
            tail: 0,
            muted: false,
            pending_ack: 0,
        },
    )
}
impl Client {
    pub fn preview_asset(&mut self, asset: Option<Id>) -> Result<()> {
        self.preview_zone(asset.map(|asset| DrumPad {
            asset,
            zone: SampleZone::default(),
        }))
    }
    pub fn preview_zone(&mut self, pad: Option<DrumPad>) -> Result<()> {
        self.send(Control::Preview(pad))
    }
    /// Currently auditioned project media and elapsed time in seconds.
    pub fn audition(&self) -> Option<(Id, f64)> {
        let id = self.shared.preview_asset.load(Acquire);
        (id != 0).then(|| {
            (
                id,
                self.shared.preview_position.load(Relaxed) as f64 / self.rate as f64,
            )
        })
    }
    /// Connect at most one producer. Hardware input never waits for a UI redraw.
    pub fn take_midi_input(&mut self) -> Option<Producer<MidiEvent>> {
        self.midi_tx.take()
    }
    pub fn next_midi(&mut self) -> Option<MidiActivity> {
        self.performed.pop().ok()
    }
    pub fn target(&self, track: Id) {
        self.shared.midi_target.store(track, Release);
    }

    pub fn beat(&self) -> f64 {
        if !self.synced() {
            return self.requested;
        }
        f64::from_bits(self.shared.beat.load(Acquire))
    }
    /// The display beat wraps at each pass. Recording time keeps advancing
    /// so MIDI events and held notes can cross any number of loop edges.
    pub fn record_beat(&self) -> f64 {
        if self.synced() {
            f64::from_bits(self.shared.record_beat.load(Acquire))
        } else {
            self.requested
        }
    }
    pub fn playing(&self) -> bool {
        if self.synced() {
            self.shared.playing.load(Acquire)
        } else {
            self.playing
        }
    }
    pub fn synced(&self) -> bool {
        self.shared.ack.load(Acquire) == self.seq
    }
    fn send(&mut self, c: Control) -> Result<()> {
        if self.control.push(c).is_err() {
            bail!("audio controls are busy");
        }
        Ok(())
    }
    pub fn transport(&mut self, beat: f64, playing: bool, record: Option<f64>) -> Result<()> {
        self.set_transport(beat, playing, record, None, false, None)
    }
    /// Record the half-open interval after any count-in. The audio callback
    /// stops at the out point even when the editor has not polled recently.
    pub fn punch(&mut self, beat: f64, range: Region, replace: bool) -> Result<()> {
        range.validate()?;
        ensure!(
            beat <= range.start,
            "playback must begin at or before punch-in"
        );
        self.set_transport(
            beat,
            true,
            Some(range.start),
            Some(range.end),
            replace,
            None,
        )
    }
    pub fn loop_takes(&mut self, beat: f64, range: Region) -> Result<()> {
        range.validate()?;
        ensure!(
            beat <= range.start,
            "playback must begin at or before the loop"
        );
        self.set_transport(beat, true, Some(range.start), None, false, Some(range))
    }
    fn set_transport(
        &mut self,
        beat: f64,
        playing: bool,
        record: Option<f64>,
        until: Option<f64>,
        replace: bool,
        repeats: Option<Region>,
    ) -> Result<()> {
        ensure!(
            beat.is_finite() && (-128.0..=MAX_BEAT).contains(&beat),
            "invalid seek target"
        );
        let seq = self.seq + 1;
        self.send(Control::Transport {
            seq,
            beat,
            playing,
            record,
            until,
            replace,
            repeats,
            capture_mask: self.capture_mask,
        })?;
        self.seq = seq;
        self.requested = beat;
        self.playing = playing;
        Ok(())
    }
    pub fn flags(&mut self, flags: Flags) -> Result<()> {
        if self.flags != flags {
            self.send(Control::Flags(flags))?;
            self.flags = flags;
        }
        Ok(())
    }
    pub fn monitor(&mut self, value: Monitor) -> Result<()> {
        ensure!(
            (-60.0..=0.).contains(&value.level_db),
            "invalid listening level"
        );
        if self.monitor != value {
            self.send(Control::Monitor(value))?;
            self.monitor = value;
        }
        Ok(())
    }
    pub fn note(&mut self, track: Id, key: u8, velocity: u8) -> Result<()> {
        self.send(Control::Note {
            track,
            key,
            velocity,
        })
    }
    pub fn all_off(&mut self) {
        let _ = self.send(Control::AllOff);
    }
    pub fn collect(&mut self) {
        while self.retired.pop().is_ok() {}
    }
    pub fn ready(&mut self) -> bool {
        self.collect();
        self.changes.slots() > 0
    }
    fn change(&mut self, change: Change) -> Result<()> {
        self.collect();
        if self.changes.push(change).is_err() {
            bail!("audio engine is busy");
        }
        Ok(())
    }
    pub fn update(&mut self, graph: Graph, reset: bool) -> Result<()> {
        ensure!(graph.rate() == self.rate, "audio rate mismatch");
        self.change(Change::Graph(Box::new(graph), reset))
    }
    pub fn input(&mut self, input: Option<Consumer<Frame>>) -> Result<()> {
        if let Some(rx) = input {
            return self.device_input(rx, 2);
        }
        self.change(Change::Input(None))?;
        self.device_channels = 0;
        self.capture_mask = 1;
        Ok(())
    }

    /// The producer interleaves one stereo frame per device pair. A final
    /// unpaired channel is duplicated into the two halves of its frame.
    pub fn device_input(&mut self, input: Consumer<Frame>, channels: usize) -> Result<()> {
        ensure!(
            (1..=MAX_INPUT_PAIRS * 2).contains(&channels),
            "unsupported input layout"
        );
        self.change(Change::Input(Some((input, channels.div_ceil(2)))))?;
        self.device_channels = channels;
        self.capture_mask = 1;
        Ok(())
    }
    pub fn input_channels(&self) -> usize {
        if cfg!(target_arch = "wasm32") {
            2
        } else {
            self.device_channels
        }
    }
    pub(super) fn prepare_capture(&mut self, mask: u8) -> Result<()> {
        let pairs = mask.count_ones() as usize;
        let capacity = self.rate as usize * 4 * pairs.max(1);
        if capacity > self.recorded.buffer().capacity() {
            ensure!(
                self.recorded.is_empty(),
                "previous recording is still being collected"
            );
            let (send, receive) = RingBuffer::new(capacity);
            self.change(Change::Capture(send))?;
            self.recorded = receive;
        }
        self.capture_mask = mask;
        Ok(())
    }
    pub fn captured(&mut self, dst: &mut Vec<Frame>) {
        self.capture_into(dst, MAX_FRAMES);
    }
    /// Drain through the last published block. A missing interval is
    /// silence, so later overdubs stay on the original timeline. Sampling
    /// the published position before the queue length avoids a race with
    /// frames that arrive while the editor is reading.
    pub fn capture_into(&mut self, dst: &mut Vec<Frame>, limit: usize) {
        let through = self.shared.captured.load(Acquire);
        let n = self.recorded.slots();
        let pad = |dst: &mut Vec<Frame>, gap: u64| {
            let count = gap.min(limit.saturating_sub(dst.len()) as u64) as usize;
            dst.resize(dst.len() + count, SILENCE);
        };
        if n > 0
            && let Ok(chunk) = self.recorded.read_chunk(n)
        {
            let (a, b) = chunk.as_slices();
            dst.reserve(n.min(limit.saturating_sub(dst.len())));
            for item in a.iter().chain(b) {
                if item.position > self.received {
                    pad(dst, item.position - self.received);
                }
                if dst.len() < limit {
                    dst.push(item.frame);
                }
                self.received = item.position + 1;
            }
            chunk.commit_all();
        }
        if through > self.received {
            pad(dst, through - self.received);
            self.received = through;
        }
    }
    pub fn xruns(&self) -> u32 {
        self.shared.xruns.swap(0, AcqRel)
    }
    pub fn peek(&self, track: usize) -> Frame {
        std::array::from_fn(|i| f32::from_bits(self.shared.peaks[track][i].swap(0, Relaxed)))
    }
    pub fn input_peak(&self) -> f32 {
        let [l, r] = self.input_levels(0);
        l.max(r)
    }
    pub fn input_levels(&self, pair: usize) -> Frame {
        self.shared.inputs.get(pair).map_or(SILENCE, |p| {
            std::array::from_fn(|i| f32::from_bits(p[i].swap(0, Relaxed)))
        })
    }
    pub fn errors(&self) -> u32 {
        self.shared.errors.swap(0, AcqRel)
    }
    pub fn drops(&self) -> u32 {
        self.shared.drops.swap(0, AcqRel)
    }
    pub fn plugin_fault(&self) -> bool {
        self.shared.plugin_fault.load(Relaxed)
    }
    pub fn load(&self) -> f32 {
        f32::from_bits(self.shared.load.load(Relaxed))
    }
}
impl Realtime {
    fn apply(&mut self) {
        while self.retired.slots() > 0 {
            let Ok(change) = self.changes.pop() else {
                break;
            };
            let old = match change {
                Change::Graph(mut new, reset) => {
                    let beat = self
                        .graph
                        .project()
                        .timeline()
                        .frame_beat(self.audible, self.graph.rate());
                    let resync = reset
                        || self.graph.latency() != new.latency()
                        || self.graph.project().bpm != new.project().bpm
                        || self.graph.project().tempo_changes != new.project().tempo_changes;
                    if !reset {
                        new.inherit(&mut self.graph);
                    } else {
                        self.live.fill(LiveNote::default());
                        self.preview = None;
                    }
                    if resync {
                        self.frame = new.project().timeline().frame(beat, new.rate());
                        self.audible = self.frame;
                        self.priming = new.latency();
                        new.reset();
                    }
                    Change::Graph(std::mem::replace(&mut self.graph, new), false)
                }
                Change::Input(next) => Change::Input(std::mem::replace(&mut self.input, next)),
                Change::Capture(next) => {
                    Change::Capture(std::mem::replace(&mut self.capture, next))
                }
            };
            // Only this thread can consume a vacant return slot.
            let result = self.retired.push(old);
            debug_assert!(result.is_ok());
        }
        while let Ok(c) = self.control.pop() {
            match c {
                Control::Transport {
                    seq,
                    beat,
                    playing,
                    record,
                    until,
                    replace,
                    repeats,
                    capture_mask,
                } => {
                    let timeline = self.graph.project().timeline();
                    let rate = self.graph.rate();
                    self.frame = timeline.frame(beat, rate);
                    self.audible = self.frame;
                    self.priming = self.graph.latency();
                    self.playing = playing;
                    self.record_at = record.map(|b| timeline.frame(b, rate));
                    self.record_until = until.map(|b| timeline.frame(b, rate));
                    self.replace_score = replace;
                    self.repeats = repeats;
                    self.capture_mask = capture_mask;
                    self.pass = 0;
                    self.preview = None;
                    self.graph.reset();
                    self.tail = 0;
                    self.pending_ack = seq;
                    if record.is_some() {
                        for channel in 0..=16 {
                            for c in Controller::ALL {
                                let v = self.expression[channel as usize].value(c);
                                if v != c.initial() {
                                    self.activity(channel, 0, 0, Some((c, v)));
                                }
                            }
                        }
                    }
                }
                Control::Flags(f) => self.flags = f,
                Control::Monitor(value) => {
                    self.output
                        .set(value, self.graph.rate(), self.absolute == 0)
                }
                Control::Preview(asset) => {
                    self.preview = asset.filter(|_| self.record_at.is_none()).map(|pad| {
                        self.cue_zone = pad.zone;
                        (pad.asset, 0)
                    });
                }
                Control::AllOff => {
                    self.preview = None;
                    self.keyboard = Default::default();
                    self.expression = Default::default();
                    for n in self.live.iter_mut() {
                        n.end.get_or_insert(self.absolute);
                        if n.velocity != 0
                            && self
                                .graph
                                .project()
                                .tracks
                                .iter()
                                .find(|t| t.id == n.track)
                                .and_then(|t| t.instrument.mapping(n.key))
                                .is_some_and(|pad| pad.zone.mode == Playback::OneShot)
                        {
                            n.velocity = 0;
                        }
                    }
                }
                Control::Note {
                    track,
                    key,
                    velocity,
                } => {
                    let channel = self
                        .graph
                        .project()
                        .tracks
                        .iter()
                        .find(|t| t.id == track)
                        .map_or(0, |t| t.midi_channel);
                    self.trigger(track, channel, key, velocity);
                }
            }
        }
        let count = self.midi_rx.slots();
        for _ in 0..count {
            let Ok(event) = self.midi_rx.pop() else {
                break;
            };
            let channel = event.channel();
            if let Some((c, v)) = event.controller() {
                self.hardware_control(0, c, v);
                self.hardware_control(channel, c, v);
                continue;
            }
            if event.reset_controllers() {
                for c in Controller::ALL {
                    self.hardware_control(0, c, c.initial());
                    self.hardware_control(channel, c, c.initial());
                }
            }
            let mut messages = [(0, 0, false); 128];
            let mut n = 0;
            self.keyboard.accept(event, |key, velocity, omni| {
                messages[n] = (key, velocity, omni);
                n += 1;
            });
            for &(key, velocity, omni) in &messages[..n] {
                self.hardware_note(channel, key, velocity, omni);
            }
        }
    }
    fn hardware_control(&mut self, channel: u8, c: Controller, v: i16) {
        let expression = &mut self.expression[channel as usize];
        if expression.value(c) == v {
            return;
        }
        expression.update(c, v, 0, self.graph.rate());
        for n in self
            .live
            .iter_mut()
            .filter(|n| n.velocity > 0 && n.input_channel == channel)
        {
            n.expression.update(
                c,
                v,
                self.absolute.saturating_sub(n.start) as i64,
                self.graph.rate(),
            );
        }
        self.activity(channel, 0, 0, Some((c, v)));
    }
    fn hardware_note(&mut self, channel: u8, key: u8, velocity: u8, omni: bool) {
        if velocity == 0 {
            for n in &mut self.live {
                if n.key == key && (n.input_channel == channel || (omni && n.input_channel == 0)) {
                    n.end.get_or_insert(self.absolute);
                }
            }
        } else {
            let target = self.shared.midi_target.load(Acquire);
            let armed = self
                .graph
                .project()
                .tracks
                .iter()
                .any(|t| t.armed && t.is_instrument());
            for i in 0..self.graph.project().tracks.len() {
                let t = &self.graph.project().tracks[i];
                if t.is_instrument()
                    && (t.midi_channel == 0 || t.midi_channel == channel)
                    && if armed { t.armed } else { t.id == target }
                {
                    self.trigger(t.id, t.midi_channel, key, velocity);
                }
            }
        }
        if omni {
            self.activity(0, key, velocity, None);
        }
        self.activity(channel, key, velocity, None);
    }
    fn activity(
        &mut self,
        channel: u8,
        key: u8,
        velocity: u8,
        controller: Option<(Controller, i16)>,
    ) {
        if channel != 0
            && !self
                .graph
                .project()
                .tracks
                .iter()
                .any(|t| t.midi_channel == channel && (t.armed || controller.is_none()))
        {
            return;
        }
        let beat = self.capture_beat();
        if self
            .activity
            .push(MidiActivity {
                channel,
                controller,
                key,
                velocity,
                beat,
                recording: self.record_at.is_some() && self.playing,
            })
            .is_err()
        {
            self.shared.errors.fetch_add(1, Relaxed);
        }
    }
    fn trigger(&mut self, track: Id, input_channel: u8, key: u8, velocity: u8) {
        for n in self
            .live
            .iter_mut()
            .filter(|n| n.key == key && (n.track == track || track == 0) && n.end.is_none())
        {
            n.end = Some(self.absolute);
        }
        if velocity != 0 {
            let index = self
                .live
                .iter()
                .position(|v| v.velocity == 0)
                .or_else(|| {
                    self.live
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, n)| (n.end.is_none(), n.start))
                        .map(|(i, _)| i)
                })
                .unwrap_or(0);
            self.live[index] = LiveNote {
                track,
                input_channel,
                key,
                velocity,
                start: self.absolute,
                end: None,
                expression: self.expression[input_channel as usize],
            };
        }
    }
    fn audible_beat(&self) -> f64 {
        self.graph
            .project()
            .timeline()
            .frame_beat(self.audible, self.graph.rate())
    }
    fn capture_beat(&self) -> f64 {
        let timeline = self.graph.project().timeline();
        let rate = self.graph.rate();
        let beat = timeline.frame_beat(self.audible, rate);
        let Some(range) = self.repeats else {
            return beat;
        };
        let position = if self.audible == timeline.frame(range.start, rate) {
            range.start
        } else if self.audible == timeline.frame(range.end, rate) {
            range.end
        } else {
            beat
        };
        position + self.pass as f64 * range.len()
    }
    pub fn process(&mut self, out: &mut [Frame]) {
        self.apply();
        if self.graph.service_plugins() {
            self.tail = self.graph.rate() * 3;
        }
        self.graph.peaks.fill(SILENCE);
        let rate = self.graph.rate();
        let p = self.graph.project();
        let timeline = p.timeline();
        let cycle = self.repeats.unwrap_or(p.cycle);
        let a = timeline.frame(cycle.start, rate);
        let b = timeline.frame(cycle.end, rate);
        let end = self.graph.playback_end();
        let looped =
            (self.repeats.is_some() || (self.flags.cycle && self.record_at.is_none())) && b > a;
        let mut i = 0;
        while i < out.len() {
            let mut n = (out.len() - i).min(BLOCK);
            if self.playing
                && let Some(stop) = self.record_until
            {
                if self.audible >= stop {
                    self.playing = false;
                } else if self.priming == 0 {
                    n = n.min((stop - self.audible) as usize);
                }
                if self.replace_score
                    && let Some(start) = self.record_at
                    && self.frame < start
                {
                    n = n.min((start - self.frame) as usize);
                }
            }
            if self.playing && self.priming > 0 {
                n = n.min(self.priming);
            }
            if self.playing && looped {
                if self.frame >= b {
                    self.frame = a;
                }
                if self.audible >= b {
                    self.audible = a;
                    if self.repeats.is_some() {
                        self.pass += 1;
                    }
                }
                n = (n as i64).min(b - self.frame).min(b - self.audible) as usize;
            }
            if self.playing && !looped && self.record_at.is_none() && self.audible >= end {
                self.playing = false;
            }
            self.render_block(&mut out[i..i + n]);
            if self.preview.is_some() {
                self.mix_preview(&mut out[i..i + n]);
            }
            self.output.process(&mut out[i..i + n]);
            if self.playing {
                self.frame += n as i64;
                if self.priming > 0 {
                    self.priming -= n;
                } else {
                    self.audible += n as i64;
                    if self.record_until.is_some_and(|stop| self.audible >= stop)
                        || (self.repeats.is_some()
                            && self.pass + 1 == MAX_PASSES
                            && self.audible >= b)
                    {
                        self.playing = false;
                    }
                }
            }
            self.absolute += n as u64;
            i += n;
        }
        for (src, dst) in self.graph.peaks.iter().zip(&self.shared.peaks) {
            for k in 0..2 {
                dst[k].fetch_max(src[k].to_bits(), Relaxed);
            }
        }
        self.shared
            .plugin_fault
            .store(self.graph.plugin_fault, Relaxed);
        self.shared.frame.store(self.audible, Release);
        self.shared
            .record_beat
            .store(self.capture_beat().to_bits(), Release);
        self.shared
            .beat
            .store(self.audible_beat().to_bits(), Release);
        let (asset, position) = self.preview.unwrap_or_default();
        self.shared.preview_position.store(position, Relaxed);
        self.shared.preview_asset.store(asset, Release);
        self.shared.playing.store(self.playing, Release);
        self.shared.captured.store(self.produced, Release);
        self.shared.ack.store(self.pending_ack, Release);
    }
    // Audition is a separate, attenuated cue. It is never routed back into
    // the take, project, insert chain or a file bounce.
    fn mix_preview(&mut self, out: &mut [Frame]) {
        let Some((id, mut at)) = self.preview.take() else {
            return;
        };
        let p = self.graph.project();
        let Some(sample) = p.assets.get(&id) else {
            return;
        };
        let rate = self.graph.rate() as f64;
        if self.cue_zone.validate(sample).is_err() {
            return;
        }
        let reader = self.cue_zone.reader(sample, 0.);
        let length = if self.cue_zone.mode == Playback::Loop {
            u64::MAX
        } else {
            (reader.duration() * rate).ceil() as u64
        };
        let gain = 0.25 * db(p.master_db).min(1.);
        for dst in out {
            if at >= length {
                return;
            }
            let s = reader.frame(at as f64 / rate);
            let ramp = (at.min(length - 1 - at) as f64 / (rate * 0.003)).min(1.) as f32;
            for i in 0..2 {
                dst[i] += s[i] * ramp * gain;
            }
            at += 1;
        }
        if at < length {
            self.preview = Some((id, at));
        }
    }
    #[inline]
    fn record_frame(&mut self, frame: Frame) {
        let position = self.produced;
        self.produced += 1;
        if self.capture.push(Recorded { position, frame }).is_err() {
            self.shared.drops.fetch_add(1, Relaxed);
        }
    }
    fn render_block(&mut self, out: &mut [Frame]) {
        let pairs = self.input.as_ref().map_or(0, |(_, pairs)| *pairs);
        if pairs != 0 {
            let mut peaks = [SILENCE; MAX_INPUT_PAIRS];
            let selected = self.capture_mask.count_ones() as usize;
            for i in 0..out.len() {
                let recording = self
                    .record_at
                    .is_some_and(|at| self.audible + i as i64 >= at)
                    && self.playing
                    && self.priming == 0;
                let (input, _) = self.input.as_mut().unwrap();
                let available = input.slots() >= pairs;
                if !available && recording && selected != 0 {
                    self.shared.drops.fetch_add(1, Relaxed);
                }
                for (pair, peak) in peaks.iter_mut().take(pairs).enumerate() {
                    let frame = if available {
                        input.pop().unwrap_or(SILENCE)
                    } else {
                        SILENCE
                    };
                    self.mic[pair][i] = frame;
                    for ch in 0..2 {
                        peak[ch] = peak[ch].max(frame[ch].abs());
                    }
                }
                if recording && selected != 0 {
                    if self.capture.slots() < selected {
                        self.produced += selected as u64;
                        self.shared.drops.fetch_add(1, Relaxed);
                    } else {
                        for pair in 0..pairs {
                            if self.capture_mask & (1 << pair) != 0 {
                                self.record_frame(self.mic[pair][i]);
                            }
                        }
                    }
                }
            }
            for (dst, peak) in self.shared.inputs.iter().zip(peaks).take(pairs) {
                for (meter, value) in dst.iter().zip(peak) {
                    meter.fetch_max(value.to_bits(), Relaxed);
                }
            }
        }
        let rate = self.graph.rate();
        let mut notes = false;
        for n in &mut self.live {
            if n.velocity == 0 {
                continue;
            }
            let Some(t) = self.graph.project().tracks.iter().find(|t| t.id == n.track) else {
                n.velocity = 0;
                continue;
            };
            if let Some(end) = n.end {
                let release = t.instrument.release.max(0.002);
                let retire = t
                    .instrument
                    .one_shot_tail(self.graph.project(), n.key, rate)
                    .map_or(end + (release * rate as f32).ceil() as u64, |span| {
                        n.start + span
                    });
                if self.absolute >= retire {
                    n.velocity = 0;
                    continue;
                }
            }
            notes = true;
        }
        if notes || self.flags.monitor || self.playing {
            self.tail = rate * 3;
        }
        if self.tail == 0 {
            if !self.muted {
                self.graph.reset();
                self.muted = true;
            }
            out.fill(SILENCE);
            return;
        }
        self.muted = false;
        self.tail = self.tail.saturating_sub(out.len() as u32);
        let time = self.graph.time(self.frame, self.absolute, self.playing);
        let mut inputs: [&[Frame]; MAX_INPUT_PAIRS] = [&[]; MAX_INPUT_PAIRS];
        if self.flags.monitor {
            for (dst, src) in inputs.iter_mut().zip(self.mic.iter()).take(pairs) {
                *dst = &src[..out.len()];
            }
        }
        self.graph.block_with_inputs(
            time,
            out,
            &self.live,
            &inputs,
            self.replace_score && self.record_at.is_some_and(|at| self.frame >= at),
        );
        if self.playing
            && self.priming == 0
            && (self.flags.click || self.record_at.is_some_and(|at| self.audible < at))
        {
            let timeline = self.graph.project().timeline();
            let bars = self.graph.project().bars();
            let (mut from, mut next, mut accent) = bars.click(timeline, self.audible, rate);
            for (i, x) in out.iter_mut().enumerate() {
                let frame = self.audible + i as i64;
                if !self.flags.click && self.record_at.is_none_or(|at| frame >= at) {
                    break;
                }
                if frame >= next {
                    (from, next, accent) = bars.click(timeline, frame, rate);
                }
                let t = (frame - from) as f32 / rate as f32;
                if t < 0.042 {
                    let hz = if accent { 1720. } else { 1010. };
                    let click = 0.28 * (std::f32::consts::TAU * hz * t).sin() * (-110. * t).exp();
                    x[0] += click;
                    x[1] += click;
                }
            }
        }
    }
}
