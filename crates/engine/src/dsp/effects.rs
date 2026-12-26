use super::{BLOCK, PluginNote, Time, db};
use crate::{Effect, Frame, FxKind, Parameter};

/// The shell creates and releases processors off the audio callback.
pub trait Plugin: Send {
    /// Called between hardware callbacks, including when stopped. Return true
    /// to wake a sleeping processor that has requested audio processing.
    fn service(&mut self, _params: &[Parameter], _updated: bool) -> bool {
        false
    }
    fn process(
        &mut self,
        audio: &mut [Frame],
        params: &[Parameter],
        time: Time,
        notes: &[PluginNote],
    ) -> bool;
    fn reset(&mut self);
}
/// A preallocated stereo delay. Reset only moves the cursor and invalidates
/// old samples, keeping seeks constant-time even with long plugin lookahead.
#[derive(Default)]
pub(super) struct Alignment {
    history: Vec<Frame>,
    cursor: usize,
    valid: usize,
}
impl Alignment {
    pub fn len(&self) -> usize {
        self.history.len()
    }
    pub fn prepare(&mut self, frames: usize) {
        self.history.resize(frames, [0.; 2]);
        self.reset();
    }
    pub fn reset(&mut self) {
        self.cursor = 0;
        self.valid = 0;
    }
    pub fn apply(&mut self, audio: &mut [Frame]) {
        let size = self.len();
        if size == 0 {
            return;
        }
        for frame in audio {
            *frame = self.next(*frame);
        }
    }
    #[inline]
    pub fn next(&mut self, frame: Frame) -> Frame {
        let size = self.len();
        if size == 0 {
            return frame;
        }
        let current = std::mem::replace(&mut self.history[self.cursor], frame);
        self.cursor += 1;
        if self.cursor == size {
            self.cursor = 0;
        }
        if self.valid == size {
            current
        } else {
            self.valid += 1;
            [0.; 2]
        }
    }
}
pub struct Slot {
    kind: FxKind,
    room: Vec<[f32; 4]>,
    delay: Vec<Frame>,
    pos: usize,
    filled: usize,
    z: [Frame; 4],
    phase: f32,
    envelope: f32,
    pub plugin: Option<Box<dyn Plugin>>,
    pub generation: u64,
    pub(super) dry: Alignment,
    pub(super) detector: Option<(usize, crate::Id)>,
    pub(super) main_delay: Alignment,
    pub(super) key_delay: Alignment,
}
impl Slot {
    pub fn new(kind: FxKind, rate: u32) -> Self {
        let n = match kind {
            FxKind::Delay => rate as usize + 4,

            FxKind::Chorus => rate as usize / 20 + 4,
            _ => 0,
        };
        let room = if kind == FxKind::Reverb {
            vec![[0.; 4]; rate as usize / 8 + 4]
        } else {
            Vec::new()
        };
        Self {
            kind,
            room,
            delay: vec![[0.; 2]; n],
            pos: 0,
            filled: 0,
            z: [[0.; 2]; 4],
            phase: 0.,
            envelope: 0.,
            plugin: None,
            generation: 0,
            dry: Default::default(),
            detector: None,
            main_delay: Default::default(),
            key_delay: Default::default(),
        }
    }
    pub fn inherit(&mut self, old: &mut Slot) {
        if self.kind == old.kind
            && self.generation == old.generation
            && self.plugin.is_none()
            && self.dry.len() == old.dry.len()
            && self.detector == old.detector
            && self.main_delay.len() == old.main_delay.len()
            && self.key_delay.len() == old.key_delay.len()
        {
            std::mem::swap(self, old);
        }
    }
    pub fn reset(&mut self) {
        self.pos = 0;
        self.filled = 0;
        self.z = [[0.; 2]; 4];
        self.phase = 0.;
        self.envelope = 0.;
        self.dry.reset();
        self.main_delay.reset();
        self.key_delay.reset();
        if let Some(plugin) = &mut self.plugin {
            plugin.reset();
        }
    }
    #[inline]
    fn tap(&self, frames: usize) -> Frame {
        if frames > self.filled {
            return [0.; 2];
        }
        self.delay[(self.pos + self.delay.len() - frames) % self.delay.len()]
    }
    fn push(&mut self, x: Frame) {
        self.delay[self.pos] = x;
        self.pos = (self.pos + 1) % self.delay.len();
        self.filled = (self.filled + 1).min(self.delay.len());
    }
    pub fn run(
        &mut self,
        data: &mut [Frame],
        config: &Effect,
        time: Time,
        notes: &[PluginNote],
        timeline: crate::Timeline<'_>,
        key: Option<&[Frame]>,
    ) -> bool {
        if !config.enabled {
            return true;
        }
        if let Some(ext) = &config.external {
            let mut wet = [[0.; 2]; BLOCK];
            let wet = &mut wet[..data.len()];
            wet.copy_from_slice(data);
            self.dry.apply(data);
            let Some(processor) = &mut self.plugin else {
                return false;
            };
            if !processor.process(
                wet,
                &ext.params,
                time,
                if ext.instrument { notes } else { &[] },
            ) || !wet
                .iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() <= 128.)
            {
                return false;
            }
            // The mix control is after the external processor, so its
            // envelope follows the compensated output of this slot.
            let delay = self.dry.len() as i64;
            for (i, (s, y)) in data.iter_mut().zip(wet).enumerate() {
                let mix = if config.automation[3].is_empty() {
                    config.params[3]
                } else {
                    let frame = time.frame - delay + if time.playing { i as i64 } else { 0 };
                    config.value_at(3, timeline.frame_beat(frame, time.rate))
                };
                for k in 0..2 {
                    s[k] += (y[k] - s[k]) * mix;
                }
            }
        } else if config.curves_active() {
            for (i, s) in data.iter_mut().enumerate() {
                let frame = time.frame + if time.playing { i as i64 } else { 0 };
                let beat = timeline.frame_beat(frame, time.rate);
                let params = std::array::from_fn(|i| config.value_at(i, beat));
                self.builtin(
                    std::slice::from_mut(s),
                    params,
                    time.rate as f32,
                    key.map(|data| &data[i..=i]),
                );
            }
        } else {
            self.builtin(data, config.params, time.rate as f32, key);
        }
        true
    }
    pub fn builtin(
        &mut self,
        data: &mut [Frame],
        params: [f32; 4],
        rate: f32,
        key: Option<&[Frame]>,
    ) {
        let [a, b, c, mix] = params;
        use FxKind::*;
        let mut v = [0.; 4];
        let mut taps = [0usize; 4];
        let coeff = |freq: f32| 1. - (-std::f32::consts::TAU * freq / rate).exp();
        match self.kind {
            Equalizer => v = [db(30. * a - 15.), db(30. * b - 15.), db(30. * c - 15.), 0.],
            Compressor => {
                v = [
                    db(-48. + 48. * a),
                    1. / (1. + b * 19.) - 1.,
                    db(c * 18.),
                    0.,
                ]
            }
            Drive => {
                v = [
                    1. + 19. * a,
                    1.4 * b - 0.7,
                    db(24. * c - 18.),
                    (1.4 * b - 0.7).tanh(),
                ]
            }
            Filter => {
                let g = (std::f32::consts::PI * (30. * 630f32.powf(a) / rate).min(0.45)).tan();
                let k = 2. - 1.93 * b;
                v = [g, 1. / (1. + g * (g + k)), 1. + 4. * c, 0.];
            }
            Limiter => {
                v = [
                    db(18. * a),
                    db(-12. + 11.9 * b),
                    (-1. / (rate * (0.012 + c * 0.49))).exp(),
                    0.,
                ]
            }
            Delay => {
                let seconds = 0.025 + a * 0.94;
                taps[0] = (rate * seconds) as usize;
                taps[1] = (rate * seconds * (1. - c * 0.27)) as usize;
            }
            Reverb => {
                taps = [0.0311, 0.0377, 0.0437, 0.0531]
                    .map(|s| (rate * s * (0.43 + 1.53 * a)) as usize);
                v = [0.36 + 0.601 * b, coeff(850. + (1. - c) * 11500.), 0., 0.];
            }
            Chorus => {
                v = [
                    (0.08 + 3.8 * a) / rate,
                    rate * (0.001 + 0.005 * b),
                    rate * 0.015,
                    c * 0.5,
                ]
            }
            Clap | Vst3 => return,
        }
        let lo = coeff(220.);
        let hi = coeff(3700.);
        let fast = 1. - (-1. / (rate * 0.004)).exp();
        let slow = 1. - (-1. / (rate * 0.13)).exp();
        for (index, dry) in data.iter_mut().enumerate() {
            let [l, r] = *dry;
            let mut y = [0.; 2];
            match self.kind {
                Equalizer => {
                    for k in 0..2 {
                        self.z[0][k] += lo * (dry[k] - self.z[0][k]);
                        self.z[1][k] += hi * (dry[k] - self.z[1][k]);
                        y[k] = self.z[0][k] * v[0]
                            + (self.z[1][k] - self.z[0][k]) * v[1]
                            + (dry[k] - self.z[1][k]) * v[2];
                    }
                }
                Filter => {
                    for k in 0..2 {
                        let x = (dry[k] * v[2]).tanh();
                        let b1 = v[1] * (self.z[0][k] + v[0] * (x - self.z[1][k]));
                        let low = self.z[1][k] + v[0] * b1;
                        self.z[0][k] = 2. * b1 - self.z[0][k];
                        self.z[1][k] = 2. * low - self.z[1][k];
                        y[k] = low / v[2].sqrt();
                    }
                }
                Compressor => {
                    let [kl, kr] = key.map_or(*dry, |src| self.key_delay.next(src[index]));
                    let peak = kl.abs().max(kr.abs());
                    let speed = if peak > self.envelope { fast } else { slow };
                    self.envelope += speed * (peak - self.envelope);
                    let gain = (self.envelope / v[0]).max(1.).powf(v[1]) * v[2];
                    y = [l * gain, r * gain];
                }
                Drive => y = dry.map(|x| ((x * v[0] + v[1]).tanh() - v[3]) * v[2]),
                Limiter => {
                    self.envelope = (self.envelope * v[2]).max(l.abs()).max(r.abs());
                    let gain = v[0].min(v[1] / self.envelope.max(1e-9));
                    y = [l * gain, r * gain];
                }
                Delay => {
                    y = [self.tap(taps[0])[0], self.tap(taps[1])[1]];
                    let feedback = b * 0.935;
                    self.push([
                        l + feedback * (y[0] + c * (y[1] - y[0])),
                        r + feedback * (y[1] + c * (y[0] - y[1])),
                    ]);
                }
                Reverb => {
                    // Four incommensurate taps with a damped, orthogonal feedback matrix.
                    let n = self.room.len();
                    let q: [f32; 4] = std::array::from_fn(|k| {
                        if self.filled < taps[k] {
                            0.
                        } else {
                            self.room[(self.pos + n - taps[k]) % n][k]
                        }
                    });
                    for (state, x) in self.z.iter_mut().zip(q) {
                        state[0] += v[1] * (x - state[0]);
                    }
                    let [u, w, x, z] = self.z.map(|s| s[0]);
                    let f = v[0] * 0.5;
                    self.room[self.pos] = [
                        l * 0.45 + f * (u + w + x + z),
                        r * 0.45 + f * (u - w + x - z),
                        l * 0.35 + f * (u + w - x - z),
                        -r * 0.35 + f * (u - w - x + z),
                    ];
                    self.pos = (self.pos + 1) % n;
                    self.filled = (self.filled + 1).min(n);
                    y = [0.72 * (u - x + w), 0.72 * (z - w + x)];
                }
                Chorus => {
                    for (k, o) in y.iter_mut().enumerate() {
                        let d = v[2]
                            + v[1] * (std::f32::consts::TAU * (self.phase + v[3] * k as f32)).sin();
                        let x = self.tap(d as usize)[k];
                        *o = x + d.fract() * (self.tap(d as usize + 1)[k] - x);
                    }
                    self.push(*dry);
                    self.phase = (self.phase + v[0]).fract();
                }
                Clap | Vst3 => unreachable!(),
            }
            for k in 0..2 {
                dry[k] += mix * (y[k] - dry[k]);
            }
        }
    }
}
