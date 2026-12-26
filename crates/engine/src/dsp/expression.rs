//! Integrate the pitch ratio at each controller event. The phase at any
//! sample is then independent of block boundaries and transport history.
use crate::{Controller, Timeline, Track, played_controllers};

#[derive(Clone, Copy, Debug)]
pub struct Expression {
    pub(crate) values: [i16; 3],
    ratio: f64,
    modulation: f64,
    offset: f64,
    pub(super) gain: f32,
}
impl Default for Expression {
    fn default() -> Self {
        Self {
            values: [0, 0, 127],
            ratio: 1.,
            modulation: 0.,
            offset: 0.,
            gain: 1.,
        }
    }
}
impl Expression {
    pub fn value(self, controller: Controller) -> i16 {
        self.values[controller as usize]
    }
    pub fn update(&mut self, controller: Controller, value: i16, frame: i64, rate: u32) {
        if self.value(controller) == value || !controller.range().contains(&value) {
            return;
        }
        let old = self.phase(frame, rate);
        self.values[controller as usize] = value;
        match controller {
            Controller::PitchBend => {
                let divisor = if value < 0 { 8192. } else { 8191. };
                self.ratio = 2f64.powf(value as f64 / divisor / 6.);
            }
            Controller::Modulation => self.modulation = value as f64 / 127. * 0.0007,
            Controller::Expression => self.gain = value as f32 / 127.,
        }
        self.offset += old - self.phase(frame, rate);
    }
    /// Oscillator or sampler phase in equivalent unbent frames.
    #[inline]
    pub(super) fn phase(&self, frame: i64, rate: u32) -> f64 {
        let base = frame as f64 * self.ratio + self.offset;
        if self.modulation == 0. {
            return base;
        }
        let cycle = std::f64::consts::TAU * 5. * frame as f64 / rate as f64;
        base + self.modulation * rate as f64 * cycle.sin()
    }
}

pub(super) struct Curve(pub Vec<(i64, Expression)>);
impl Curve {
    pub fn new(t: &Track, timeline: Timeline<'_>, rate: u32) -> Self {
        let mut state = Expression::default();
        let mut changes = Vec::new();
        for event in played_controllers(t) {
            let frame = timeline.frame(event.beat, rate);
            state.update(event.controller, event.value, frame, rate);
            changes.push((frame, state));
        }
        Self(changes)
    }
    pub fn at(&self, frame: i64) -> Expression {
        let n = self.0.partition_point(|(at, _)| *at <= frame);
        if n > 0 {
            self.0[n - 1].1
        } else {
            Expression::default()
        }
    }
}
