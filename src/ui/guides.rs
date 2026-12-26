//! Shared timing guides for every horizontal editor. Jump directly to the
//! visible portion of each signature, even on a very long arrangement.
use super::*;

pub(super) struct Guide {
    pub beat: f64,
    pub bar: i64,
    pub pulse: u8,
    pub change: Option<Meter>,
    pub room: f32,
}

pub(super) fn lines(
    bars: Bars<'_>,
    from: f64,
    end: f64,
    ppb: f32,
    min_px: f32,
    subdivisions: bool,
    mut draw: impl FnMut(Guide),
) {
    if ppb <= 0. || !ppb.is_finite() {
        return;
    }
    let scale = ppb as f64;
    for s in bars.sections(from, end) {
        let pulse = s.meter.pulse();
        let width = s.meter.bar();
        let mut step = if pulse * scale >= min_px as f64 {
            pulse
        } else {
            width
        };
        while step * scale < min_px as f64 {
            step *= 2.;
        }
        if subdivisions {
            while step * scale > 32. && step <= pulse {
                step *= 0.5;
            }
        }
        let mut i = ((from - s.start) / step).floor().max(0.) as u64;
        let last = end.min(s.end);
        loop {
            let at = i as f64 * step;
            let beat = s.start + at;
            if beat >= last {
                break;
            }
            let n = (at / width).floor() as i64;
            let down = at == n as f64 * width;
            let left = if down { width.max(step) } else { step };
            draw(Guide {
                beat,
                bar: s.index + n + 1,
                pulse: if at % pulse == 0. {
                    ((at % width) / pulse) as u8 + 1
                } else {
                    0
                },
                change: (i == 0 && s.start > 0.).then_some(s.meter),
                room: (left.min(s.end - beat) * scale) as f32,
            });
            i += 1;
        }
    }
}

impl Studio {
    pub(super) fn snap_song(&self, beat: f64) -> f64 {
        if self.view.snap && self.view.bar_grid {
            self.p().bars().snap(beat)
        } else {
            self.view.snap(beat)
        }
    }
    pub(super) fn bar_shift(&self, beat: f64, bars: f64) -> f64 {
        let map = self.p().bars();
        map.beat(map.number(beat) + bars) - beat
    }
    pub(super) fn midi_at_cursor(&mut self, track: Id, bars: f64) {
        let start = self.snap_song(self.beat()).max(0.);
        self.new_midi(track, start, self.bar_shift(start, bars));
    }
}
