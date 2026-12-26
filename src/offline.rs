//! Short-lived worker for browser analysis and WAV output. PCM buffers arrive
//! as transferables and no messages go through the running audio graph.
use js_sys::{Float32Array, Function};
use nowdaw_engine::{dsp::*, *};
use wasm_bindgen::prelude::*;

fn error(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn reporter(progress: &Function) -> impl FnMut(f32) -> bool + '_ {
    let mut previous = 0;
    move |fraction: f32| {
        let percent = (fraction * 100.) as u32;
        if percent != previous {
            previous = percent;
            return progress.call1(&JsValue::NULL, &percent.into()).is_ok();
        }
        true
    }
}

#[wasm_bindgen]
pub struct OfflineRenderer {
    project: Project,
    settings: Bounce,
}

#[wasm_bindgen]
impl OfflineRenderer {
    #[wasm_bindgen(constructor)]
    pub fn new(project: &str, settings: &str) -> Result<Self, JsValue> {
        Ok(Self {
            project: serde_json::from_str(project).map_err(error)?,
            settings: serde_json::from_str(settings).map_err(error)?,
        })
    }

    pub fn source(&mut self, id: u64, data: Float32Array) -> Result<(), JsValue> {
        let sample = self
            .project
            .assets
            .get_mut(&id)
            .ok_or_else(|| error("unknown source"))?;
        if !data.length().is_multiple_of(2) || data.length() as usize / 2 > MAX_FRAMES {
            return Err(error("invalid audio length"));
        }
        let mut pcm = vec![SILENCE; data.length() as usize / 2];
        data.copy_to(pcm.as_flattened_mut());
        *sample = Sample::new(sample.name.clone(), sample.rate, pcm).map_err(error)?;
        Ok(())
    }

    pub fn analyze(self, progress: Function) -> Result<String, JsValue> {
        let mut graph = Graph::new(&self.project, self.settings.rate).map_err(error)?;
        let analysis = self
            .settings
            .analyze(&mut graph, reporter(&progress))
            .map_err(error)?;
        serde_json::to_string(&analysis).map_err(error)
    }

    pub fn wav(self, gain_db: f64, progress: Function) -> Result<Vec<u8>, JsValue> {
        let mut graph = Graph::new(&self.project, self.settings.rate).map_err(error)?;
        self.settings
            .write_gain(&mut graph, Vec::new(), gain_db, reporter(&progress))
            .map_err(error)
    }
}
