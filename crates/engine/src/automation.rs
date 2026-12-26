//! Insert automation is normalized to [0,1] and travels with the effect.
//! External controls use the plugin's stable parameter ID, never its list index.
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlId {
    /// 0–3 for built-ins, 3 for the host's wet/dry or instrument level.
    Knob(u8),
    /// A parameter marked automatable by the plugin.
    Plugin(u32),
}

pub(crate) fn validate_curve(curve: &[Point], range: [f32; 2]) -> Result<()> {
    let mut last = -1.;
    for p in curve {
        ensure!(
            p.beat > last
                && (0.0..=MAX_BEAT).contains(&p.beat)
                && (range[0]..=range[1]).contains(&p.value),
            "invalid or unordered automation point"
        );
        last = p.beat;
    }
    Ok(())
}

impl Parameter {
    pub fn normalized(&self, value: f64) -> f32 {
        ((value - self.min) / (self.max - self.min)).clamp(0., 1.) as f32
    }
    pub fn denormalized(&self, v: f32) -> f64 {
        let raw = self.min + (self.max - self.min) * v as f64;
        (if self.stepped { raw.round() } else { raw }).clamp(self.min, self.max)
    }
    pub fn at(&self, beat: f64) -> f64 {
        if self.automation.is_empty() {
            self.value
        } else {
            self.denormalized(envelope(&self.automation, beat, 0.))
        }
    }
}

impl Effect {
    pub(crate) fn no_curves(a: &[Arc<Vec<Point>>; 4]) -> bool {
        a.iter().all(|points| points.is_empty())
    }
    pub fn curves_active(&self) -> bool {
        !Self::no_curves(&self.automation)
    }
    pub fn value_at(&self, index: usize, beat: f64) -> f32 {
        envelope(&self.automation[index], beat, self.params[index])
    }
    fn knob(&self, index: u8) -> Result<usize> {
        ensure!(
            index < 4 && (self.external.is_none() || index == 3),
            "unknown insert knob"
        );
        Ok(index as usize)
    }
    fn parameter(&self, id: u32) -> Result<&Parameter> {
        self.external
            .as_ref()
            .and_then(|e| e.params.iter().find(|p| p.id == id))
            .context("unknown plugin parameter")
    }
    fn parameter_mut(&mut self, id: u32) -> Result<&mut Parameter> {
        self.external
            .as_mut()
            .and_then(|e| e.params.iter_mut().find(|p| p.id == id))
            .context("unknown plugin parameter")
    }
    pub fn control_label(&self, id: ControlId) -> Result<&str> {
        match id {
            ControlId::Knob(n) => Ok(if self.is_instrument() && n == 3 {
                "Instrument level"
            } else {
                self.kind.labels()[self.knob(n)?]
            }),
            ControlId::Plugin(id) => Ok(&self.parameter(id)?.name),
        }
    }
    pub fn curve(&self, id: ControlId) -> Result<&[Point]> {
        match id {
            ControlId::Knob(n) => Ok(&self.automation[self.knob(n)?]),
            ControlId::Plugin(id) => {
                let param = self.parameter(id)?;
                ensure!(
                    param.automatable,
                    "the plugin does not support automating this control"
                );
                Ok(&param.automation)
            }
        }
    }
    pub fn curve_mut(&mut self, id: ControlId) -> Result<&mut Vec<Point>> {
        let points = match id {
            ControlId::Knob(n) => {
                let i = self.knob(n)?;
                &mut self.automation[i]
            }
            ControlId::Plugin(id) => {
                let param = self.parameter_mut(id)?;
                ensure!(
                    param.automatable,
                    "the plugin does not support automating this control"
                );
                &mut param.automation
            }
        };
        Ok(Arc::make_mut(points))
    }
    pub fn control_value(&self, id: ControlId, beat: f64) -> Result<f32> {
        match id {
            ControlId::Knob(n) => Ok(self.value_at(self.knob(n)?, beat)),
            ControlId::Plugin(id) => {
                let p = self.parameter(id)?;
                Ok(p.normalized(p.at(beat)))
            }
        }
    }
    pub fn set_control(&mut self, id: ControlId, value: f32) -> Result<()> {
        ensure!((0.0..=1.).contains(&value), "insert value must be in [0,1]");
        match id {
            ControlId::Knob(n) => self.params[self.knob(n)?] = value,
            ControlId::Plugin(id) => {
                let p = self.parameter_mut(id)?;
                p.value = p.denormalized(value);
            }
        }
        Ok(())
    }
}

impl Project {
    pub fn effect(&self, track: Id, effect: Id) -> Result<&Effect> {
        self.fx(track)?
            .iter()
            .find(|f| f.id == effect)
            .context("insert not found")
    }
    pub fn effect_mut(&mut self, track: Id, effect: Id) -> Result<&mut Effect> {
        self.fx_mut(track)?
            .iter_mut()
            .find(|f| f.id == effect)
            .context("insert not found")
    }
}
