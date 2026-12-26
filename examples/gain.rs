//! A tiny stereo CLAP insert for integration tests and plugin developers.
use clack_extensions::{audio_ports::*, params::*, state::*};
use clack_plugin::stream::{InputStream, OutputStream};
use clack_plugin::{events::event_types::ParamValueEvent, prelude::*};
use std::io::{Read as _, Write as _};
use std::{
    ffi::CStr,
    fmt::Write,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

pub struct Gain;
pub struct Value(AtomicU32);
impl PluginShared<'_> for Value {}
pub struct Control<'a>(&'a Value);
impl<'a> PluginMainThread<'a, Value> for Control<'a> {}
pub struct AudioGain<'a>(&'a Value);
impl Plugin for Gain {
    type Shared<'a> = Value;
    type MainThread<'a> = Control<'a>;
    type AudioProcessor<'a> = AudioGain<'a>;
    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&Value>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>();
        #[cfg(test)]
        builder.register::<clack_extensions::gui::PluginGui>();
    }
}
impl DefaultPluginFactory for Gain {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new("studio.nowdaw.gain", "NowDAW Gain")
    }
    fn new_shared(_: HostSharedHandle<'_>) -> Result<Value, PluginError> {
        Ok(Value(1f32.to_bits().into()))
    }
    fn new_main_thread<'a>(
        _: HostMainThreadHandle<'a>,
        value: &'a Value,
    ) -> Result<Control<'a>, PluginError> {
        Ok(Control(value))
    }
}
impl PluginAudioPortsImpl for Control<'_> {
    fn count(&self, _: bool) -> u32 {
        1
    }
    fn get(&self, index: u32, input: bool, w: &mut AudioPortInfoWriter) {
        if index == 0 {
            w.set(&AudioPortInfo {
                id: ClapId::new(0),
                name: if input { b"In" } else { b"Out" },
                channel_count: 2,
                flags: AudioPortFlags::IS_MAIN,
                port_type: Some(AudioPortType::STEREO),
                in_place_pair: None,
            });
        }
    }
}
impl Value {
    fn changes(&self, input: &InputEvents) {
        for e in input {
            if let Some(event) = e.as_event::<ParamValueEvent>()
                && event.param_id() == Some(ClapId::new(7))
            {
                self.0
                    .store((event.value().clamp(0., 2.) as f32).to_bits(), Relaxed);
            }
        }
    }
    fn value(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
}
impl PluginMainThreadParams for Control<'_> {
    fn count(&self) -> u32 {
        1
    }
    fn get_info(&self, index: u32, w: &mut ParamInfoWriter) {
        if index == 0 {
            w.set(&ParamInfo {
                id: ClapId::new(7),
                flags: ParamInfoFlags::IS_AUTOMATABLE,
                cookie: Default::default(),
                name: b"Gain",
                module: b"",
                min_value: 0.,
                max_value: 2.,
                default_value: 1.,
            });
        }
    }
    fn get_value(&self, id: ClapId) -> Option<f64> {
        (id.get() == 7).then(|| self.0.value() as f64)
    }
    fn value_to_text(&self, _: ClapId, v: f64, w: &mut ParamDisplayWriter) -> std::fmt::Result {
        write!(w, "{v:.3}")
    }
    fn text_to_value(&self, _: ClapId, s: &CStr) -> Option<f64> {
        s.to_str().ok()?.parse().ok()
    }
    fn flush(&self, input: &InputEvents, _: &mut OutputEvents) {
        self.0.changes(input);
    }
}
impl PluginAudioProcessorParams for AudioGain<'_> {
    fn flush(&mut self, input: &InputEvents, _: &mut OutputEvents) {
        self.0.changes(input);
    }
}
impl<'a> PluginAudioProcessor<'a, Value, Control<'a>> for AudioGain<'a> {
    fn activate(
        _: HostAudioProcessorHandle<'a>,
        _: &Control<'a>,
        value: &'a Value,
        _: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        Ok(Self(value))
    }
    fn process(
        &mut self,
        _: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        self.0.changes(events.input);
        let gain = self.0.value();
        for mut bus in &mut audio {
            if let Some(channels) = bus.channels()?.into_f32() {
                for pair in channels {
                    match pair {
                        ChannelPair::InputOutput(src, dst) => {
                            for (x, y) in src.iter().zip(dst) {
                                *y = *x * gain;
                            }
                        }
                        ChannelPair::InPlace(io) => {
                            for y in io {
                                *y *= gain;
                            }
                        }
                        ChannelPair::OutputOnly(out) => out.fill(0.),
                        ChannelPair::InputOnly(_) => (),
                    }
                }
            }
        }
        Ok(ProcessStatus::Continue)
    }
}
pub type Entry = SinglePluginEntry<Gain>;
#[cfg(not(test))]
clack_export_entry!(Entry);

impl PluginStateImpl for Control<'_> {
    fn save(&self, out: &mut OutputStream) -> Result<(), PluginError> {
        out.write_all(&self.0.value().to_le_bytes())?;
        Ok(())
    }
    fn load(&self, input: &mut InputStream) -> Result<(), PluginError> {
        let mut bytes = [0u8; 4];
        input.read_exact(&mut bytes)?;
        let value = f32::from_le_bytes(bytes);
        if !(0.0..=2.).contains(&value) {
            return Err(PluginError::Message("invalid gain"));
        }
        self.0.0.store(value.to_bits(), Relaxed);
        Ok(())
    }
}

// Simulate a floating editor changing one parameter in the in-process host
// test. The actual gain plugin uses the host's generic parameter controls.
#[cfg(test)]
mod editor {
    use super::*;
    use clack_extensions::gui::*;
    impl PluginGuiImpl for Control<'_> {
        fn is_api_supported(&self, c: GuiConfiguration) -> bool {
            c.is_floating
        }
        fn get_preferred_api(&self) -> Option<GuiConfiguration<'_>> {
            None
        }
        fn create(&self, _: GuiConfiguration) -> Result<(), PluginError> {
            Ok(())
        }
        fn destroy(&self) {}
        fn set_scale(&self, _: f64) -> Result<(), PluginError> {
            Ok(())
        }
        fn get_size(&self) -> Option<GuiSize> {
            None
        }
        fn set_size(&self, _: GuiSize) -> Result<(), PluginError> {
            Ok(())
        }
        fn set_parent(&self, _: Window) -> Result<(), PluginError> {
            Ok(())
        }
        fn set_transient(&self, _: Window) -> Result<(), PluginError> {
            Ok(())
        }
        fn show(&self) -> Result<(), PluginError> {
            self.0.0.store(1.25f32.to_bits(), Relaxed);
            Ok(())
        }
        fn hide(&self) -> Result<(), PluginError> {
            Ok(())
        }
    }
}
