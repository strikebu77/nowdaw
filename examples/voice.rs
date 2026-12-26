//! A small CLAP instrument for tests and plugin authors. The short delay
//! makes host latency compensation observable at both ends of a note.
use clack_extensions::{audio_ports::*, latency::*, note_ports::*};
use clack_plugin::{
    events::event_types::{NoteExpressionEvent, NoteExpressionType, NoteOffEvent, NoteOnEvent},
    prelude::*,
};

const LATENCY: usize = 11;
pub struct Voice;
pub struct Control;
impl PluginMainThread<'_, ()> for Control {}
impl Plugin for Voice {
    type Shared<'a> = ();
    type MainThread<'a> = Control;
    type AudioProcessor<'a> = Synth;
    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&()>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginNotePorts>()
            .register::<PluginLatency>();
    }
}
impl DefaultPluginFactory for Voice {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new("studio.nowdaw.voice", "NowDAW Sine")
    }
    fn new_shared(_: HostSharedHandle<'_>) -> Result<(), PluginError> {
        Ok(())
    }
    fn new_main_thread<'a>(_: HostMainThreadHandle<'a>, _: &'a ()) -> Result<Control, PluginError> {
        Ok(Control)
    }
}
impl PluginLatencyImpl for Control {
    fn get(&self) -> u32 {
        LATENCY as u32
    }
}
impl PluginAudioPortsImpl for Control {
    fn count(&self, input: bool) -> u32 {
        u32::from(!input)
    }
    fn get(&self, index: u32, input: bool, w: &mut AudioPortInfoWriter) {
        if index == 0 && !input {
            w.set(&AudioPortInfo {
                id: ClapId::new(0),
                name: b"Mono",
                channel_count: 1,
                flags: AudioPortFlags::IS_MAIN,
                port_type: Some(AudioPortType::MONO),
                in_place_pair: None,
            });
        }
    }
}
impl PluginNotePortsImpl for Control {
    fn count(&self, input: bool) -> u32 {
        u32::from(input)
    }
    fn get(&self, index: u32, input: bool, w: &mut NotePortInfoWriter) {
        if index == 0 && input {
            w.set(&NotePortInfo {
                id: ClapId::new(0),
                name: b"Notes",
                supported_dialects: NoteDialects::CLAP,
                preferred_dialect: Some(NoteDialect::Clap),
            });
        }
    }
}
#[derive(Clone, Copy)]
struct Osc {
    addr: Pckn,
    phase: f32,
    step: f32,
    amplitude: f32,
    expression: f32,
    tuning: f32,
    ramp: f32,
    release: bool,
}
pub struct Synth {
    notes: [Option<Osc>; 32],
    rate: f32,
    history: [f32; LATENCY],
    pos: usize,
}
impl Synth {
    fn message(&mut self, e: &UnknownEvent) {
        if let Some(on) = e.as_event::<NoteOnEvent>()
            && let Some(key) = on.key().into_specific()
        {
            let slot = self.notes.iter().position(Option::is_none).unwrap_or(0);
            let hz = 440. * 2f32.powf((key as f32 - 69.) / 12.);
            self.notes[slot] = Some(Osc {
                addr: on.pckn(),
                phase: 0.,
                step: hz / self.rate,
                amplitude: 0.18 * on.velocity() as f32,
                expression: 1.,
                tuning: 1.,
                ramp: 0.,
                release: false,
            });
        }
        if let Some(off) = e.as_event::<NoteOffEvent>() {
            for note in self.notes.iter_mut().flatten() {
                if note.addr.matches(&off.pckn()) {
                    note.release = true;
                }
            }
        }
        if let Some(event) = e.as_event::<NoteExpressionEvent>() {
            for note in self
                .notes
                .iter_mut()
                .flatten()
                .filter(|n| n.addr.matches(&event.pckn()))
            {
                // clack-common 0.2.0 omits Expression from from_raw().
                // Compare the public CLAP type ID for that event directly.
                if event.as_raw().expression_id == NoteExpressionType::Expression.into_raw() {
                    note.expression = event.value() as f32;
                } else if event.expression_type() == Some(NoteExpressionType::Tuning) {
                    note.tuning = 2f32.powf(event.value() as f32 / 12.);
                }
            }
        }
    }
    fn sample(&mut self) -> f32 {
        let mut sum = 0.;
        for slot in &mut self.notes {
            let Some(note) = slot else { continue };
            note.ramp = (note.ramp + if note.release { -1. / 16. } else { 1. / 16. }).clamp(0., 1.);
            if note.ramp <= 0. {
                *slot = None;
                continue;
            }
            note.phase = (note.phase + note.step * note.tuning).fract();
            sum += note.amplitude
                * note.expression
                * note.ramp
                * (note.phase * std::f32::consts::TAU).sin();
        }
        let out = std::mem::replace(&mut self.history[self.pos], sum);
        self.pos = (self.pos + 1) % LATENCY;
        out
    }
}
impl<'a> PluginAudioProcessor<'a, (), Control> for Synth {
    fn activate(
        _: HostAudioProcessorHandle<'a>,
        _: &Control,
        _: &'a (),
        cfg: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        Ok(Self {
            notes: [None; 32],
            rate: cfg.sample_rate as f32,
            history: [0.; LATENCY],
            pos: 0,
        })
    }
    fn reset(&mut self) {
        self.notes.fill(None);
        self.history.fill(0.);
        self.pos = 0;
    }
    fn process(
        &mut self,
        _: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        let mut next = 0;
        for mut bus in &mut audio {
            if let Some(channels) = bus.channels()?.into_f32() {
                for pair in channels {
                    if let ChannelPair::OutputOnly(out) = pair {
                        for (i, s) in out.iter_mut().enumerate() {
                            while let Some(e) = events
                                .input
                                .get(next)
                                .filter(|e| e.header().time() <= i as u32)
                            {
                                self.message(e);
                                next += 1;
                            }
                            *s = self.sample();
                        }
                    }
                }
            }
        }
        Ok(ProcessStatus::Continue)
    }
}
pub type Entry = SinglePluginEntry<Voice>;
#[cfg(not(test))]
clack_export_entry!(Entry);
