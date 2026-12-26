use crate::{Frame, Instrument, Playback, Voice, ZoneReader};
use std::f32::consts::TAU;

pub fn hz(key: u8) -> f64 {
    440. * 2f64.powf((key as f64 - 69.) / 12.)
}
fn sin(phase: f64) -> f32 {
    ((phase.fract() as f32) * TAU).sin()
}

// PolyBLEP correction at each discontinuity keeps the oscillator usable in high registers.
fn saw(phase: f64, step: f32) -> f32 {
    let t = phase.fract() as f32;
    let mut s = 2. * t - 1.;
    if t < step {
        let x = t / step;
        s += (x - 1.) * (x - 1.);
    } else if t > 1. - step {
        let x = (t - 1.) / step;
        s -= (x + 1.) * (x + 1.);
    }
    s
}
fn noise(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9e3779b9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    (x as i32 as f32) * (1. / 2147483648.)
}
fn drum(key: u8, t: f32, tone: f32, rate: f32) -> f32 {
    let n = (t * rate) as u32;
    let white = noise(n);
    let hp = white - noise(n.wrapping_sub(1)) * 0.84;
    let kick = || {
        let sweep = 1.6 * (1. - (-85. * t).exp());
        let body = (TAU * ((44. + 12. * tone) * t + sweep)).sin();
        1.15 * (body * 1.35).tanh() * (-9.8 * t).exp() + 0.12 * hp * (-290. * t).exp()
    };
    match key {
        35 | 36 => kick(),
        38 | 40 => {
            let body =
                (TAU * (179. * t + 0.38 * (1. - (-110. * t).exp()))).sin() * (-23. * t).exp();
            0.6 * body + (white * 0.52 + hp * 0.28 * tone) * (-14. * t).exp()
        }
        39 | 37 => {
            let snap = if t < 0.042 {
                (-150. * (t % 0.014)).exp()
            } else {
                0.
            };
            hp * (0.6 * snap + 0.36 * (-13. * t).exp())
        }
        42 | 44 | 46 | 49 | 51 | 57 => {
            let decay = match key {
                42 | 44 => 51.,
                46 => 12.,
                _ => 5.3,
            };
            let ring = (t * TAU * 5183.).sin() * (t * TAU * 7211.).sin();
            (0.32 * hp + 0.08 * ring) * (0.6 + 0.55 * tone) * (-decay * t).exp()
        }
        _ => {
            let pitch = 80. + (key as f32 - 36.).max(0.) * 9.;
            0.75 * (TAU * (pitch * t + 0.3 * (1. - (-40. * t).exp()))).sin() * (-12. * t).exp()
                + 0.12 * hp * (-90. * t).exp()
        }
    }
}

pub struct Oscillator<'a> {
    pub instrument: &'a Instrument,
    pub sample: Option<ZoneReader<'a>>,
    pub rate: f64,
    pub key: u8,
    pub velocity: f32,
    pub frequency: f64,
}
impl<'a> Oscillator<'a> {
    pub fn new(
        instrument: &'a Instrument,
        sample: Option<ZoneReader<'a>>,
        rate: f64,
        key: u8,
        velocity: u8,
    ) -> Self {
        let frequency = hz(key);
        Self {
            instrument,
            sample,
            rate,
            key,
            velocity: velocity as f32 / 127.,
            frequency,
        }
    }
    #[inline]
    pub fn frame(&self, seconds: f64, held: f64) -> Frame {
        self.expressive(seconds, held, seconds, 1.)
    }
    #[inline]
    pub(super) fn expressive(&self, seconds: f64, held: f64, pitched: f64, gain: f32) -> Frame {
        let i = self.instrument;
        let t = seconds as f32;
        let one_shot = self
            .sample
            .as_ref()
            .is_some_and(|s| s.zone.mode == Playback::OneShot);
        let release = if one_shot {
            0.
        } else {
            (seconds - held).max(0.) as f32 / i.release.max(0.002)
        };
        if release >= 1. {
            return [0.; 2];
        }
        let attack = if self.sample.is_some() && i.attack == 0. {
            1.
        } else {
            (t / i.attack.max(0.0007)).min(1.)
        };
        let env = attack * (1. - release).powi(2) * self.velocity * gain;
        if let Some(s) = &self.sample {
            let [l, r] = s.frame(pitched);
            return [l * env, r * env];
        }
        if i.voice == Voice::Sampler {
            return [0.; 2];
        }
        let freq = self.frequency.min(self.rate * 0.45);
        let phase = pitched * freq;
        let tone = i.tone;
        let step = (freq / self.rate) as f32;
        let detune = 0.0004 + 0.012 * i.detune as f64;
        let fundamental = sin(phase);
        let s = match i.voice {
            Voice::Drums => drum(self.key, t, tone, self.rate as f32),
            Voice::Bass => {
                let harmonics = saw(phase, step) * 0.45 * f32::exp(-2.5 * t);
                let unison = sin(phase * (1. + detune));
                0.9 * (fundamental + (unison - fundamental) * i.detune * 0.36)
                    + tone * (0.26 * sin(phase * 2.) - harmonics)
            }
            Voice::Keys => {
                let fm = 0.31 * tone * self.velocity * (-3.6 * t).exp() * sin(phase * 3.003);
                let body = sin(phase + fm as f64) + 0.15 * sin(phase * (2. + detune));
                0.51 * body * (-1.16 * t).exp() + 0.09 * tone * sin(phase * 5.01) * (-7. * t).exp()
            }
            Voice::Pad => {
                let a = sin(phase * (1. + detune));
                let b = sin(phase * (1. - detune));
                let shimmer = (0.7 + 0.3 * sin(seconds * 0.39)) * tone;
                let mid =
                    0.16 * (fundamental + shimmer * (0.55 * sin(phase * 2.) - saw(phase, step)));
                return [(mid + 0.14 * a) * env, (mid + 0.14 * b) * env];
            }
            Voice::Pluck => {
                let harmonics =
                    (sin(phase * (2. + detune)) + 0.55 * sin(phase * (3. - detune))) * tone;
                0.63 * (fundamental + harmonics * (-7. * t).exp()) * (-t * (4.9 - 3. * tone)).exp()
            }
            Voice::Lead => {
                let sq = saw(phase, step) - saw(phase + 0.46, step);
                0.36 * (fundamental + 0.8 * sin(phase * (1. + detune)) - tone * sq)
            }
            Voice::Sampler | Voice::Audio | Voice::Bus => 0.,
        };
        [s * env; 2]
    }
}
