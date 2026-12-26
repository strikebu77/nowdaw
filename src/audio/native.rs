use super::*;
use anyhow::{Context, ensure};
use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedStreamConfig, SupportedStreamConfigRange,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use midir::{MidiInput, MidiInputConnection};
use std::sync::{Arc, atomic::Ordering::Relaxed};

fn device_name(device: &Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_owned())
}
fn device(name: &str, input: bool) -> Result<Device> {
    let host = cpal::default_host();
    let found = match (name.is_empty(), input) {
        (true, true) => host.default_input_device(),
        (true, false) => host.default_output_device(),
        (false, true) => host
            .input_devices()?
            .find(|d| device_name(d).as_deref() == Some(name)),
        (false, false) => host
            .output_devices()?
            .find(|d| device_name(d).as_deref() == Some(name)),
    };
    found.context(if input {
        "input device unavailable"
    } else {
        "output device unavailable"
    })
}

fn output_stream<T: SizedSample + FromSample<f32>>(
    dev: &Device,
    config: &StreamConfig,
    mut rt: Realtime,
    shared: Arc<realtime::Shared>,
) -> Result<Stream> {
    let channels = config.channels as usize;
    let rate = config.sample_rate as f32;
    let error = shared.clone();
    let stream = dev.build_output_stream(
        config,
        move |dst: &mut [T], _| {
            let start = Instant::now();
            let mut block = [SILENCE; BLOCK];
            for chunk in dst.chunks_mut(BLOCK * channels) {
                let frames = &mut block[..chunk.len() / channels];
                rt.process(frames);
                for (f, s) in chunk.chunks_exact_mut(channels).zip(frames) {
                    if channels == 1 {
                        f[0] = T::from_sample(0.5 * (s[0] + s[1]));
                    } else {
                        f[0] = T::from_sample(s[0]);
                        f[1] = T::from_sample(s[1]);
                        f[2..].fill(T::EQUILIBRIUM);
                    }
                }
            }
            let load =
                start.elapsed().as_secs_f32() * rate * channels as f32 / dst.len().max(1) as f32;
            let smoothed = f32::from_bits(shared.load.load(Relaxed)) * 0.92 + load * 0.08;
            shared.load.store(smoothed.to_bits(), Relaxed);
        },
        move |e| {
            if matches!(e, cpal::StreamError::BufferUnderrun) {
                error.xruns.fetch_add(1, Relaxed);
            } else {
                error
                    .output_lost
                    .store(true, std::sync::atomic::Ordering::Release);
            }
        },
        None,
    )?;
    stream.play()?;
    Ok(stream)
}
fn input_stream<T: SizedSample>(
    dev: &Device,
    config: &StreamConfig,
    mut sender: InputSender,
    first: usize,
    channels: usize,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let n = config.channels as usize;
    ensure!(first < n, "input channel {} is unavailable", first + 1);
    let pairs = channels.div_ceil(2);
    let mut packet = [SILENCE; MAX_INPUT_PAIRS];
    let error = sender.shared.clone();
    let stream = dev.build_input_stream(
        config,
        move |data: &[T], _| {
            for f in data.chunks_exact(n) {
                for (pair, src) in packet.iter_mut().zip(f[first..first + channels].chunks(2)) {
                    *pair = [
                        f32::from_sample(src[0]),
                        f32::from_sample(*src.last().unwrap()),
                    ];
                }
                sender.feed(&packet[..pairs]);
            }
        },
        move |e| {
            if matches!(e, cpal::StreamError::BufferUnderrun) {
                error.xruns.fetch_add(1, Relaxed);
            } else {
                error.errors.fetch_add(1, Relaxed);
            }
        },
        None,
    )?;
    stream.play()?;
    Ok(stream)
}
macro_rules! stream {
    ($format:expr,$function:ident,$($arg:expr),*)=>{match $format{
        SampleFormat::F32=>$function::<f32>($($arg),*),
        SampleFormat::F64=>$function::<f64>($($arg),*),
        SampleFormat::I16=>$function::<i16>($($arg),*),
        SampleFormat::I24=>$function::<cpal::I24>($($arg),*),
        SampleFormat::I32=>$function::<i32>($($arg),*),
        SampleFormat::U16=>$function::<u16>($($arg),*),
        SampleFormat::U32=>$function::<u32>($($arg),*),
        _=>bail!("unsupported device sample format"),
    }};
}

pub(super) struct Hardware {
    _output: Stream,
    input: Option<Stream>,
    _midi: Option<MidiInputConnection<()>>,
}
// Prefer the smallest format that exposes the entire requested window,
// otherwise the widest one at the device's default rate and sample format.
fn wider_input(
    default: &SupportedStreamConfig,
    ranges: impl Iterator<Item = SupportedStreamConfigRange>,
    settings: &Settings,
) -> Option<SupportedStreamConfig> {
    let needed = settings.channel
        + if settings.stereo {
            2 * MAX_INPUT_PAIRS
        } else {
            1
        };
    if default.channels() as usize >= needed {
        return None;
    }
    ranges
        .filter(|r| {
            r.channels() > default.channels() && r.sample_format() == default.sample_format()
        })
        .filter_map(|r| r.try_with_sample_rate(default.sample_rate()))
        .max_by_key(|r| {
            (
                (r.channels() as usize).min(needed),
                std::cmp::Reverse(r.channels()),
            )
        })
}
impl Hardware {
    pub fn devices() -> Devices {
        let host = cpal::default_host();
        let mut d = Devices::default();
        if let Ok(devices) = host.output_devices() {
            d.outputs = devices.filter_map(|v| device_name(&v)).collect();
        }
        if let Ok(devices) = host.input_devices() {
            d.inputs = devices.filter_map(|v| device_name(&v)).collect();
        }
        if let Ok(input) = MidiInput::new("NowDAW") {
            d.midi = input
                .ports()
                .iter()
                .filter_map(|p| input.port_name(p).ok())
                .collect();
        }
        d
    }
    pub fn open(p: &Project, s: &Settings) -> Result<(Client, Self, String)> {
        let dev = device(&s.output, false)?;
        let supported = dev.default_output_config()?;
        let mut config = supported.config();
        if s.buffer != 0 {
            config.buffer_size = cpal::BufferSize::Fixed(s.buffer);
        }
        let (mut client, rt) = pair(Graph::new(p, config.sample_rate)?);
        let output = stream!(
            supported.sample_format(),
            output_stream,
            &dev,
            &config,
            rt,
            client.shared.clone()
        )?;
        let mut send = client.take_midi_input().context("missing MIDI queue")?;
        let midi = if !s.midi.is_empty() {
            let input = MidiInput::new("NowDAW")?;
            let port = input
                .ports()
                .into_iter()
                .find(|p| input.port_name(p).ok().as_ref() == Some(&s.midi))
                .context("MIDI port unavailable")?;
            let error = client.shared.clone();
            Some(
                input
                    .connect(
                        &port,
                        "NowDAW keys",
                        move |_, msg, _| {
                            if let Some(event) = MidiEvent::parse(msg)
                                && send.push(event).is_err()
                            {
                                error.errors.fetch_add(1, Relaxed);
                            }
                        },
                        (),
                    )
                    .map_err(|e| anyhow::anyhow!("{e}"))?,
            )
        } else {
            None
        };
        let name = device_name(&dev).unwrap_or_else(|| "System output".into());
        Ok((
            client,
            Self {
                _output: output,
                input: None,
                _midi: midi,
            },
            name,
        ))
    }
    pub fn input(&mut self, on: bool, s: &Settings, client: &mut Client) -> Result<()> {
        if self.input.is_some() == on {
            return Ok(());
        }
        if !on {
            client.input(None)?;
            self.input = None;
            return Ok(());
        }
        let dev = device(&s.input, true)?;
        let default = dev.default_input_config()?;
        let wide = if s.stereo || s.channel >= default.channels() as usize {
            dev.supported_input_configs()
                .ok()
                .and_then(|ranges| wider_input(&default, ranges, s))
        } else {
            None
        };
        let start = |supported: &SupportedStreamConfig| -> Result<_> {
            let config = supported.config();
            let n = config.channels as usize;
            ensure!(
                s.channel < n,
                "input channel {} is unavailable",
                s.channel + 1
            );
            let channels = if s.stereo {
                (n - s.channel).min(2 * MAX_INPUT_PAIRS)
            } else {
                1
            };
            let (sender, rx) = InputSender::new(client, config.sample_rate, channels.div_ceil(2));
            let stream = stream!(
                supported.sample_format(),
                input_stream,
                &dev,
                &config,
                sender,
                s.channel,
                channels
            )?;
            Ok((stream, rx, channels))
        };
        let (stream, rx, channels) = if let Some(wide) = wide {
            start(&wide).or_else(|_| start(&default))?
        } else {
            start(&default)?
        };
        client.device_input(rx, channels)?;
        self.input = Some(stream);
        Ok(())
    }
    pub fn input_ready(&self) -> bool {
        self.input.is_some()
    }
    pub fn resume(&self) {}
    pub fn pump(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn select_an_input_layout_only_at_supported_rate_and_format() {
        let buf = cpal::SupportedBufferSize::Unknown;
        let default = SupportedStreamConfig::new(2, 48000, buf, SampleFormat::F32);
        let range = |n, rate, fmt| SupportedStreamConfigRange::new(n, 44100, rate, buf, fmt);
        let options = [
            range(8, 48000, SampleFormat::F32),
            range(16, 44100, SampleFormat::F32),
            range(16, 48000, SampleFormat::I16),
            range(32, 48000, SampleFormat::F32),
            range(20, 48000, SampleFormat::F32),
        ];
        let mut settings = Settings::default();
        assert!(wider_input(&default, options.into_iter(), &settings).is_none());
        settings.stereo = true;
        assert_eq!(
            wider_input(&default, options.into_iter(), &settings)
                .unwrap()
                .channels(),
            20
        );
        assert_eq!(
            wider_input(&default, options[..3].iter().copied(), &settings)
                .unwrap()
                .channels(),
            8
        );
        settings.channel = 6;
        assert_eq!(
            wider_input(&default, options.into_iter(), &settings)
                .unwrap()
                .channels(),
            32
        );
    }
}
