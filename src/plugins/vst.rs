//! Only a user-approved module and one of its enumerated audio classes can
//! be opened. Processor ownership follows the same graph handoff as CLAP.
use super::{
    BLOCK, Chunked, Descriptor, Effect, External, Frame, Graph, Library, MAX_PLUGIN_EVENTS,
    Parameter, Plugin, PluginNote, Rack, Time, extensions::STATE_LIMIT, validate_params,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{path::Path, sync::Arc};
use vst3_host::{
    AudioBuffers, AudioBusConfig, MidiChannel, MidiEvent, Plugin as Instance, RealtimePluginRunner,
    RtControl, TransportPosition, Vst3Host, list_plugin_classes,
};

pub(super) fn is_module(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("vst3"))
}

pub(super) fn descriptors(path: &Path, key: String) -> Result<Vec<Descriptor>> {
    let list: Vec<_> = list_plugin_classes(path)?
        .classes
        .into_iter()
        .filter(|class| class.category == "Audio Module Class")
        .take(4096)
        .map(|class| Descriptor {
            path: key.clone(),
            id: class.class_id,
            name: class.name,
        })
        .collect();
    ensure!(!list.is_empty(), "no audio classes in this VST3 module");
    Ok(list)
}

fn instantiate(library: &Library, path: &str, id: &str, rate: u32) -> Result<Instance> {
    ensure!(
        is_module(Path::new(path))
            && library
                .descriptors()
                .iter()
                .any(|d| d.path == path && d.id == id),
        "Plugin not loaded. Choose Relink to select its .vst3 module."
    );
    let mut host = Vst3Host::builder()
        .sample_rate(rate as f64)
        .block_size(BLOCK)
        .build()?;
    Ok(host.load_plugin_class(path, id)?)
}

fn channels(buses: &[AudioBusConfig]) -> Result<usize> {
    ensure!(
        buses.iter().skip(1).all(|bus| !bus.active),
        "multiple active VST3 buses are unsupported"
    );
    Ok(buses
        .first()
        .filter(|bus| bus.active)
        .map_or(0, |bus| bus.channel_count))
}

fn layout(plugin: &Instance) -> Result<(usize, usize)> {
    let buses = plugin.audio_bus_layout()?;
    let input = channels(&buses.inputs)?;
    let output = channels(&buses.outputs)?;
    ensure!(
        (matches!(input, 1 | 2) || (input == 0 && plugin.info().has_midi_input))
            && matches!(output, 1 | 2),
        "expected a mono/stereo VST3 effect or note-driven instrument"
    );
    Ok((input, output))
}

fn parameters(plugin: &Instance) -> Result<Vec<Parameter>> {
    let params = plugin.get_parameters()?;
    ensure!(params.len() <= 65536, "too many plugin parameters");
    Ok(params
        .into_iter()
        .filter(|p| !p.is_read_only && p.value.is_finite() && p.id != u32::MAX)
        .map(|p| {
            let stepped = p.step_count > 0;
            let max = p.step_count.max(1) as f64;
            let scale = |v: f64| {
                let v = v.clamp(0., 1.) * max;
                if stepped { v.round() } else { v }
            };
            Parameter {
                id: p.id,
                name: p.name,
                min: 0.,
                max,
                stepped,
                value: scale(p.value),
                default_value: p.default.is_finite().then(|| scale(p.default)),
                automatable: p.can_automate,
                automation: Default::default(),
            }
        })
        .collect())
}

pub(super) fn inspect(library: &Library, d: &Descriptor) -> Result<External> {
    let plugin = instantiate(library, &d.path, &d.id, 48000)?;
    let instrument = layout(&plugin)?.0 == 0;
    let state = plugin
        .save_state()
        .ok()
        .filter(|bytes| !bytes.is_empty() && bytes.len() <= STATE_LIMIT)
        .map(|bytes| STANDARD.encode(bytes).into());
    Ok(External {
        path: d.path.clone(),
        identifier: d.id.clone(),
        name: d.name.clone(),
        instrument,
        state,
        params: parameters(&plugin)?,
    })
}

pub(super) struct Active {
    token: u64,
    latency: usize,
    rate: u32,
    path: String,
    id: String,
    state: Option<Arc<str>>,
}
pub(super) fn restored(
    library: &Library,
    ext: &External,
    rate: u32,
) -> Result<(Instance, usize, usize)> {
    let mut plugin = instantiate(library, &ext.path, &ext.identifier, rate)?;
    if let Some(encoded) = &ext.state {
        ensure!(
            encoded.len() <= STATE_LIMIT.div_ceil(3) * 4,
            "oversized VST3 state"
        );
        let bytes = STANDARD
            .decode(encoded.as_bytes())
            .context("invalid VST3 state")?;
        ensure!(bytes.len() <= STATE_LIMIT, "oversized VST3 state");
        plugin.load_state(&bytes)?;
    }
    let (input, output) = layout(&plugin)?;
    ensure!(
        ext.instrument == (input == 0),
        "VST3 layout has changed, reinsert the plugin"
    );
    validate_params(&parameters(&plugin)?, ext)?;
    Ok((plugin, input, output))
}

impl Rack {
    pub(super) fn install_vst(
        &mut self,
        graph: &mut Graph,
        effect: &Effect,
        ext: &External,
    ) -> Result<()> {
        let rate = graph.rate();
        if let Some(active) = self.vst_active.get(&effect.id)
            && active.rate == rate
            && active.path == ext.path
            && active.id == ext.identifier
            && active.state == ext.state
        {
            return graph.attach_timed(effect.id, active.token, None, active.latency);
        }
        self.vst_active.remove(&effect.id);
        let (plugin, input, output) = restored(&self.library, ext, rate)?;
        // Space for parameters, transport, note changes and a complete note
        // release after a seek, even if a block starts with a dense chord.
        let (mut runner, control) =
            RealtimePluginRunner::new(plugin, ext.params.len() + 2 * MAX_PLUGIN_EVENTS + 4);
        runner.start()?;
        let latency = runner.plugin().latency_samples() as usize;
        let processor = Processor {
            runner: Some(runner),
            control,
            buffers: AudioBuffers::new(input, output, BLOCK, rate as f64),
            last: vec![f64::NAN; ext.params.len()],
            held: [0; 128],
            release: false,
            failed: false,
        };
        self.next += 1;
        graph.attach_timed(effect.id, self.next, Some(Box::new(processor)), latency)?;
        self.vst_active.insert(
            effect.id,
            Active {
                token: self.next,
                latency,
                rate,
                path: ext.path.clone(),
                id: ext.identifier.clone(),
                state: ext.state.clone(),
            },
        );
        Ok(())
    }
}

struct Processor {
    runner: Option<RealtimePluginRunner>,
    control: RtControl,
    buffers: AudioBuffers,
    last: Vec<f64>,
    held: [u8; 128],
    release: bool,
    failed: bool,
}
impl Drop for Processor {
    fn drop(&mut self) {
        // Retired graphs come back to their owning thread for teardown.
        if let Some(mut runner) = self.runner.take() {
            let _ = runner.stop();
            drop(runner);
            self.control.service_teardown();
        }
    }
}
impl Plugin for Processor {
    fn reset(&mut self) {
        self.release = true;
        self.last.fill(f64::NAN);
        self.failed = false;
    }
    fn process(
        &mut self,
        data: &mut [Frame],
        params: &[Parameter],
        time: Time,
        notes: &[PluginNote],
    ) -> bool {
        if self.failed
            || params.len() != self.last.len()
            || notes.len() > MAX_PLUGIN_EVENTS
            || data.len() > BLOCK
        {
            return false;
        }
        self.failed = !self.run_timed(data, params, time, notes);
        !self.failed
    }
}
fn note(key: u8, velocity: u8) -> MidiEvent {
    let channel = MidiChannel::Ch1;
    if velocity == 0 {
        MidiEvent::NoteOff {
            channel,
            note: key,
            velocity,
        }
    } else {
        MidiEvent::NoteOn {
            channel,
            note: key,
            velocity,
        }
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
        let c = &mut self.control;
        if !c.set_transport_position(TransportPosition {
            samples: time.frame,
            quarter_notes: time.beat(),
        }) || !c.set_playing(time.playing)
            || !c.set_tempo(time.bpm)
            // The runner accepts denominators up to 16. Leave the optional
            // meter unchanged in /32 projects and keep processing audio.
            || (time.meter.unit <=16 && !c.set_time_signature(time.meter.beats as i32, time.meter.unit as i32))
        {
            return false;
        }
        for (p, last) in params.iter().zip(&mut self.last) {
            let value = p.at(beat);
            if value != *last {
                if !c.set_parameter(p.id, (value - p.min) / (p.max - p.min)) {
                    return false;
                }
                *last = value;
            }
        }
        if self.release {
            for (key, n) in self.held.iter_mut().enumerate() {
                while *n > 0 {
                    if !c.send_midi(note(key as u8, 0)) {
                        return false;
                    }
                    *n -= 1;
                }
            }
            self.release = false;
        }
        for event in notes {
            if let Some((control, value)) = event.controller {
                let channel = MidiChannel::Ch1;
                let data = match control {
                    nowdaw_engine::Controller::PitchBend => MidiEvent::PitchBend {
                        channel,
                        value: (value + 8192) as u16,
                    },
                    c => MidiEvent::ControlChange {
                        channel,
                        controller: c.bytes(value)[1],
                        value: value as u8,
                    },
                };
                if !c.send_midi_at(data, (event.offset - base) as i32) {
                    return false;
                }
                continue;
            }
            if !c.send_midi_at(
                note(event.key, event.velocity),
                (event.offset - base) as i32,
            ) {
                return false;
            }
            let count = &mut self.held[event.key as usize];
            *count = if event.velocity == 0 {
                count.saturating_sub(1)
            } else {
                count.saturating_add(1)
            };
        }
        let b = &mut self.buffers;
        b.block_size = data.len();
        let mono = b.inputs.len() == 1;
        for (i, input) in b.inputs.iter_mut().enumerate() {
            input.resize(data.len(), 0.);
            for (dst, s) in input.iter_mut().zip(data.iter()) {
                *dst = if mono { (s[0] + s[1]) * 0.5 } else { s[i] };
            }
        }
        for out in &mut b.outputs {
            out.resize(data.len(), 0.);
            out.fill(0.);
        }
        if self.runner.as_mut().unwrap().process(b).is_err() {
            return false;
        }
        for (i, s) in data.iter_mut().enumerate() {
            *s = [b.outputs[0][i], b.outputs[b.outputs.len() - 1][i]];
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nowdaw_engine::{Edit, FxKind, Point, Project, Sample, Voice, read_project, write_project};

    #[test]
    fn manifest_and_agent_cannot_authorize_vst3() {
        let d = Descriptor {
            path: "absent.vst3".into(),
            id: "class".into(),
            name: "untrusted".into(),
        };
        let library = Library::default();
        assert!(
            library
                .inspect(&d)
                .unwrap_err()
                .to_string()
                .contains("not loaded")
        );
        assert!(
            Edit::AddEffect {
                track: 0,
                kind: FxKind::Vst3,
                params: None
            }
            .apply(&mut Project::default())
            .is_err()
        );
    }

    #[test]
    #[ignore = "build the VST3 bindings' gain example with scripts/check-plugins.sh"]
    fn dynamic_vst3() {
        let path = Path::new("target/NowDAWGain.vst3");
        let mut library = Library::default();
        let list = library.load_trusted(path).unwrap();
        assert_eq!(list.len(), 1);
        let d = &list[0];
        assert_eq!(d.kind(), FxKind::Vst3);
        library.load_trusted(path).unwrap();
        assert_eq!(library.descriptors().len(), 1);
        let mut wrong = d.clone();
        wrong.id.push('0');
        assert!(
            library
                .inspect(&wrong)
                .unwrap_err()
                .to_string()
                .contains("not loaded")
        );
        let mut ext = library.inspect(d).unwrap();
        assert!(!ext.instrument);
        assert_eq!(ext.params.len(), 1);
        assert_eq!(ext.params[0].name, "Gain");
        assert!(ext.params[0].automatable);
        ext.params[0].value = 0.5;
        let mut p = Project::default();
        p.master_fx.clear();
        let track = p.add_track("Test", Voice::Audio);
        let id = p.add_sample(Sample::new("DC".into(), 48000, vec![[0.25, -0.5]; 1024]).unwrap());
        p.add_audio(track, 0., id).unwrap();
        p.track_mut(track).unwrap().volume_db = 0.;
        let mut insert = Effect::new(p.id(), FxKind::Vst3);
        insert.external = Some(Box::new(ext));
        p.master_fx.push(insert);
        crate::plugins::tests::check_relink(&library, d, &p);
        let mut bytes = Vec::new();
        write_project(&p, &mut bytes).unwrap();
        let mut p = read_project(bytes.as_slice()).unwrap();
        let mut rack = Rack::default();
        let mut dry = rack.compile(&p, 48000).unwrap();
        let mut out = [[0.; 2]; 127];
        dry.render(0, &mut out);
        assert!(dry.plugin_fault && rack.issues.len() == 1);
        assert_eq!(out[0], [0.25, -0.5]);
        rack.library = library;
        let mut wet = rack.compile(&p, 48000).unwrap();
        assert!(rack.issues.is_empty(), "{:?}", rack.issues);
        wet.render(0, &mut out);
        assert!(!wet.plugin_fault);
        assert!(out.iter().all(|s| *s == [0.125, -0.25]), "{:?}", out[0]);
        let param = &mut p.master_fx[0].external.as_mut().unwrap().params[0];
        param.automation = vec![
            Point {
                beat: 0.,
                value: 0.,
            },
            Point {
                beat: 512. / 24000.,
                value: 1.,
            },
        ]
        .into();
        let mut automated = rack.compile(&p, 48000).unwrap();
        automated.inherit(&mut wet);
        let mut result = [[0.; 2]; 900];
        for (i, buf) in result.chunks_mut(71).enumerate() {
            automated.render((i * 71 + 17) as i64, buf);
        }
        assert!(!automated.plugin_fault);
        for (i, s) in result.iter().enumerate() {
            let gain = (((i + 17) / 32 * 32) as f32 / 512.).min(1.);
            assert_eq!(*s, [0.25 * gain, -0.5 * gain], "frame {}", i + 17);
        }
        p.master_fx[0].enabled = false;
        let mut bypass = rack.compile(&p, 48000).unwrap();
        bypass.inherit(&mut automated);
        bypass.render(0, &mut out);
        assert!(out.iter().all(|s| *s == [0.25, -0.5]));
        assert!(rack.vst_active.is_empty());
    }
}
