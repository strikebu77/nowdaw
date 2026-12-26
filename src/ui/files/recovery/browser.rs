use super::*;
use js_sys::Uint8Array;
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/web/recovery.js")]
extern "C" {
    fn probeRecovery();
    fn hasRecovery() -> bool;
    fn readRecovery();
    fn recoveryData() -> Uint8Array;
    fn recoveryError() -> String;
    fn recoveryStatus() -> i32;
    #[wasm_bindgen(catch)]
    fn beginRecovery(header: &[u8]) -> std::result::Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    fn recoverySource(id: u64, size: &[u8], pcm: &[f32]) -> std::result::Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    fn commitRecovery() -> std::result::Result<(), JsValue>;
    fn releaseRecovery();
}

pub(super) struct Local {
    writing: Option<u64>,
    pub reading: Option<u64>,
    sources: BTreeMap<Id, Weak<Vec<AudioFrame>>>,
}

impl Local {
    pub fn new() -> Self {
        probeRecovery();
        Self {
            writing: None,
            reading: None,
            sources: BTreeMap::new(),
        }
    }

    pub fn busy(&self) -> bool {
        self.reading.is_some() || self.writing.is_some()
    }
    pub fn available(&self) -> bool {
        !self.busy() && hasRecovery()
    }
    pub fn read(&mut self, revision: u64) {
        if self.busy() {
            return;
        }
        self.reading = Some(revision);
        readRecovery();
    }
    pub fn loaded(&mut self) -> Option<Result<(u64, Project)>> {
        let revision = self.reading?;
        let result = match recoveryStatus() {
            0 => return None,
            1 => read_project(&recoveryData().to_vec()[..]).map(|p| (revision, p)),
            _ => Err(anyhow::anyhow!(recoveryError())),
        };
        self.reading = None;
        Some(result)
    }
    pub fn release(&mut self) {
        self.sources.clear();
        releaseRecovery();
    }
    pub fn write(&mut self, p: &Project, revision: u64) -> Result<()> {
        let header = project_header(p)?;
        let mut next = BTreeMap::new();
        let mut submit = || {
            beginRecovery(&header)?;
            for (&id, sample) in &p.assets {
                let source = Arc::downgrade(&sample.frames);
                let unchanged = self.sources.get(&id).is_some_and(|s| s.ptr_eq(&source));
                next.insert(id, source);
                // WASM memory is little-endian. Blob copies a view before the
                // binding returns. An empty slice reuses an immutable block.
                let frames = if unchanged {
                    &[][..]
                } else {
                    sample.frames.as_flattened()
                };
                recoverySource(id, &(sample.frames.len() as u32).to_le_bytes(), frames)?;
            }
            commitRecovery()
        };
        if let Err(e) = submit() {
            self.release();
            anyhow::bail!("Cannot prepare a local copy · {e:?}");
        }
        self.sources = next;
        self.writing = Some(revision);
        Ok(())
    }
    pub fn written(&mut self) -> Option<Result<u64>> {
        let revision = self.writing?;
        let result = match recoveryStatus() {
            0 => return None,
            1 => Ok(revision),
            _ => Err(anyhow::anyhow!(recoveryError())),
        };
        self.writing = None;
        Some(result)
    }
}
