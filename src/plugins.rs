//! Native CLAP and VST3 insert host. Only an explicit user file choice loads a library.
//! Paths in session manifests are lookup keys, never load requests.
mod extensions;
mod vst;
use anyhow::{Context, Result, ensure};
use clack_extensions::{
    audio_ports::{AudioPortInfoBuffer, PluginAudioPorts},
    latency::PluginLatency,
    note_ports::{NoteDialect, NotePortInfoBuffer, PluginNotePorts},
    params::{ParamInfoBuffer, ParamInfoFlags, PluginParams},
};
use clack_host::{
    events::{
        EventFlags,
        event_types::{
            MidiEvent, NoteExpressionEvent, NoteExpressionType, NoteOffEvent, NoteOnEvent,
            ParamValueEvent, TransportEvent, TransportFlags,
        },
        io::InputEventBuffer,
    },
    prelude::*,
};
use extensions::{Processing, restore_state, save_state};
use nowdaw_engine::{
    Controller, Effect, External, Frame, FxKind, Id, Parameter, Project,
    dsp::{BLOCK, Graph, MAX_PLUGIN_EVENTS, Plugin, PluginNote, Time},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    path::Path,
    sync::atomic::{AtomicBool, Ordering::*},
};

#[derive(Default)]
struct Requests {
    main: Option<std::thread::ThreadId>,
    gui_closed: AtomicBool,
    gui_destroyed: AtomicBool,
    callback: AtomicBool,
    restart: AtomicBool,
    flush: AtomicBool,
    wake: AtomicBool,
    latency_changed: AtomicBool,
}
impl<'a> SharedHandler<'a> for Requests {
    fn request_restart(&self) {
        self.restart.store(true, Release);
    }
    fn request_process(&self) {
        self.wake.store(true, Release);
    }
    fn request_callback(&self) {
        self.callback.store(true, Release);
    }
}
struct Host;
struct Main<'a>(&'a Requests);
impl<'a> MainThreadHandler<'a> for Main<'a> {}
impl HostHandlers for Host {
    type Shared<'a> = Requests;
    type MainThread<'a> = Main<'a>;
    type AudioProcessor<'a> = ();
    fn declare_extensions(builder: &mut HostExtensions<Self>, _: &Requests) {
        builder
            .register::<clack_extensions::thread_check::HostThreadCheck>()
            .register::<clack_extensions::params::HostParams>()
            .register::<clack_extensions::latency::HostLatency>()
            .register::<clack_extensions::gui::HostGui>();
    }
}
type Instance = PluginInstance<Host>;

#[derive(Clone, Copy)]
struct Layout {
    input: usize,
    output: usize,
    dialect: Option<NoteDialect>,
}
impl Layout {
    fn inspect(instance: &mut Instance) -> Result<Self> {
        let h = instance.plugin_handle();
        let ports = h
            .get_extension::<PluginAudioPorts>()
            .context("plugin lacks an audio ports extension")?;
        let channels = |input: bool| -> Result<usize> {
            let count = ports.count(&h, input);
            if input && count == 0 {
                return Ok(0);
            }
            ensure!(
                count == 1,
                "only a single audio bus per direction is supported"
            );
            let mut buf = AudioPortInfoBuffer::new();
            let info = ports
                .get(&h, 0, input, &mut buf)
                .context("missing CLAP audio port")?;
            ensure!(
                matches!(info.channel_count, 1 | 2),
                "select a mono or stereo plugin"
            );
            Ok(info.channel_count as usize)
        };
        let input = channels(true)?;
        let output = channels(false)?;
        let dialect = if input == 0 {
            let api = h
                .get_extension::<PluginNotePorts>()
                .context("plugin needs a note input")?;
            ensure!(api.count(&h, true) > 0, "instrument needs a note input");
            let mut buf = NotePortInfoBuffer::new();
            let info = api
                .get(&h, 0, true, &mut buf)
                .context("missing note input")?;
            Some(
                [NoteDialect::Clap, NoteDialect::Midi]
                    .into_iter()
                    .find(|d| info.supported_dialects.supports(*d))
                    .context("instrument needs CLAP notes or MIDI 1.0")?,
            )
        } else {
            None
        };
        Ok(Self {
            input,
            output,
            dialect,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Descriptor {
    pub path: String,
    pub id: String,
    pub name: String,
}
impl Descriptor {
    pub fn kind(&self) -> FxKind {
        if vst::is_module(Path::new(&self.path)) {
            FxKind::Vst3
        } else {
            FxKind::Clap
        }
    }
}
#[derive(Clone, Default)]
pub struct Library {
    entries: BTreeMap<String, PluginEntry>,
    descriptors: Vec<Descriptor>,
}
impl Library {
    pub fn descriptors(&self) -> &[Descriptor] {
        &self.descriptors
    }
    /// Native libraries execute code in-process. The UI only offers this after the user
    /// has chosen a trusted local file. No project, agent or discovery path calls it.
    pub fn load_trusted(&mut self, path: &Path) -> Result<Vec<Descriptor>> {
        let path = path.canonicalize()?;
        ensure!(
            vst::is_module(&path)
                || path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("clap")),
            "select a .clap or .vst3 plugin"
        );
        let key = path
            .to_str()
            .context("plugin path must be UTF-8")?
            .to_owned();
        if self.descriptors.iter().any(|d| d.path == key) {
            return Ok(self
                .descriptors
                .iter()
                .filter(|d| d.path == key)
                .cloned()
                .collect());
        }
        if vst::is_module(&path) {
            let list = vst::descriptors(&path, key)?;
            self.descriptors.extend(list.clone());
            return Ok(list);
        }
        // SAFETY: this is the explicit native-code trust boundary. Like any native
        // host, we require the selected library to implement CLAP's ABI and contracts.
        let entry = unsafe { PluginEntry::load(&path) }?;
        let factory = entry.get_plugin_factory().context("missing CLAP factory")?;
        let mut list = vec![];
        for desc in factory.plugin_descriptors().take(4096) {
            let Some(id) = desc.id() else { continue };
            let id = id.to_str()?.to_owned();
            let name = desc
                .name()
                .map_or_else(|| id.clone(), |n| n.to_string_lossy().to_string());
            list.push(Descriptor {
                path: key.clone(),
                id,
                name,
            });
        }
        ensure!(!list.is_empty(), "no plugins found in this library");
        self.descriptors.extend(list.clone());
        self.entries.insert(key, entry);
        Ok(list)
    }
    fn instantiate(&self, path: &str, id: &str) -> Result<(Instance, Layout)> {
        let entry = self
            .entries
            .get(path)
            .context("Plugin unavailable. Choose Relink to select its .clap file.")?;
        ensure!(
            self.descriptors
                .iter()
                .any(|d| d.path == path && d.id == id),
            "unknown plugin identifier"
        );
        let info = HostInfo::new("NowDAW", "NowDAW", "", env!("CARGO_PKG_VERSION"))?;
        let mut instance = Instance::new(
            |_| Requests {
                main: Some(std::thread::current().id()),
                ..Default::default()
            },
            |shared| Main(shared),
            entry,
            &CString::new(id)?,
            &info,
        )?;
        let layout = Layout::inspect(&mut instance)?;
        Ok((instance, layout))
    }
    fn restored(&self, ext: &External) -> Result<(Instance, Layout)> {
        let (mut instance, layout) = self.instantiate(&ext.path, &ext.identifier)?;
        ensure!(
            ext.instrument == layout.dialect.is_some(),
            "plugin capabilities have changed, reinsert the plugin"
        );
        restore_state(&mut instance, ext.state.as_deref())?;
        let actual = parameters(&mut instance)?;
        validate_params(&actual, ext)?;
        Ok((instance, layout))
    }
    pub(crate) fn available(&self, ext: &External) -> bool {
        self.descriptors
            .iter()
            .any(|d| d.path == ext.path && d.id == ext.identifier)
    }

    /// The new module was explicitly selected in the trusted file dialog.
    /// Check every affected state before changing any path, including bypassed
    /// inserts that would otherwise stay unchecked until their next activation.
    pub(crate) fn relink(
        &self,
        session: &mut nowdaw_engine::Session,
        target: (Id, Id),
        selected: &[Descriptor],
        all: bool,
        rate: u32,
    ) -> Result<usize> {
        let p = session.project();
        let original = p.effect(target.0, target.1)?;
        let old = original
            .external
            .as_deref()
            .context("choose an external plugin")?;
        let d = selected
            .iter()
            .find(|d| d.kind() == original.kind && d.id == old.identifier)
            .context("the selected library does not contain this plugin")?;
        ensure!(
            self.descriptors
                .iter()
                .any(|loaded| loaded.id == d.id && loaded.path == d.path),
            "choose a trusted plugin library first"
        );
        let mut matches = Vec::new();
        for (track, chain) in
            std::iter::once((0, &p.master_fx)).chain(p.tracks.iter().map(|t| (t.id, &t.effects)))
        {
            for fx in chain {
                let Some(ext) = fx.external.as_deref() else {
                    continue;
                };
                if fx.kind != original.kind
                    || ext.path != old.path
                    || ext.identifier != old.identifier
                    || (!all && fx.id != original.id)
                {
                    continue;
                }
                let mut candidate = ext.clone();
                candidate.path.clone_from(&d.path);
                if fx.kind == FxKind::Vst3 {
                    vst::restored(self, &candidate, rate)?;
                } else {
                    self.restored(&candidate)?;
                }
                matches.push((track, fx.id));
            }
        }
        let count = matches.len();
        if old.path != d.path {
            session.edit("Relink plugin", |p| {
                for (track, id) in matches {
                    let fx = p.effect_mut(track, id)?;
                    fx.external
                        .as_mut()
                        .context("plugin was removed")?
                        .path
                        .clone_from(&d.path);
                }
                Ok(())
            })?;
        }
        Ok(count)
    }

    pub fn inspect(&self, d: &Descriptor) -> Result<External> {
        if d.kind() == FxKind::Vst3 {
            return vst::inspect(self, d);
        }
        let (mut instance, layout) = self.instantiate(&d.path, &d.id)?;
        let params = parameters(&mut instance)?;
        Ok(External {
            path: d.path.clone(),
            identifier: d.id.clone(),
            name: d.name.clone(),
            instrument: layout.dialect.is_some(),
            state: save_state(&mut instance).unwrap_or(None),
            params,
        })
    }
}
fn parameters(instance: &mut Instance) -> Result<Vec<Parameter>> {
    let h = instance.plugin_handle();
    let mut list = vec![];
    if let Some(api) = h.get_extension::<PluginParams>() {
        let mut buf = ParamInfoBuffer::new();
        let n = api.count(&h);
        ensure!(n <= 65536, "too many plugin parameters");
        for i in 0..n {
            let Some(p) = api.get_info(&h, i, &mut buf) else {
                continue;
            };
            if p.flags
                .intersects(ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY)
            {
                continue;
            }
            if !p.min_value.is_finite() || !p.max_value.is_finite() || p.min_value >= p.max_value {
                continue;
            }
            let value = api.get_value(&h, p.id).unwrap_or(p.default_value);
            if !value.is_finite() {
                continue;
            }
            list.push(Parameter {
                id: p.id.get(),
                name: String::from_utf8_lossy(p.name).into_owned(),
                min: p.min_value,
                max: p.max_value,
                value: value.clamp(p.min_value, p.max_value),
                stepped: p.flags.contains(ParamInfoFlags::IS_STEPPED),
                automatable: p.flags.contains(ParamInfoFlags::IS_AUTOMATABLE),
                automation: Default::default(),
                default_value: p
                    .default_value
                    .is_finite()
                    .then(|| p.default_value.clamp(p.min_value, p.max_value)),
            });
        }
    }
    Ok(list)
}

// Fixed-capacity typed events use a single allocation on the control thread.
enum Message {
    Parameter(ParamValueEvent),
    On(NoteOnEvent),
    Off(NoteOffEvent),
    Midi(MidiEvent),
    Expression(NoteExpressionEvent),
}
struct Messages(Vec<Message>);
impl InputEventBuffer for Messages {
    fn len(&self) -> u32 {
        self.0.len() as u32
    }
    fn get(&self, index: u32) -> Option<&UnknownEvent> {
        Some(match self.0.get(index as usize)? {
            Message::Parameter(p) => p.as_unknown(),
            Message::On(p) => p.as_unknown(),
            Message::Off(p) => p.as_unknown(),
            Message::Midi(p) => p.as_unknown(),
            Message::Expression(p) => p.as_unknown(),
        })
    }
}

struct Processor {
    handle: PluginAudioProcessor<Host>,
    inputs: AudioPorts,
    outputs: AudioPorts,
    events: Messages,
    layout: Layout,
    last: Vec<f64>,
    failed: bool,
}
impl Drop for Processor {
    fn drop(&mut self) {
        let _scope = Processing::enter();
        self.handle.ensure_processing_stopped();
    }
}
impl Processor {
    fn changed_params(&mut self, params: &[Parameter], beat: Option<f64>) {
        self.events.0.clear();
        for (p, last) in params.iter().zip(&mut self.last) {
            let value = if let Some(beat) = beat {
                p.at(beat)
            } else if p.automation.is_empty() {
                p.value
            } else {
                continue;
            };
            if value != *last {
                self.events.0.push(Message::Parameter(ParamValueEvent::new(
                    0,
                    ClapId::new(p.id),
                    Pckn::match_all(),
                    value,
                )));
                *last = value;
            }
        }
    }
}
impl Plugin for Processor {
    fn service(&mut self, params: &[Parameter], updated: bool) -> bool {
        let (wake, flush) = self
            .handle
            .access_shared_handler(|r| (r.wake.swap(false, AcqRel), r.flush.swap(false, AcqRel)));
        if (updated || flush) && params.len() == self.last.len() && !self.failed {
            self.changed_params(params, None);
            if flush || !self.events.0.is_empty() {
                let _scope = Processing::enter();
                let mut h = self.handle.plugin_handle();
                if let Some(api) = h.get_extension::<PluginParams>() {
                    api.flush_active(
                        &mut h,
                        &InputEvents::from_buffer(&self.events),
                        &mut OutputEvents::void(),
                    );
                }
            }
        }
        wake
    }
    fn reset(&mut self) {
        let _scope = Processing::enter();
        self.handle.reset();
        self.failed = false;
    }
    fn process(
        &mut self,
        data: &mut [Frame],
        params: &[Parameter],
        time: Time,
        notes: &[PluginNote],
    ) -> bool {
        let _scope = Processing::enter();
        if self.failed
            || params.len() != self.last.len()
            || params.len() + notes.len() > self.events.0.capacity()
        {
            return false;
        }
        self.run_timed(data, params, time, notes)
    }
}

/// CLAP and VST3 share one automation clock, including partial blocks at seeks.
trait Chunked {
    fn process_chunk(
        &mut self,
        data: &mut [Frame],
        params: &[Parameter],
        time: Time,
        notes: &[PluginNote],
        base: u32,
        beat: f64,
    ) -> bool;

    fn run_timed(
        &mut self,
        data: &mut [Frame],
        params: &[Parameter],
        time: Time,
        notes: &[PluginNote],
    ) -> bool {
        if !time.playing || params.iter().all(|p| p.automation.is_empty()) {
            return self.process_chunk(data, params, time, notes, 0, time.beat());
        }
        // 32-frame control ticks anchored to the absolute song position.
        // Each sub-block begins with parameter events at offset zero. This
        // also works for processors which read only the last value per call.
        const TICK: i64 = 32;
        let mut at = 0;
        let mut remaining = notes;
        while at < data.len() {
            let frame = time.frame + at as i64;
            let phase = frame.rem_euclid(TICK);
            let stop = (at + (TICK - phase) as usize).min(data.len());
            let n = remaining.partition_point(|note| note.offset < stop as u32);
            let sub = Time {
                frame,
                absolute: time.absolute + at as u64,
                ..time
            };
            let beat = time.beat_at(frame - phase);
            if !self.process_chunk(
                &mut data[at..stop],
                params,
                sub,
                &remaining[..n],
                at as u32,
                beat,
            ) {
                return false;
            }
            remaining = &remaining[n..];
            at = stop;
        }
        true
    }
}
impl Chunked for Processor {
    fn process_chunk(
        &mut self,
        data: &mut [Frame],
        params: &[Parameter],
        time: Time,
        notes: &[PluginNote],
        base: u32,
        beat: f64,
    ) -> bool {
        self.changed_params(params, Some(beat));
        for n in notes {
            if let Some((c, v)) = n.controller {
                let event = match self.layout.dialect {
                    Some(NoteDialect::Clap) => {
                        let (kind, value) = match c {
                            Controller::PitchBend => (
                                NoteExpressionType::Tuning,
                                2. * v as f64 / if v < 0 { 8192. } else { 8191. },
                            ),
                            Controller::Modulation => {
                                (NoteExpressionType::Vibrato, v as f64 / 127.)
                            }
                            Controller::Expression => {
                                (NoteExpressionType::Expression, v as f64 / 127.)
                            }
                        };
                        Message::Expression(NoteExpressionEvent::new(
                            n.offset - base,
                            Pckn::match_all(),
                            kind,
                            value,
                        ))
                    }
                    Some(NoteDialect::Midi) => {
                        Message::Midi(MidiEvent::new(n.offset - base, 0, c.bytes(v)))
                    }
                    _ => return false,
                };
                self.events.0.push(event);
                continue;
            }
            let addr = Pckn::new(0u16, 0u16, u16::from(n.key), n.id);
            let msg = match self.layout.dialect {
                Some(NoteDialect::Clap) if n.velocity == 0 => {
                    Message::Off(NoteOffEvent::new(n.offset - base, addr, 0.))
                }
                Some(NoteDialect::Clap) => Message::On(NoteOnEvent::new(
                    n.offset - base,
                    addr,
                    n.velocity as f64 / 127.,
                )),
                Some(NoteDialect::Midi) => Message::Midi(MidiEvent::new(
                    n.offset - base,
                    0,
                    [if n.velocity == 0 { 0x80 } else { 0x90 }, n.key, n.velocity],
                )),
                _ => return false,
            };
            self.events.0.push(msg);
        }
        let mut input = [[0.; BLOCK]; 2];
        let mut output = [[0.; BLOCK]; 2];
        let n = data.len();
        let a = if self.layout.input == 0 {
            InputAudioBuffers::empty()
        } else {
            for (i, s) in data.iter().enumerate() {
                input[0][i] = if self.layout.input == 1 {
                    (s[0] + s[1]) * 0.5
                } else {
                    s[0]
                };
                input[1][i] = s[1];
            }
            self.inputs.with_input_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_input_only(
                    input[..self.layout.input]
                        .iter_mut()
                        .map(|x| InputChannel::variable(&mut x[..n])),
                ),
            }])
        };
        let mut b = self.outputs.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only(
                output[..self.layout.output].iter_mut().map(|x| &mut x[..n]),
            ),
        }]);
        let mut flags = TransportFlags::HAS_TEMPO
            | TransportFlags::HAS_BEATS_TIMELINE
            | TransportFlags::HAS_SECONDS_TIMELINE
            | TransportFlags::HAS_TIME_SIGNATURE;
        flags.set(TransportFlags::IS_PLAYING, time.playing);
        let (start, bar) = time.downbeat();
        let event = TransportEvent {
            header: EventHeader::new_core(0, EventFlags::empty()),
            flags,
            song_pos_beats: time.beat().into(),
            song_pos_seconds: (time.frame as f64 / time.rate as f64).into(),
            tempo: time.bpm,
            tempo_inc: 0.,
            loop_start_beats: 0.0.into(),
            loop_end_beats: 0.0.into(),
            loop_start_seconds: 0.0.into(),
            loop_end_seconds: 0.0.into(),
            bar_start: start.into(),
            bar_number: bar as i32,
            time_signature_numerator: time.meter.beats as u16,
            time_signature_denominator: time.meter.unit as u16,
        };
        let result = self.handle.ensure_processing_started().and_then(|h| {
            h.process(
                &a,
                &mut b,
                &InputEvents::from_buffer(&self.events),
                &mut OutputEvents::void(),
                Some(time.absolute),
                Some(&event),
            )
        });
        if result.is_err() {
            self.failed = true;
            return false;
        }
        for (i, s) in data.iter_mut().enumerate() {
            *s = [output[0][i], output[self.layout.output - 1][i]];
        }
        true
    }
}

fn validate_params(actual: &[Parameter], ext: &External) -> Result<()> {
    ensure!(
        actual.len() == ext.params.len()
            && actual.iter().zip(&ext.params).all(|(a, b)| a.id == b.id
                && a.min == b.min
                && a.max == b.max
                && a.stepped == b.stepped
                && (a.automatable || b.automation.is_empty())),
        "plugin parameters have changed, reinsert the effect"
    );
    Ok(())
}

struct Active {
    token: u64,
    latency: usize,
    path: String,
    id: String,
    rate: u32,
    instance: Instance,
    state: Option<std::sync::Arc<str>>,
    editor: bool,
}
#[derive(Default)]
pub struct Rack {
    pub library: Library,
    active: BTreeMap<Id, Active>,
    vst_active: BTreeMap<Id, vst::Active>,
    retired: Vec<Instance>,
    next: u64,
    pub issues: BTreeMap<Id, String>,
}
impl Rack {
    pub fn from_library(library: Library) -> Self {
        Self {
            library,
            active: Default::default(),
            vst_active: Default::default(),
            retired: Vec::new(),
            next: 0,
            issues: Default::default(),
        }
    }
    pub fn clear(&mut self) {
        self.vst_active.clear();
        self.retired
            .extend(std::mem::take(&mut self.active).into_values().map(|mut a| {
                a.close();
                a.instance
            }));
        self.issues.clear();
        self.maintain();
    }
    /// Service native callbacks and free instances only after their audio handles are gone.
    pub fn maintain(&mut self) -> bool {
        self.retired.retain_mut(|i| i.try_deactivate().is_err());
        let mut restart = false;
        for a in self.active.values_mut() {
            if a.instance
                .access_shared_handler(|r| r.callback.swap(false, AcqRel))
            {
                a.instance.call_on_main_thread_callback();
            }
            restart |= !a.editor
                && a.instance.access_shared_handler(|r| {
                    r.restart.load(Acquire) || r.latency_changed.load(Acquire)
                });
        }
        restart
    }
    fn install(&mut self, graph: &mut Graph, effect: &Effect, ext: &External) -> Result<()> {
        let rate = graph.rate();
        if let Some(active) = self.active.get(&effect.id)
            && active.path == ext.path
            && active.id == ext.identifier
            && active.rate == rate
            && active.state == ext.state
            && !active.instance.access_shared_handler(|r| {
                r.restart.load(Acquire) || r.latency_changed.load(Acquire)
            })
        {
            return graph.attach_timed(effect.id, active.token, None, active.latency);
        }
        if let Some(mut old) = self.active.remove(&effect.id) {
            old.close();
            self.retired.push(old.instance);
        }
        let (mut instance, layout) = self.library.restored(ext)?;
        // Establish the project's parameter values before opening a native
        // editor, even if the transport has never processed a single block.
        if !ext.params.is_empty() {
            let mut handle = instance
                .inactive_plugin_handle()
                .context("plugin unexpectedly active")?;
            if let Some(api) = handle.get_extension::<PluginParams>() {
                let values = Messages(
                    ext.params
                        .iter()
                        .map(|p| {
                            Message::Parameter(ParamValueEvent::new(
                                0,
                                ClapId::new(p.id),
                                Pckn::match_all(),
                                p.value,
                            ))
                        })
                        .collect(),
                );
                api.flush(
                    &mut handle,
                    &InputEvents::from_buffer(&values),
                    &mut OutputEvents::void(),
                );
            }
        }
        let handle = instance.activate(
            |_, _| (),
            PluginAudioConfiguration {
                sample_rate: rate as f64,
                min_frames_count: 1,
                max_frames_count: BLOCK as u32,
            },
        )?;
        let h = instance.plugin_handle();
        let latency = h
            .get_extension::<PluginLatency>()
            .map_or(0, |l| l.get(&h) as usize);
        instance.access_shared_handler(|r| r.latency_changed.store(false, Release));
        let processor = Processor {
            handle: handle.into(),
            inputs: AudioPorts::with_capacity(2, 1),
            outputs: AudioPorts::with_capacity(2, 1),
            events: Messages(Vec::with_capacity(
                ext.params.len() + if ext.instrument { MAX_PLUGIN_EVENTS } else { 0 },
            )),
            layout,
            last: vec![f64::NAN; ext.params.len()],
            failed: false,
        };
        self.next += 1;
        graph.attach_timed(effect.id, self.next, Some(Box::new(processor)), latency)?;
        self.active.insert(
            effect.id,
            Active {
                token: self.next,
                latency,
                path: ext.path.clone(),
                id: ext.identifier.clone(),
                rate,
                state: ext.state.clone(),
                editor: false,
                instance,
            },
        );
        Ok(())
    }
    pub fn compile(&mut self, p: &Project, rate: u32) -> Result<Graph> {
        let mut graph = Graph::new(p, rate)?;
        let mut needed = BTreeSet::new();
        let mut vst_needed = BTreeSet::new();
        self.issues.clear();
        for effect in p
            .master_fx
            .iter()
            .chain(p.tracks.iter().flat_map(|t| &t.effects))
        {
            if let Some(ext) = &effect.external
                && effect.enabled
            {
                let result = if effect.kind == FxKind::Vst3 {
                    vst_needed.insert(effect.id);
                    self.install_vst(&mut graph, effect, ext)
                } else {
                    needed.insert(effect.id);
                    self.install(&mut graph, effect, ext)
                };
                if let Err(e) = result {
                    self.issues.insert(effect.id, e.to_string());
                }
            }
        }
        self.vst_active.retain(|id, _| vst_needed.contains(id));
        for id in self
            .active
            .keys()
            .filter(|id| !needed.contains(id))
            .copied()
            .collect::<Vec<_>>()
        {
            if let Some(mut old) = self.active.remove(&id) {
                old.close();
                self.retired.push(old.instance);
            }
        }
        Ok(graph)
    }
}

#[cfg(test)]
#[path = "../examples/gain.rs"]
mod gain;
#[cfg(test)]
#[path = "../examples/voice.rs"]
mod voice;
#[cfg(test)]
mod tests {
    use super::*;
    use nowdaw_engine::{FxKind, Sample, Voice};
    pub(super) fn check_relink(library: &Library, descriptor: &Descriptor, project: &Project) {
        use nowdaw_engine::{Point, Session};
        let mut moved = project.clone();
        let fx = &mut moved.master_fx[0];
        let id = fx.id;
        let insert = fx.external.as_mut().unwrap();
        let old = format!("old-machine/{}", insert.path);
        insert.path.clone_from(&old);
        insert.params[0].value = 0.5;
        insert.params[0].automation = vec![Point {
            beat: 0.,
            value: 0.25,
        }]
        .into();
        let mut copy = fx.clone();
        copy.enabled = false;
        copy.id = moved.id();
        moved.tracks[0].effects.push(copy);
        let mut session = Session::new(moved.clone()).unwrap();
        let fix = |session: &mut Session, all| {
            library.relink(
                session,
                (0, id),
                std::slice::from_ref(descriptor),
                all,
                48000,
            )
        };
        let mut wrong = descriptor.clone();
        wrong.id.push_str("-other");
        assert!(
            library
                .relink(&mut session, (0, id), &[wrong], true, 48000)
                .is_err()
        );
        assert!(
            Library::default()
                .relink(
                    &mut session,
                    (0, id),
                    std::slice::from_ref(descriptor),
                    true,
                    48000
                )
                .is_err()
        );
        assert!(!session.dirty());
        assert_eq!(fix(&mut session, false).unwrap(), 1);
        assert_eq!(
            session.project().tracks[0].effects[0]
                .external
                .as_ref()
                .unwrap()
                .path,
            old
        );
        assert!(session.undo());
        assert_eq!(fix(&mut session, true).unwrap(), 2);
        for fx in [
            &session.project().master_fx[0],
            &session.project().tracks[0].effects[0],
        ] {
            let ext = fx.external.as_ref().unwrap();
            assert_eq!(ext.path, descriptor.path);
            assert_eq!(ext.params[0].value, 0.5);
            assert_eq!(ext.params[0].automation[0].value, 0.25);
            assert_eq!(
                ext.state,
                project.master_fx[0].external.as_ref().unwrap().state
            );
        }
        let revision = session.revision();
        assert_eq!(fix(&mut session, true).unwrap(), 2);
        assert_eq!(revision, session.revision());
        let mut rack = Rack::from_library(library.clone());
        let _graph = rack.compile(session.project(), 48000).unwrap();
        assert!(rack.issues.is_empty());
        assert!(session.undo());
        assert_eq!(
            session.project().master_fx[0]
                .external
                .as_ref()
                .unwrap()
                .path,
            old
        );
        assert!(!session.dirty());
        moved.tracks[0].effects[0].external.as_mut().unwrap().params[0].id ^= 1;
        let mut incompatible = Session::new(moved).unwrap();
        assert!(fix(&mut incompatible, true).is_err());
        assert!(!incompatible.dirty());
        assert_eq!(
            incompatible.project().master_fx[0]
                .external
                .as_ref()
                .unwrap()
                .path,
            old
        );
    }
    fn exercise_voice(library: Library, d: Descriptor) {
        use nowdaw_engine::{
            Clip, Note,
            dsp::{Bounce, LiveNote, SILENCE},
        };
        let ext = library.inspect(&d).unwrap();
        assert!(ext.instrument);
        let mut p = Project::default();
        p.master_fx.clear();
        let id = p.add_track("Synth", Voice::Keys);
        let mut plugin = Effect::new(p.id(), FxKind::Clap);
        plugin.external = Some(Box::new(ext));
        let mut c = Clip::midi(
            p.id(),
            "Overlap".into(),
            0.,
            1.,
            [0.01, 0.09]
                .map(|beat| Note {
                    beat,
                    length: 0.1,
                    key: 60,
                    velocity: 120,
                })
                .to_vec(),
        );
        c.set_controllers(vec![
            nowdaw_engine::ControlChange {
                beat: 0.03,
                controller: Controller::Expression,
                value: 0,
            },
            nowdaw_engine::ControlChange {
                beat: 0.055,
                controller: Controller::Expression,
                value: 127,
            },
            nowdaw_engine::ControlChange {
                beat: 0.12,
                controller: Controller::PitchBend,
                value: 4096,
            },
        ])
        .unwrap();
        p.tracks[0].clips.push(c);
        p.tracks[0].effects.push(plugin);
        let mut rack = Rack::from_library(library);
        let mut graph = rack.compile(&p, 8000).unwrap();
        assert!(rack.issues.is_empty());
        assert_eq!(graph.latency(), 11);
        let mut samples = [SILENCE; 1000];
        graph.render(0, &mut samples[..452]);
        let mut next = rack.compile(&p, 8000).unwrap();
        next.inherit(&mut graph);
        next.render(452, &mut samples[452..]);
        assert!(samples[..51].iter().all(|s| *s == SILENCE));
        assert_ne!(samples[51], SILENCE);
        assert_ne!(samples[130], SILENCE);
        assert!(samples[131..231].iter().all(|s| *s == SILENCE));
        assert_ne!(samples[231], SILENCE);
        assert!(samples[500..740].iter().any(|s| s[0].abs() > 0.05));
        assert!(samples[787..].iter().all(|s| *s == SILENCE));
        assert!(samples.iter().all(|s| s[0] == s[1]));
        assert!(!next.plugin_fault);
        let mut check = [SILENCE; 1000];
        next.reset();
        next.render(0, &mut check);
        assert_eq!(check, samples);
        next.reset();
        next.render(70, &mut check);
        assert_ne!(check[11], SILENCE, "a held note should be chased on seek");
        next.reset();
        let live = LiveNote {
            track: id,
            input_channel: 0,
            key: 64,
            velocity: 100,
            start: 5,
            end: Some(80),
            expression: Default::default(),
        };
        next.block(next.time(0, 0, false), &mut check[..160], &[live], None);
        assert!(check[..16].iter().all(|s| *s == SILENCE));
        assert!(check[18..76].iter().any(|s| s[0].abs() > 0.03));
        assert!(check[107..160].iter().all(|s| *s == SILENCE));
        let wav = Bounce {
            rate: 8000,
            format: nowdaw_engine::WavFormat::Float32,
            tail: 0.,
            range: None,
        }
        .write(&mut next, vec![], |_| true)
        .unwrap();
        let mix = nowdaw_engine::decode_audio("test.wav", wav).unwrap();
        assert_eq!(&mix.frames[..989], &samples[11..]);
    }
    #[test]
    fn mono_instrument_tracks_held_notes_and_reports_latency() {
        let mut library = Library::default();
        let d = Descriptor {
            path: "voice.clap".to_string(),
            id: "studio.nowdaw.voice".to_string(),
            name: "NowDAW Sine".into(),
        };
        library.entries.insert(
            d.path.clone(),
            PluginEntry::load_from_clack::<voice::Entry>(c"voice.clap").unwrap(),
        );
        library.descriptors.push(d.clone());
        exercise_voice(library, d);
    }
    fn exercise(library: Library, d: Descriptor) {
        let ext = library.inspect(&d).unwrap();
        assert_eq!(ext.params[0].name, "Gain");
        assert_eq!(ext.params[0].default_value, Some(1.));
        assert!(ext.state.is_some());
        let mut p = Project::default();
        p.master_fx.clear();
        let track = p.add_track("Test", Voice::Audio);
        let id = p.add_sample(Sample::new("DC".into(), 48000, vec![[0.25, -0.5]; 1024]).unwrap());
        p.add_audio(track, 0., id).unwrap();
        p.track_mut(track).unwrap().volume_db = 0.;
        let mut insert = Effect::new(p.id(), FxKind::Clap);
        insert.external = Some(Box::new(ext));
        p.master_fx.push(insert);
        check_relink(&library, &d, &p);
        let mut empty = Rack::default();
        let mut dry = empty.compile(&p, 48000).unwrap();
        let mut out = [[0.; 2]; 127];
        dry.render(0, &mut out);
        assert!(dry.plugin_fault);
        assert_eq!(out[0], [0.25, -0.5]);
        let mut rack = Rack::from_library(library);
        let mut graph = rack.compile(&p, 48000).unwrap();
        graph.render(0, &mut out);
        assert!(!graph.plugin_fault);
        assert_eq!(out[0], [0.25, -0.5]);
        p.master_fx[0].external.as_mut().unwrap().params[0].value = 0.5;
        let mut next = rack.compile(&p, 48000).unwrap();
        next.inherit(&mut graph);
        // A stopped transport must still deliver parameter edits before
        // an editor reads its state, without producing an audio block.
        let id = p.master_fx[0].id;
        let model = p.master_fx[0].external.as_deref().unwrap();
        rack.active[&id].instance.access_shared_handler(|r| {
            r.request_process();
            clack_extensions::params::HostParamsImplShared::request_flush(r);
        });
        assert!(next.service_plugins());
        assert!(!next.service_plugins());
        assert_eq!(rack.snapshot(id, model).unwrap().params[0].value, 0.5);
        next.render(127, &mut out);
        assert!(out.iter().all(|s| *s == [0.125, -0.25]));
        let snapshot = rack.snapshot(id, model).unwrap();
        assert_ne!(snapshot.state, model.state);
        assert_eq!(snapshot.params[0].value, 0.5);
        let (mut probe, _) = rack
            .library
            .instantiate(&snapshot.path, &snapshot.identifier)
            .unwrap();
        restore_state(&mut probe, snapshot.state.as_deref()).unwrap();
        assert_eq!(parameters(&mut probe).unwrap()[0].value, 0.5);
        assert!(restore_state(&mut probe, Some("%%%")).is_err());
        if d.path == "test.clap" {
            assert!(restore_state(&mut probe, Some("AA==")).is_err());
        }
        p.master_fx[0].external = Some(Box::new(snapshot));
        let mut bytes = Vec::new();
        nowdaw_engine::write_project(&p, &mut bytes).unwrap();
        let project = nowdaw_engine::read_project(bytes.as_slice()).unwrap();
        let mut restored = Rack::from_library(rack.library.clone());
        let mut playback = restored.compile(&project, 48000).unwrap();
        playback.render(0, &mut out);
        assert!(restored.issues.is_empty());
        assert!(out.iter().all(|s| *s == [0.125, -0.25]));
        nowdaw_engine::Edit::ResetEffect {
            track: 0,
            effect: id,
        }
        .apply(&mut p)
        .unwrap();
        assert_eq!(
            p.master_fx[0].external.as_ref().unwrap().params[0].value,
            1.
        );
        assert!(p.master_fx[0].external.as_ref().unwrap().state.is_none());
        let mut automated = project.clone();
        let param = &mut automated.master_fx[0].external.as_mut().unwrap().params[0];
        assert!(param.automatable);
        param.automation = vec![
            nowdaw_engine::Point {
                beat: 0.,
                value: 0.,
            },
            nowdaw_engine::Point {
                beat: 512. / 24000.,
                value: 1.,
            },
        ]
        .into();
        let mut raw = restored.compile(&automated, 48000).unwrap();
        raw.inherit(&mut playback);
        let mut result = [[0.; 2]; 1000];
        for (i, buf) in result.chunks_mut(71).enumerate() {
            raw.render((i * 71) as i64, buf);
        }
        assert!(!raw.plugin_fault);
        for (i, sample) in result.iter().enumerate() {
            let gain = ((i / 32 * 32) as f32 / 256.).min(2.);
            assert_eq!(*sample, [0.25 * gain, -0.5 * gain]);
        }
        let current = restored
            .snapshot(id, automated.master_fx[0].external.as_deref().unwrap())
            .unwrap();
        assert_eq!(current.params[0].automation.len(), 2);
        rack.clear();
        assert_eq!(rack.retired.len(), 1);
        drop(next);
        rack.maintain();
        assert!(rack.retired.is_empty());
    }
    #[test]
    fn editor_cancel_recreates_instance_and_apply_captures_changes() {
        let mut library = Library::default();
        let d = Descriptor {
            path: "floating.clap".to_string(),
            id: "studio.nowdaw.gain".to_string(),
            name: "NowDAW Gain".to_string(),
        };
        library.entries.insert(
            d.path.clone(),
            PluginEntry::load_from_clack::<gain::Entry>(c"floating.clap").unwrap(),
        );
        library.descriptors.push(d.clone());
        let mut ext = library.inspect(&d).unwrap();
        ext.params[0].value = 0.25;
        let mut p = Project::default();
        let id = p.id();
        let mut f = Effect::new(id, FxKind::Clap);
        f.external = Some(Box::new(ext.clone()));
        p.master_fx = vec![f];
        let mut rack = Rack::from_library(library);
        let graph = rack.compile(&p, 48000).unwrap();
        assert!(rack.has_editor(id));
        assert_eq!(rack.snapshot(id, &ext).unwrap().params[0].value, 0.25);
        rack.open_editor(id, &d.name).unwrap();
        assert!(!rack.editor_closed(id));
        assert_eq!(rack.snapshot(id, &ext).unwrap().params[0].value, 1.25);
        rack.close_editor(id, false);
        assert!(rack.maintain());
        let next = rack.compile(&p, 48000).unwrap();
        drop(graph);
        assert!(!rack.maintain());
        assert_eq!(rack.snapshot(id, &ext).unwrap().params[0].value, 0.25);
        rack.open_editor(id, &d.name).unwrap();
        let changed = rack.snapshot(id, &ext).unwrap();
        rack.close_editor(id, true);
        assert!(rack.editor_closed(id));
        p.master_fx[0].external = Some(Box::new(changed));
        let _updated = rack.compile(&p, 48000).unwrap();
        drop(next);
        assert_eq!(rack.snapshot(id, &ext).unwrap().params[0].value, 1.25);
    }
    #[test]
    fn clap_insert_parameters_bypass_and_lifecycle() {
        let mut library = Library::default();
        let d = Descriptor {
            path: "test.clap".to_string(),
            id: "studio.nowdaw.gain".to_string(),
            name: "NowDAW Gain".to_string(),
        };
        library.entries.insert(
            d.path.clone(),
            PluginEntry::load_from_clack::<gain::Entry>(c"test.clap").unwrap(),
        );
        library.descriptors.push(d.clone());
        exercise(library, d);
    }
    #[test]
    #[ignore = "requires a locally compiled example gain.clap in target/"]
    fn dynamic_clap() {
        let mut library = Library::default();
        let d = library.load_trusted(Path::new("target/gain.clap")).unwrap();
        exercise(library, d[0].clone());
    }
    #[test]
    #[ignore = "requires a locally compiled example voice.clap in target/"]
    fn dynamic_instrument() {
        let mut library = Library::default();
        let d = library
            .load_trusted(Path::new("target/voice.clap"))
            .unwrap();
        exercise_voice(library, d[0].clone());
    }
}
