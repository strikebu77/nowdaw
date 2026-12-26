//! Offline analysis of the exact stereo stream delivered to the WAV encoder.
//! Use a bounded histogram, even when the project spans many hours.
use super::*;
use ebur128::{EbuR128, Mode};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Analysis {
    pub frames: u64,
    pub rate: u32,
    pub peak: [f32; 2],
    pub rms: [f64; 2],
    pub dc: [f64; 2],
    pub over_range_frames: u64,
    pub true_peak: [f64; 2],
    pub integrated_lufs: Option<f64>,
    pub loudness_range_lu: Option<f64>,
    pub correlation: Option<f64>,
}

impl Analysis {
    pub fn max_dbtp(&self) -> Option<f64> {
        let peak = self.true_peak[0].max(self.true_peak[1]);
        (peak > 0.).then(|| 20. * peak.log10())
    }

    /// Constant gain after all processing. The peak ceiling takes priority.
    /// A gated or short signal has no integrated value to match.
    pub fn match_gain(&self, target_lufs: f64, ceiling_dbtp: f64) -> Result<Option<f64>> {
        ensure!(
            (-36.0..=-5.).contains(&target_lufs),
            "target must be −36 to −5 LUFS"
        );
        ensure!(
            (-24.0..=0.).contains(&ceiling_dbtp),
            "peak ceiling must be −24 to 0 dBTP"
        );
        let (Some(level), Some(peak)) = (self.integrated_lufs, self.max_dbtp()) else {
            return Ok(None);
        };
        let gain = (target_lufs - level).min(ceiling_dbtp - peak).min(36.);
        ensure!(gain >= -96., "peak exceeds the available gain range");
        Ok(Some(gain))
    }
}

impl Bounce {
    pub fn analyze(self, graph: &mut Graph, progress: impl FnMut(f32) -> bool) -> Result<Analysis> {
        self.bounds(graph.project())?;
        let mut meter = EbuR128::new(
            2,
            self.rate,
            Mode::I | Mode::LRA | Mode::TRUE_PEAK | Mode::HISTOGRAM,
        )?;
        let mut peak = [0f32; 2];
        let mut squares = [0f64; 2];
        let mut sum = [0f64; 2];
        let mut product = 0.;
        let mut over_range_frames = 0;
        let mut frames = 0;
        self.stream(graph, progress, |data| {
            meter.add_frames_f32(data.as_flattened())?;
            frames += data.len() as u64;
            for sample in data {
                if sample.iter().any(|x| x.abs() > 1.) {
                    over_range_frames += 1;
                }
                for i in 0..2 {
                    peak[i] = peak[i].max(sample[i].abs());
                    let v = sample[i] as f64;
                    squares[i] += v * v;
                    sum[i] += v;
                }
                product += sample[0] as f64 * sample[1] as f64;
            }
            Ok(())
        })?;
        let lufs = meter.loudness_global()?;
        let integrated_lufs = lufs.is_finite().then_some(lufs);
        let loudness_range_lu = if frames >= self.rate as u64 * 3 && integrated_lufs.is_some() {
            let range = meter.loudness_range()?;
            range.is_finite().then_some(range)
        } else {
            None
        };
        // Drain the FIR interpolator so a transient in the very last samples
        // is counted. Never add this padding to the loudness or length.
        meter.add_frames_f32(&[0.; 64])?;
        let true_peak = [
            meter.true_peak(0)?.max(peak[0] as f64),
            meter.true_peak(1)?.max(peak[1] as f64),
        ];
        let norm = (squares[0] * squares[1]).sqrt();
        Ok(Analysis {
            frames,
            rate: self.rate,
            peak,
            rms: squares.map(|v| (v / frames as f64).sqrt()),
            dc: sum.map(|v| v / frames as f64),
            over_range_frames,
            true_peak,
            integrated_lufs,
            loudness_range_lu,
            correlation: (norm > 0.).then(|| (product / norm).clamp(-1., 1.)),
        })
    }
}
