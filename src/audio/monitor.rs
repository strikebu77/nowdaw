//! Device-only listening path, downstream of master metering, clicks and cues.
use nowdaw_engine::{Frame, dsp::db};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Serialize, serde::Deserialize))]
pub enum ListenMode {
    #[default]
    Stereo,
    Mono,
    Side,
    Left,
    Right,
    Swap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Serialize, serde::Deserialize))]
pub struct Monitor {
    pub level_db: f32,
    pub mode: ListenMode,
    pub dim: bool,
    pub mute: bool,
}

impl Monitor {
    pub fn gain_db(self) -> f32 {
        self.level_db + if self.dim { -18. } else { 0. }
    }

    fn matrix(self) -> [f32; 4] {
        if self.mute {
            return [0.; 4];
        }
        let coeff = match self.mode {
            ListenMode::Stereo => [1., 0., 0., 1.],
            ListenMode::Mono => [0.5, 0.5, 0.5, 0.5],
            ListenMode::Side => [0.5, -0.5, 0.5, -0.5],
            ListenMode::Left => [1., 0., 1., 0.],
            ListenMode::Right => [0., 1., 0., 1.],
            ListenMode::Swap => [0., 1., 1., 0.],
        };
        let gain = db(self.gain_db());
        coeff.map(|v| v * gain)
    }
}

pub(super) struct Output {
    current: [f32; 4],
    target: [f32; 4],
    step: [f32; 4],
    left: usize,
}

impl Default for Output {
    fn default() -> Self {
        let stereo = Monitor::default().matrix();
        Self {
            current: stereo,
            target: stereo,
            step: [0.; 4],
            left: 0,
        }
    }
}

impl Output {
    pub fn set(&mut self, value: Monitor, rate: u32, initial: bool) {
        self.target = value.matrix();
        // Interpolate changes over 5 ms, including when a second change
        // interrupts an earlier one. Never ramp up from unity at startup.
        if initial {
            self.left = 0;
            self.current = self.target;
        } else {
            self.left = (rate as usize / 200).max(1);
            self.step =
                std::array::from_fn(|i| (self.target[i] - self.current[i]) / self.left as f32);
        }
    }

    pub fn process(&mut self, frames: &mut [Frame]) {
        for frame in frames {
            if self.left != 0 {
                self.left -= 1;
                if self.left == 0 {
                    self.current = self.target;
                } else {
                    for (v, step) in self.current.iter_mut().zip(self.step) {
                        *v += step;
                    }
                }
            }
            let [a, b, c, d] = self.current;
            let [l, r] = *frame;
            *frame = [
                (a * l + b * r).clamp(-1., 1.),
                (c * l + d * r).clamp(-1., 1.),
            ];
        }
    }
}
