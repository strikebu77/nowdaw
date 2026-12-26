mod midi_input;
mod monitor;
mod realtime;
use anyhow::{Result, bail};
pub use midi_input::{MidiActivity, MidiEvent};
pub use monitor::{ListenMode, Monitor};
use nowdaw_engine::{
    Frame, MAX_INPUT_PAIRS, Project,
    dsp::{BLOCK, Graph, SILENCE},
};
pub use realtime::{Client, Flags, Realtime, pair};
use web_time::Instant;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub output: String,
    pub input: String,
    pub midi: String,
    pub buffer: u32,
    pub channel: usize,
    pub stereo: bool,
}
#[derive(Default)]
pub struct Devices {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
    pub midi: Vec<String>,
}
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
use native::Hardware;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
use browser::Hardware;

pub struct Audio {
    pub client: Client,
    pub settings: Settings,
    hardware: Option<Hardware>,
    silent: Option<(Realtime, Instant)>,
    pub issue: Option<String>,
    pub output: String,
}
impl Audio {
    #[cfg(test)]
    pub(crate) fn render_test_block(&mut self, frames: &mut [Frame]) {
        self.silent
            .as_mut()
            .expect("offline test driver")
            .0
            .process(frames);
    }
    pub fn devices() -> Devices {
        Hardware::devices()
    }
    pub fn open(project: &Project, settings: Settings) -> Result<Self> {
        let (client, hardware, output) = Hardware::open(project, &settings)?;
        Ok(Self {
            client,
            settings,
            output,
            hardware: Some(hardware),
            silent: None,
            issue: None,
        })
    }
    /// Keep editing, file rendering and transport usable with no audio device.
    pub fn silent(project: &Project, message: String) -> Self {
        Self::silent_at(project, message, 48000, Settings::default())
    }
    fn silent_at(project: &Project, message: String, rate: u32, settings: Settings) -> Self {
        let (client, engine) = pair(Graph::new(project, rate).expect("validated session"));
        Self {
            client,
            settings,
            output: "Offline".into(),
            hardware: None,
            silent: Some((engine, Instant::now())),
            issue: Some(message),
        }
    }
    /// Drop the device before draining queued MIDI and PCM. This returns
    /// ownership of the audio thread's graph, including its plugin handles.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn retire_failed_output(&mut self) -> bool {
        if self
            .client
            .shared
            .output_lost
            .swap(false, std::sync::atomic::Ordering::AcqRel)
        {
            self.hardware = None;
            self.silent = None;
            return true;
        }
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn fallback(&mut self, p: &Project, beat: f64) {
        let settings = std::mem::take(&mut self.settings);
        *self = Self::silent_at(
            p,
            "Audio output disconnected. Reconnect in Settings.".into(),
            self.client.rate,
            settings,
        );
        let _ = self.client.transport(beat, false, None);
    }
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn simulate_loss(&mut self) {
        self.client
            .shared
            .output_lost
            .store(true, std::sync::atomic::Ordering::Release);
    }
    pub fn pump(&mut self) {
        self.client.collect();
        if let Some((engine, last)) = &mut self.silent {
            let mut frames =
                (last.elapsed().as_secs_f64().min(0.25) * self.client.rate as f64) as usize;
            *last = Instant::now();
            let mut out = [SILENCE; BLOCK];
            while frames > 0 {
                let n = frames.min(BLOCK);
                engine.process(&mut out[..n]);
                frames -= n;
            }
        }
        if let Some(hw) = &mut self.hardware {
            hw.pump();
            #[cfg(target_arch = "wasm32")]
            if hw.offline() && self.issue.is_none() {
                let _ = self.client.transport(self.client.beat(), false, None);
                self.issue = Some("Web Audio unavailable. Reconnect in Settings.".into());
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    pub fn flush(&self) {
        if let Some(h) = &self.hardware {
            h.flush();
        }
    }
    pub fn set_input(&mut self, on: bool) -> Result<()> {
        if let Some(hw) = &mut self.hardware {
            hw.input(on, &self.settings, &mut self.client)
        } else if on {
            bail!("no audio device available")
        } else {
            Ok(())
        }
    }
    pub fn input_ready(&self) -> bool {
        self.hardware.as_ref().is_some_and(|h| h.input_ready())
    }
    pub fn next_midi(&mut self) -> Option<MidiActivity> {
        self.client.next_midi()
    }
    pub fn resume(&self) {
        if let Some(h) = &self.hardware {
            h.resume();
        }
    }
}

struct InputSender {
    tx: rtrb::Producer<Frame>,
    shared: std::sync::Arc<realtime::Shared>,
    previous: [Frame; MAX_INPUT_PAIRS],
    position: f64,
    step: f64,
    first: bool,
}
impl InputSender {
    fn new(client: &Client, rate: u32, pairs: usize) -> (Self, rtrb::Consumer<Frame>) {
        let (tx, rx) = rtrb::RingBuffer::new(client.rate as usize / 2 * pairs);
        (
            Self {
                tx,
                shared: client.shared.clone(),
                previous: [SILENCE; MAX_INPUT_PAIRS],
                position: 0.,
                step: rate as f64 / client.rate as f64,
                first: true,
            },
            rx,
        )
    }
    // All channels share a resampling phase. Only enqueue complete device
    // frames so an overrun never rotates one pair into the next input.
    fn feed(&mut self, next: &[Frame]) {
        use std::sync::atomic::Ordering::Relaxed;
        let previous = &mut self.previous[..next.len()];
        if self.first {
            self.first = false;
            previous.copy_from_slice(next);
            self.position = 1.;
        }
        while self.position <= 1. {
            let f = self.position as f32;
            if self.tx.slots() < next.len() {
                self.shared.drops.fetch_add(1, Relaxed);
            } else {
                for (prev, new) in previous.iter().zip(next) {
                    let frame = if f == 1. {
                        *new
                    } else {
                        std::array::from_fn(|k| prev[k] + (new[k] - prev[k]) * f)
                    };
                    let result = self.tx.push(frame);
                    debug_assert!(result.is_ok());
                }
            }
            self.position += self.step;
        }
        self.position -= 1.;
        previous.copy_from_slice(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_sixteen_inputs_resample_together_without_pair_rotation_on_overrun() {
        let (client, _) = pair(Graph::new(&Project::default(), 48000).unwrap());
        let (mut send, mut receive) = InputSender::new(&client, 24000, MAX_INPUT_PAIRS);
        let frame = |n: f32| {
            std::array::from_fn::<_, MAX_INPUT_PAIRS, _>(|i| [n + i as f32, -n - i as f32])
        };
        for i in 0..=12001 {
            send.feed(&frame(i as f32));
        }
        assert_eq!(client.drops(), 3);
        assert_eq!(receive.slots(), 24000 * MAX_INPUT_PAIRS);
        for i in 0..24000 {
            for expected in frame(i as f32 / 2.) {
                assert_eq!(receive.pop().unwrap(), expected);
            }
        }
        send.feed(&frame(12002.));
        for expected in frame(12001.5).into_iter().chain(frame(12002.)) {
            assert_eq!(receive.pop().unwrap(), expected);
        }
    }
    #[test]
    fn input_rate_conversion_keeps_stereo_timing() {
        let (client, _) = pair(Graph::new(&Project::default(), 48000).unwrap());
        for rate in [24000, 44100, 48000, 96000] {
            let (mut sender, mut rx) = InputSender::new(&client, rate, 1);
            for i in 0..=rate / 4 {
                sender.feed(&[[i as f32 / rate as f32, -(i as f32) / rate as f32]]);
            }
            assert!((12000..=12001).contains(&rx.slots()));
            for i in 0..12000 {
                let [l, r] = rx.pop().unwrap();
                assert!((l - i as f32 / 48000.).abs() < 1e-6);
                assert_eq!(l, -r);
            }
        }
    }
}

mod take;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use take::journal;
pub use take::{MidiLane, Take};
