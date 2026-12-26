use super::*;
use js_sys::Float32Array;
use realtime::remote::Bridge;
use std::{cell::RefCell, rc::Rc, sync::atomic::Ordering::Relaxed};
use wasm_bindgen::{JsCast, prelude::*};

#[wasm_bindgen(module = "/web/bridge.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    fn createAudio(settings: &str) -> std::result::Result<u32, JsValue>;
    fn connectAudio(report: &js_sys::Function);
    fn closeAudio();
    fn resumeAudio();
    fn enableMic(on: bool);
    fn micState() -> i32;
    fn audioError() -> bool;
    fn audioFailed() -> bool;
    fn enableMidi();
}
type ReportCallback = Closure<dyn FnMut(String, Float32Array)>;
pub(super) struct Hardware {
    _report: ReportCallback,
    bridge: Rc<RefCell<Bridge>>,
    shared: std::sync::Arc<realtime::Shared>,
    input: bool,
    fallback: Option<Instant>,
}
impl Hardware {
    pub fn devices() -> Devices {
        Devices {
            midi: vec!["Web MIDI".into()],
            ..Default::default()
        }
    }
    pub fn open(p: &Project, s: &Settings) -> Result<(Client, Self, String)> {
        let rate = createAudio(&serde_json::to_string(s)?)
            .map_err(|e| anyhow::anyhow!("Web Audio unavailable: {e:?}"))?;
        let (client, rt) = pair(Graph::new(p, rate)?);
        let shared = client.shared.clone();
        let bridge = Rc::new(RefCell::new(Bridge::new(rt)));
        let sync = bridge.clone();
        let errors = shared.clone();
        let report: ReportCallback = Closure::new(move |json: String, capture: Float32Array| {
            if sync.borrow_mut().receive(&json, capture).is_err() {
                errors.errors.fetch_add(1, Relaxed);
            }
        });
        connectAudio(report.as_ref().unchecked_ref());
        if !s.midi.is_empty() {
            enableMidi();
        }
        Ok((
            client,
            Self {
                _report: report,
                bridge,
                shared,
                input: false,
                fallback: None,
            },
            "Web Audio".into(),
        ))
    }
    pub fn input(&mut self, on: bool, _: &Settings, _: &mut Client) -> Result<()> {
        if on && self.fallback.is_some() {
            anyhow::bail!("Web Audio is offline");
        }
        if self.input != on {
            enableMic(on);
            self.input = on;
        }
        Ok(())
    }
    pub fn input_ready(&self) -> bool {
        micState() == 1
    }
    pub fn resume(&self) {
        resumeAudio();
    }
    pub fn flush(&self) {
        if self.fallback.is_none() && self.bridge.borrow_mut().flush().is_err() {
            self.shared.errors.fetch_add(1, Relaxed);
        }
    }
    pub fn offline(&self) -> bool {
        self.fallback.is_some()
    }
    pub fn pump(&mut self) {
        if audioError() {
            self.shared.errors.fetch_add(1, Relaxed);
        }
        if audioFailed() && self.fallback.is_none() {
            self.bridge.borrow_mut().disconnect();
            self.fallback = Some(Instant::now());
        }
        if let Some(last) = &mut self.fallback {
            self.bridge
                .borrow_mut()
                .simulate(last.elapsed().as_secs_f64().min(0.25));
            *last = Instant::now();
        }
    }
}
impl Drop for Hardware {
    fn drop(&mut self) {
        closeAudio();
    }
}
